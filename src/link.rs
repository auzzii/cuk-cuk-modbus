//! Savienojums ar ierīci. Strādā savā pavedienā, lai logs nesastingtu, gaidot atbildi.

use crate::modbus;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind, Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Ja nav zināms, cik gara būs atbilde, tā ir beigusies pēc tik ilga klusuma.
const SILENCE: Duration = Duration::from_millis(100);
const BROADCAST_WAIT: Duration = Duration::from_millis(400);

/// Klusums līnijā, pirms uzrunā citu ierīci. Bez tā lēnāki sensori (piemēram, M701) iepriekšējā
/// sensora atbildi un sev domāto pieprasījumu uztver kā vienu sabojātu kadru un klusē.
const DEVICE_PAUSE: Duration = Duration::from_millis(200);
/// Klusums pēc tās pašas ierīces atbildes. Pirms rakstīšanas gaida `DEVICE_PAUSE`: R4DCB08
/// komandu, kas pienāk uzreiz pēc tā atbildes, nedzird, un ID paliek vecais.
const SAME_PAUSE: Duration = Duration::from_millis(50);
/// Tas pats ierīcei, kas iepriekšējā reizē neatbildēja.
const CAREFUL_PAUSE: Duration = Duration::from_millis(1000);

/// Iebūvēta izdomāta ierīce, ar ko programmu var izmēģināt bez adaptera.
pub const SIMULATOR: &str = "Simulators";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PortConfig {
    pub name: String,
    pub baud: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    /// 'N', 'E' vai 'O'
    pub parity: char,
}

pub enum Command {
    Open(PortConfig),
    Close,
    /// `frame` vienmēr ir RTU kadrs; `ascii` nozīmē, ka līnijā to sūta kā ASCII rindu.
    /// `careful`: ierīce iepriekš neatbildēja, tāpēc pirms sūtīšanas klusē ilgāk.
    Send { frame: Vec<u8>, ascii: bool, timeout: Duration, remove_echo: bool, careful: bool },
}

pub enum Event {
    Opened,
    Closed,
    /// Portu neizdevās atvērt vai tas pazuda.
    PortError(PortError),
    Reply { response: Vec<u8>, elapsed: Duration },
}

/// Tekstu no šī veido loga pavediens, jo tikai tas zina izvēlēto valodu.
pub enum PortError {
    Open(String),
    NotOpen,
    Lost(String),
}

trait Port: Read + Write {
    fn discard_input(&mut self) -> io::Result<()>;
}

impl Port for Box<dyn serialport::SerialPort> {
    fn discard_input(&mut self) -> io::Result<()> {
        self.clear(serialport::ClearBuffer::Input).map_err(Into::into)
    }
}

pub fn start(ctx: egui::Context) -> (Sender<Command>, Receiver<Event>) {
    let (command_tx, command_rx) = channel();
    let (event_tx, event_rx) = channel();
    std::thread::spawn(move || {
        let mut port: Option<Box<dyn Port>> = None;
        let mut last: Option<(u8, Instant)> = None; // kuru ierīci uzrunāja un kad tas beidzās
        while let Ok(command) = command_rx.recv() {
            let event = match command {
                Command::Open(config) => {
                    port = None; // vispirms atbrīvo iepriekšējo portu
                    match open(&config) {
                        Ok(p) => {
                            port = Some(p);
                            Event::Opened
                        }
                        Err(e) => Event::PortError(PortError::Open(e)),
                    }
                }
                Command::Close => {
                    port = None;
                    Event::Closed
                }
                Command::Send { frame, ascii, timeout, remove_echo, careful } => match port.as_mut() {
                    None => Event::PortError(PortError::NotOpen),
                    Some(p) => {
                        std::thread::sleep(quiet_time(last, &frame, careful));
                        let started = Instant::now();
                        let result = transact(p.as_mut(), &frame, ascii, timeout, remove_echo);
                        // Ja neviens neatbildēja, līnija klusē jau kopš sūtīšanas.
                        let silent = matches!(&result, Ok(reply) if reply.is_empty());
                        last = Some((frame[0], if silent { started } else { Instant::now() }));
                        match result {
                            Ok(response) => Event::Reply { response, elapsed: started.elapsed() },
                            Err(e) => {
                                port = None;
                                Event::PortError(PortError::Lost(e.to_string()))
                            }
                        }
                    }
                },
            };
            if event_tx.send(event).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    (command_tx, event_rx)
}

fn open(config: &PortConfig) -> Result<Box<dyn Port>, String> {
    use serialport::{DataBits, Parity, StopBits};
    if config.name == SIMULATOR {
        return Ok(Box::new(Simulator::default()));
    }
    let port = serialport::new(&config.name, config.baud)
        .data_bits(if config.data_bits == 7 { DataBits::Seven } else { DataBits::Eight })
        .stop_bits(if config.stop_bits == 2 { StopBits::Two } else { StopBits::One })
        .parity(match config.parity {
            'E' => Parity::Even,
            'O' => Parity::Odd,
            _ => Parity::None,
        })
        .timeout(Duration::from_millis(20))
        .open()
        .map_err(|e| e.to_string())?;
    Ok(Box::new(port))
}

/// Cik ilgi vēl jāklusē, pirms drīkst sūtīt `frame`.
fn quiet_time(last: Option<(u8, Instant)>, frame: &[u8], careful: bool) -> Duration {
    let Some((last_id, ended)) = last else { return Duration::ZERO };
    let reads = matches!(frame[1], 1..=4);
    let pause = match (last_id == frame[0], careful) {
        (true, _) => if reads { SAME_PAUSE } else { DEVICE_PAUSE },
        (false, true) => CAREFUL_PAUSE,
        (false, false) => DEVICE_PAUSE,
    };
    pause.saturating_sub(ended.elapsed())
}

/// Nosūta kadru un lasa, līdz atbilde ir pilna vai beidzies laiks.
/// Atgriež tieši to, kas bija līnijā, arī ASCII režīmā.
/// Nepilnu atbildi atgriež tādu, kāda tā ir; kļūda nozīmē, ka pats ports nedarbojas.
fn transact(
    port: &mut dyn Port,
    frame: &[u8],
    ascii: bool,
    timeout: Duration,
    remove_echo: bool,
) -> io::Result<Vec<u8>> {
    let line = if ascii { modbus::to_ascii(frame) } else { frame.to_vec() };
    port.discard_input()?;
    port.write_all(&line)?;
    port.flush()?;
    let standard = modbus::is_standard(frame);
    // Uz ID 0 parasti neviens neatbild, bet daži sensori (piemēram, THM-V6) tomēr atbild.
    // Lasīšanai atbildi vajag, tāpēc gaida pilnu laiku; pēc rakstīšanas pagaida īsi.
    let read = standard && frame[1] <= 4;
    let timeout = if frame[0] == 0 && !read { timeout.min(BROADCAST_WAIT) } else { timeout };
    let skip = if remove_echo { line.len() } else { 0 };
    let deadline = Instant::now() + timeout;
    let mut received = Vec::new();
    let mut last_byte = Instant::now();
    let mut buffer = [0u8; 256];
    while Instant::now() < deadline {
        match port.read(&mut buffer) {
            Ok(0) => std::thread::sleep(Duration::from_millis(2)),
            Ok(n) => {
                received.extend(&buffer[..n]);
                last_byte = Instant::now();
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
        let reply = received.get(skip..).unwrap_or_default();
        if ascii {
            let start = reply.iter().position(|&b| b == b':');
            if start.is_some_and(|start| reply[start..].contains(&b'\n')) {
                break;
            }
        } else if !standard {
            if !reply.is_empty() && last_byte.elapsed() >= SILENCE {
                break;
            }
        } else if let Some(len) = modbus::response_len(reply)
            && reply.len() >= len
        {
            return Ok(reply[..len].to_vec());
        }
    }
    Ok(received.get(skip..).unwrap_or_default().to_vec())
}

/// Atbild uz jebkuru ID; uz ID 0 atbild tikai lasīšanai. Reģistros 2 un 3 ir tās pašas vērtības, kas ekrānattēlā.
struct Simulator {
    registers: Vec<u16>,
    coils: Vec<bool>,
    output: Vec<u8>,
}

impl Default for Simulator {
    fn default() -> Self {
        let mut registers = vec![0; 65536];
        registers[2] = 223;
        registers[3] = 561;
        Self { registers, coils: vec![false; 65536], output: Vec::new() }
    }
}

impl Port for Simulator {
    fn discard_input(&mut self) -> io::Result<()> {
        self.output.clear();
        Ok(())
    }
}

impl Read for Simulator {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // Pa dažiem baitiem, kā īstā seriālajā līnijā.
        let n = self.output.len().min(buffer.len()).min(5);
        buffer[..n].copy_from_slice(&self.output[..n]);
        self.output.drain(..n);
        std::thread::sleep(Duration::from_millis(5));
        Ok(n)
    }
}

impl Write for Simulator {
    fn write(&mut self, f: &[u8]) -> io::Result<usize> {
        if f.starts_with(b":")
            && f.ends_with(b"\r\n")
            && let Ok(frame) = modbus::from_ascii(f)
        {
            self.write(&frame)?;
            if !self.output.is_empty() {
                self.output = modbus::to_ascii(&self.output);
            }
            return Ok(f.len());
        }
        let error = |code: u8| modbus::with_crc(vec![f[0], f[1] | 0x80, code]);
        if !modbus::is_standard(f) {
            self.output = error(1);
            return Ok(f.len());
        }
        let address = u16::from_be_bytes([f[2], f[3]]) as usize;
        let value = u16::from_be_bytes([f[4], f[5]]);
        let count = value as usize;
        if !matches!(f[1], 5 | 6) && address + count > 65536 {
            self.output = error(2);
            return Ok(f.len());
        }
        let mut reply = vec![f[0], f[1]];
        match f[1] {
            1 | 2 => {
                let bits = &self.coils[address..address + count];
                reply.push(count.div_ceil(8) as u8);
                reply.extend(bits.chunks(8).map(|chunk| {
                    chunk.iter().enumerate().fold(0u8, |byte, (i, &on)| byte | (on as u8) << i)
                }));
            }
            3 | 4 => {
                reply.push((count * 2) as u8);
                let words = &self.registers[address..address + count];
                reply.extend(words.iter().flat_map(|w| w.to_be_bytes()));
            }
            _ => {
                match f[1] {
                    5 => self.coils[address] = value != 0,
                    6 => self.registers[address] = value,
                    15 => {
                        let coils = modbus::written_coils(f);
                        self.coils[address..address + count].copy_from_slice(&coils);
                    }
                    _ => {
                        for (i, pair) in f[7..f.len() - 2].chunks_exact(2).enumerate() {
                            self.registers[address + i] = u16::from_be_bytes([pair[0], pair[1]]);
                        }
                    }
                }
                reply.extend(&f[2..6]);
            }
        }
        // Uz visiem domātu rakstīšanu izpilda, bet neatbild.
        self.output = if f[0] == 0 && f[1] > 4 { Vec::new() } else { modbus::with_crc(reply) };
        Ok(f.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TIMEOUT: Duration = Duration::from_millis(200);

    #[test]
    fn reads_and_writes_through_the_simulator() {
        let mut sim = Simulator::default();
        let read = modbus::read_request(2, 3, 2, 2);
        let reply = transact(&mut sim, &read, false, TIMEOUT, false).unwrap();
        assert_eq!(modbus::hex(&reply), "02 03 04 00 DF 02 31 38 7D");

        let write = modbus::write_registers(2, 2, &[7, 8]);
        let reply = transact(&mut sim, &write, false, TIMEOUT, false).unwrap();
        assert_eq!(modbus::check_response(&write, &reply), Ok(vec![]));
        let reply = transact(&mut sim, &read, false, TIMEOUT, false).unwrap();
        assert_eq!(modbus::check_response(&read, &reply), Ok(vec![0, 7, 0, 8]));

        let coil = modbus::write_coil(2, 9, true);
        transact(&mut sim, &coil, false, TIMEOUT, false).unwrap();
        let read = modbus::read_request(2, 1, 0, 10);
        let reply = transact(&mut sim, &read, false, TIMEOUT, false).unwrap();
        assert_eq!(modbus::check_response(&read, &reply), Ok(vec![0, 2]));

        let coils = modbus::write_coils(2, 0, &[true, false, true, false, false, false, false, false, true]);
        let reply = transact(&mut sim, &coils, false, TIMEOUT, false).unwrap();
        assert_eq!(modbus::check_response(&coils, &reply), Ok(vec![]));
        let reply = transact(&mut sim, &read, false, TIMEOUT, false).unwrap();
        assert_eq!(modbus::check_response(&read, &reply), Ok(vec![5, 3])); // 9. izeja paliek ieslēgta
    }

    #[test]
    fn ascii_mode_gives_the_same_data() {
        let mut sim = Simulator::default();
        let read = modbus::read_request(2, 3, 2, 2);
        let line = transact(&mut sim, &read, true, TIMEOUT, false).unwrap();
        assert_eq!(modbus::ascii_text(&line), ":02030400DF0231E5 CR LF");
        let reply = modbus::from_ascii(&line).unwrap();
        assert_eq!(modbus::check_response(&read, &reply), Ok(vec![0, 0xDF, 2, 0x31]));

        let mut echo = Echo(vec![], b":02030400DF0231E5\r\n");
        assert_eq!(transact(&mut echo, &read, true, TIMEOUT, true).unwrap(), line);
        let everyone = modbus::write_register(0, 9, 5);
        assert!(transact(&mut sim, &everyone, true, TIMEOUT, false).unwrap().is_empty());
        assert_eq!(sim.registers[9], 5);
    }

    #[test]
    fn odd_frames_get_an_error_reply_instead_of_a_crash() {
        let mut sim = Simulator::default();
        for (code, text) in [("02 41", "kļūda 1"), ("02 03 FF FF 00 02", "kļūda 2")] {
            let frame = modbus::raw_request(code).unwrap();
            let reply = transact(&mut sim, &frame, false, TIMEOUT, false).unwrap();
            assert!(modbus::check_response(&frame, &reply).unwrap_err().contains(text));
        }
        let everyone = modbus::write_register(0, 9, 5);
        assert!(transact(&mut sim, &everyone, false, TIMEOUT, false).unwrap().is_empty());
        assert_eq!(sim.registers[9], 5);
    }

    /// Adapteris, kas atkārto visu nosūtīto un tikai tad padod atbildi (vai klusē).
    struct Echo(Vec<u8>, &'static [u8]);
    impl Port for Echo {
        fn discard_input(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Read for Echo {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            if self.0.is_empty() {
                return Err(ErrorKind::TimedOut.into());
            }
            b[0] = self.0.remove(0);
            Ok(1)
        }
    }
    impl Write for Echo {
        fn write(&mut self, f: &[u8]) -> io::Result<usize> {
            self.0 = [f, self.1].concat();
            Ok(f.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Kā M701: ja līnijā tikko runāja cita ierīce, pieprasījumu nesaprot un klusē.
    struct Bus {
        sim: Simulator,
        busy: Instant,
        needs: Duration,
    }
    impl Port for Bus {
        fn discard_input(&mut self) -> io::Result<()> {
            self.sim.discard_input()
        }
    }
    impl Read for Bus {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            let n = self.sim.read(b)?;
            if n > 0 {
                self.busy = Instant::now();
            }
            Ok(n)
        }
    }
    impl Write for Bus {
        fn write(&mut self, f: &[u8]) -> io::Result<usize> {
            if f[0] != 1 || self.busy.elapsed() >= self.needs {
                self.sim.write(f)?;
            }
            self.busy = Instant::now();
            Ok(f.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn slow_sensor_answers_after_another_one() {
        let (first, slow) = (modbus::read_request(2, 3, 2, 2), modbus::read_request(1, 3, 2, 7));
        let wait = Duration::from_millis(150);
        // `needs`: cik ilgs klusums vajadzīgs sensoram; `careful`: vai tas jau reiz neatbildēja.
        for (needs, careful, pause, answers) in
            [(150, false, false, false), (150, false, true, true), (800, false, true, false), (800, true, true, true)]
        {
            let needs = Duration::from_millis(needs);
            let mut bus = Bus { sim: Simulator::default(), busy: Instant::now(), needs };
            assert!(!transact(&mut bus, &first, false, wait, false).unwrap().is_empty());
            let last = pause.then(|| (2, Instant::now()));
            std::thread::sleep(quiet_time(last, &slow, careful));
            let reply = transact(&mut bus, &slow, false, wait, false).unwrap();
            assert_eq!(!reply.is_empty(), answers, "{needs:?} {careful} {pause}");
        }
        // Arī tai pašai ierīcei vajag atelpu, pirms rakstīšanas ilgāku.
        let now = Some((1, Instant::now()));
        let write = modbus::write_register(1, 254, 5);
        assert!(quiet_time(now, &slow, true) > SAME_PAUSE / 2 && quiet_time(now, &slow, true) <= SAME_PAUSE);
        assert!(quiet_time(now, &write, false) > DEVICE_PAUSE / 2);
        assert!(quiet_time(None, &write, false).is_zero());
    }

    #[test]
    fn echo_is_removed_and_silence_times_out() {
        let read = modbus::read_request(2, 3, 2, 2);
        let reply = [2, 3, 4, 0, 0xDF, 2, 0x31, 0x38, 0x7D];
        let mut port = Echo(vec![], &[2, 3, 4, 0, 0xDF, 2, 0x31, 0x38, 0x7D]);
        assert_eq!(transact(&mut port, &read, false, TIMEOUT, true).unwrap(), reply);
        let mut silent = Echo(vec![], &[]);
        assert!(transact(&mut silent, &read, false, TIMEOUT, true).unwrap().is_empty());
    }
}
