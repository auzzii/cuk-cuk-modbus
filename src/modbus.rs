//! Modbus RTU protokols: kadru veidošana, atbilžu pārbaude un vērtību atkodēšana.
//! Šeit nav ne COM porta, ne loga koda, tāpēc visu var pārbaudīt ar `cargo test`.

use crate::lang::t;
use crate::tf;
use serde::{Deserialize, Serialize};

/// Vai kontrolsumma sakrīt, tātad kadrs pa ceļam nav sabojāts.
pub fn is_intact(frame: &[u8]) -> bool {
    frame.len() >= 4 && crc16(&frame[..frame.len() - 2]).to_le_bytes() == frame[frame.len() - 2..]
}

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

pub fn with_crc(mut frame: Vec<u8>) -> Vec<u8> {
    let crc = crc16(&frame);
    frame.extend(crc.to_le_bytes());
    frame
}

/// ASCII režīma kontrolsumma: baitu summa ar pretēju zīmi.
fn lrc(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)).wrapping_neg()
}

/// Programma visus kadrus glabā RTU veidā ar CRC. ASCII režīmā līnijā to pašu sūta kā tekstu:
/// `:`, baiti ar diviem HEX cipariem, LRC un rindas beigas.
pub fn to_ascii(frame: &[u8]) -> Vec<u8> {
    let body = &frame[..frame.len().saturating_sub(2)];
    let digits: String = body.iter().chain([&lrc(body)]).map(|b| format!("{b:02X}")).collect();
    format!(":{digits}\r\n").into_bytes()
}

/// ASCII rindu pārvērš RTU kadrā ar CRC, lai tālāk abi režīmi strādā vienādi.
pub fn from_ascii(line: &[u8]) -> Result<Vec<u8>, String> {
    let incomplete = || tf!("error_incomplete", received = line.len());
    // Pirms `:` līnijā mēdz būt traucējumi.
    let start = line.iter().position(|&b| b == b':').ok_or_else(incomplete)? + 1;
    let length = line[start..].iter().position(|&b| b == b'\r').ok_or_else(incomplete)?;
    let digits: Option<Vec<u8>> = line[start..start + length]
        .iter()
        .map(|&b| (b as char).to_digit(16).map(|d| d as u8))
        .collect();
    let digits = digits.filter(|d| d.len() % 2 == 0).ok_or_else(|| t("error_lrc"))?;
    let mut bytes: Vec<u8> = digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect();
    let sum = bytes.pop().filter(|_| bytes.len() >= 2).ok_or_else(incomplete)?;
    if sum != lrc(&bytes) {
        return Err(t("error_lrc"));
    }
    Ok(with_crc(bytes))
}

/// ASCII līnijas dati lasāmā veidā; neredzamās zīmes raksta ar nosaukumu vai HEX.
pub fn ascii_text(line: &[u8]) -> String {
    line.iter()
        .map(|&b| match b {
            b'\r' => " CR".into(),
            b'\n' => " LF".into(),
            0x20..=0x7E => (b as char).to_string(),
            _ => format!("<{b:02X}>"),
        })
        .collect()
}

/// Kadrs tā, kā to rāda logā: RTU baiti vai ASCII teksts bez rindas beigām.
pub fn frame_text(frame: &[u8], ascii: bool) -> String {
    if ascii {
        String::from_utf8_lossy(&to_ascii(frame)).trim_end().to_string()
    } else {
        hex(frame)
    }
}

/// Funkcijas 1 un 2 lasa bitus, 3 un 4 lasa 16 bitu reģistrus.
pub fn is_bits(function: u8) -> bool {
    matches!(function, 1 | 2)
}

pub fn max_count(function: u8) -> u16 {
    if is_bits(function) { 2000 } else { 125 }
}

pub fn read_request(id: u8, function: u8, address: u16, count: u16) -> Vec<u8> {
    let mut f = vec![id, function];
    f.extend(address.to_be_bytes());
    f.extend(count.to_be_bytes());
    with_crc(f)
}

/// Funkcija 5: ieslēgt vai izslēgt vienu izeju.
pub fn write_coil(id: u8, address: u16, on: bool) -> Vec<u8> {
    let mut f = vec![id, 5];
    f.extend(address.to_be_bytes());
    f.extend(if on { [0xFF, 0x00] } else { [0x00, 0x00] });
    with_crc(f)
}

/// Funkcija 6: ierakstīt vienu reģistru.
pub fn write_register(id: u8, address: u16, value: u16) -> Vec<u8> {
    let mut f = vec![id, 6];
    f.extend(address.to_be_bytes());
    f.extend(value.to_be_bytes());
    with_crc(f)
}

/// Funkcija 16: ierakstīt vairākus reģistrus (1 līdz 123).
pub fn write_registers(id: u8, address: u16, values: &[u16]) -> Vec<u8> {
    let mut f = vec![id, 16];
    f.extend(address.to_be_bytes());
    f.extend((values.len() as u16).to_be_bytes());
    f.push((values.len() * 2) as u8);
    f.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    with_crc(f)
}

/// Vairāk izeju vienā komandā Modbus neatļauj.
pub const MAX_WRITE_COILS: u16 = 1968;

/// Funkcija 15: ierakstīt vairākas izejas (1 līdz 1968). Pirmā izeja ir pirmā baita zemākais bits.
pub fn write_coils(id: u8, address: u16, coils: &[bool]) -> Vec<u8> {
    let mut f = vec![id, 15];
    f.extend(address.to_be_bytes());
    f.extend((coils.len() as u16).to_be_bytes());
    f.push(coils.len().div_ceil(8) as u8);
    f.extend(coils.chunks(8).map(|chunk| {
        chunk.iter().enumerate().fold(0u8, |byte, (i, &on)| byte | (on as u8) << i)
    }));
    with_crc(f)
}

/// Ko ieraksta pareizs funkcijas 15 kadrs.
pub fn written_coils(request: &[u8]) -> Vec<bool> {
    let count = u16::from_be_bytes([request[4], request[5]]) as usize;
    (0..count).map(|i| request[7 + i / 8] >> (i % 8) & 1 == 1).collect()
}

/// Vai pieprasījums ir pareizs kādas pazīstamas funkcijas kadrs. Tikai tad ir zināms, kādai
/// jābūt atbildei; brīvi rakstītam HEX kodam tas var nebūt tā.
pub fn is_standard(request: &[u8]) -> bool {
    if request.len() < 8 {
        return false;
    }
    let count = u16::from_be_bytes([request[4], request[5]]);
    match request[1] {
        f @ 1..=4 => request.len() == 8 && (1..=max_count(f)).contains(&count),
        5 | 6 => request.len() == 8,
        15 => {
            let bytes = count.div_ceil(8);
            (1..=MAX_WRITE_COILS).contains(&count)
                && request[6] as u16 == bytes
                && request.len() == 9 + bytes as usize
        }
        16 => {
            (1..=123).contains(&count)
                && request[6] as u16 == count * 2
                && request.len() == 9 + count as usize * 2
        }
        _ => false,
    }
}

/// Vai komanda var kaut ko mainīt ierīcē. Nepazīstamu kodu uzskata par tādu, kas var.
pub fn may_write(request: &[u8]) -> bool {
    !(is_standard(request) && request[1] <= 4)
}

/// Brīvi rakstīti baiti (`02 03 00 02` vai `02030002`). CRC pieliek, ja tā galā vēl nav.
/// Der arī ASCII rinda `:010300020002F8`.
pub fn raw_request(text: &str) -> Result<Vec<u8>, String> {
    if text.trim().starts_with(':') {
        return from_ascii(format!("{}\r", text.trim()).as_bytes());
    }
    let digits: Vec<u8> =
        text.chars().filter(|c| !c.is_whitespace()).map_while(|c| c.to_digit(16)).map(|d| d as u8).collect();
    let complete = digits.len() == text.chars().filter(|c| !c.is_whitespace()).count();
    if !complete || digits.len() % 2 != 0 || !(2..=254).contains(&(digits.len() / 2)) {
        return Err(t("error_raw"));
    }
    let bytes: Vec<u8> = digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect();
    let (body, end) = bytes.split_at(bytes.len() - 2);
    if body.len() >= 2 && crc16(body).to_le_bytes() == end {
        return Ok(bytes); // ielīmēts pilns kadrs
    }
    Ok(with_crc(bytes))
}

/// Ko komanda darīs, vienkāršiem vārdiem.
pub fn describe(request: &[u8]) -> String {
    if !is_standard(request) {
        return t("describe_custom");
    }
    let word = |i: usize| u16::from_be_bytes([request[i], request[i + 1]]);
    let (address, value) = (word(2), word(4));
    let device = match request[0] {
        0 => t("describe_all_devices"),
        id => tf!("describe_device", id = id),
    };
    let action = match request[1] {
        1 => tf!("describe_1", count = value, address = address),
        2 => tf!("describe_2", count = value, address = address),
        3 => tf!("describe_3", count = value, address = address),
        4 => tf!("describe_4", count = value, address = address),
        5 if value == 0 => tf!("describe_5_off", address = address),
        5 => tf!("describe_5_on", address = address),
        6 => tf!("describe_6", value = value, address = address),
        15 => {
            let coils = written_coils(request);
            let mut values = coils.iter().take(32).map(|&on| if on { "1" } else { "0" }).collect::<Vec<_>>().join(" ");
            if coils.len() > 32 {
                values.push_str(" ...");
            }
            tf!("describe_15", values = values, address = address)
        }
        _ => {
            let values: Vec<_> = (7..request.len() - 2).step_by(2).map(|i| word(i).to_string()).collect();
            tf!("describe_16", values = values.join(", "), address = address)
        }
    };
    tf!("describe", device = device, action = action)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BlockKind {
    Plain,
    Function,
    Address,
    Data,
    Error,
}

/// Viens kadra gabals ar nosaukuma atslēgu valodas failā, ko logā rāda kā krāsainu bloku.
#[derive(PartialEq, Debug)]
pub struct Block {
    pub label: &'static str,
    pub bytes: Vec<u8>,
    pub kind: BlockKind,
}

pub fn request_blocks(request: &[u8]) -> Vec<Block> {
    use BlockKind::*;
    if !is_standard(request) {
        return split(request, &[("block_device", 1, Plain), ("block_function", 1, Function)], "block_data");
    }
    let mut parts = vec![("block_device", 1, Plain), ("block_function", 1, Function), ("block_address", 2, Address)];
    match request[1] {
        5 | 6 => parts.push(("block_value", 2, Data)),
        15 | 16 => parts.extend([("block_count", 2, Data), ("block_byte_count", 1, Plain)]),
        _ => parts.push(("block_count", 2, Data)),
    }
    split(request, &parts, "block_values")
}

pub fn response_blocks(request: &[u8], response: &[u8]) -> Vec<Block> {
    use BlockKind::*;
    let mut parts = vec![("block_device", 1, Plain), ("block_function", 1, Function)];
    match response.get(1) {
        Some(f) if f & 0x80 != 0 => parts.push(("block_error", 1, Error)),
        Some(1..=4) if is_standard(request) => parts.push(("block_byte_count", 1, Plain)),
        Some(5 | 6) if is_standard(request) => {
            parts.extend([("block_address", 2, Address), ("block_value", 2, Data)]);
        }
        Some(15 | 16) if is_standard(request) => {
            parts.extend([("block_address", 2, Address), ("block_count", 2, Data)]);
        }
        _ => {}
    }
    split(response, &parts, "block_data")
}

/// Sadala kadru gabalos; kas paliek pāri, ir `rest`, un pēdējie divi baiti ir CRC.
fn split(frame: &[u8], parts: &[(&'static str, usize, BlockKind)], rest: &'static str) -> Vec<Block> {
    let (mut body, crc) = frame.split_at(frame.len().saturating_sub(2));
    let mut blocks = Vec::new();
    let mut add = |label, bytes: &[u8], kind| {
        if !bytes.is_empty() {
            blocks.push(Block { label, bytes: bytes.to_vec(), kind });
        }
    };
    for &(label, len, kind) in parts {
        let (bytes, tail) = body.split_at(len.min(body.len()));
        add(label, bytes, kind);
        body = tail;
    }
    add(rest, body, BlockKind::Data);
    add("block_crc", crc, BlockKind::Plain);
    blocks
}

/// ASCII režīmā divu CRC baitu vietā ir viens LRC baits.
pub fn blocks_for(mut blocks: Vec<Block>, ascii: bool) -> Vec<Block> {
    if ascii && blocks.last().is_some_and(|b| b.label == "block_crc") {
        blocks.pop();
        let body: Vec<u8> = blocks.iter().flat_map(|b| b.bytes.clone()).collect();
        blocks.push(Block { label: "block_lrc", bytes: vec![lrc(&body)], kind: BlockKind::Plain });
    }
    blocks
}

/// Cik baitu būs pilnā atbildē. `None`, kamēr saņemts par maz, lai to zinātu.
pub fn response_len(received: &[u8]) -> Option<usize> {
    match *received.get(1)? {
        f if f & 0x80 != 0 => Some(5),
        1..=4 => received.get(2).map(|&n| 5 + n as usize),
        _ => Some(8),
    }
}

/// Pārbauda atbildi un atgriež tās datu baitus (rakstīšanas atbildei tukšus).
pub fn check_response(request: &[u8], response: &[u8]) -> Result<Vec<u8>, String> {
    let read = is_standard(request) && request[1] <= 4;
    if request[0] == 0 && response.is_empty() && !read {
        return Ok(Vec::new()); // uz ID 0 klausās visas ierīces, bet parasti neviena neatbild
    }
    if response.is_empty() {
        return Err(t("error_no_reply"));
    }
    let standard = is_standard(request);
    let shortest = if standard { response_len(response) } else { Some(4) };
    if shortest.is_none_or(|n| response.len() < n) {
        return Err(tf!("error_incomplete", received = response.len()));
    }
    let (body, crc) = response.split_at(response.len() - 2);
    if crc16(body).to_le_bytes() != crc {
        return Err(t("error_crc"));
    }
    if request[0] != 0 && body[0] != request[0] {
        return Err(tf!("error_other_device", received = body[0], expected = request[0]));
    }
    if body[1] == request[1] | 0x80 && body.len() == 3 {
        return Err(tf!("error_device", code = body[2], reason = exception_text(body[2])));
    }
    if body[1] != request[1] {
        return Err(tf!("error_other_function", received = body[1], expected = request[1]));
    }
    if !standard {
        return Ok(body[2..].to_vec());
    }
    if matches!(body[1], 1..=4) {
        let count = u16::from_be_bytes([request[4], request[5]]) as usize;
        let expected = if is_bits(body[1]) { count.div_ceil(8) } else { count * 2 };
        let data = &body[3..];
        if data.len() != expected {
            return Err(tf!("error_data_length", expected = expected, received = data.len()));
        }
        return Ok(data.to_vec());
    }
    // Rakstīšanas atbildē ierīce atkārto adresi un vērtību (vai reģistru skaitu).
    if body[2..6] != request[2..6] {
        return Err(t("error_other_value"));
    }
    Ok(Vec::new())
}

fn exception_text(code: u8) -> String {
    match code {
        1 => t("exception_1"),
        2 => t("exception_2"),
        3 => t("exception_3"),
        4 => t("exception_4"),
        5 => t("exception_5"),
        6 => t("exception_6"),
        8 => t("exception_8"),
        10 | 11 => t("exception_gateway"),
        _ => t("exception_unknown"),
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Format {
    U16,
    I16,
    U32,
    I32,
    F32,
    Hex,
    Bin,
}

impl Format {
    pub const ALL: [Format; 7] = [
        Format::I16,
        Format::U16,
        Format::I32,
        Format::U32,
        Format::F32,
        Format::Hex,
        Format::Bin,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Format::I16 => "INT16",
            Format::U16 => "UINT16",
            Format::I32 => "INT32",
            Format::U32 => "UINT32",
            Format::F32 => "FLOAT32",
            Format::Hex => "HEX",
            Format::Bin => "BIN",
        }
    }

    /// Cik reģistru aizņem viena vērtība.
    pub fn width(self) -> usize {
        if matches!(self, Format::U32 | Format::I32 | Format::F32) { 2 } else { 1 }
    }
}

/// Atkodē vērtību no `bytes` sākuma. `None`, ja reģistru nepietiek.
pub fn decode(
    bytes: &[u8],
    format: Format,
    scale: f64,
    high_byte_first: bool,
    high_word_first: bool,
) -> Option<String> {
    let word = |i: usize| {
        let b = [*bytes.get(i * 2)?, *bytes.get(i * 2 + 1)?];
        Some(if high_byte_first { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let first = word(0)?;
    let double = || {
        let second = word(1)?;
        let (hi, lo) = if high_word_first { (first, second) } else { (second, first) };
        Some((hi as u32) << 16 | lo as u32)
    };
    let number = match format {
        Format::Hex => return Some(format!("0x{first:04X}")),
        Format::Bin => return Some(format!("{:08b} {:08b}", first >> 8, first & 0xFF)),
        Format::U16 => first as f64,
        Format::I16 => first as i16 as f64,
        Format::U32 => double()? as f64,
        Format::I32 => double()? as i32 as f64,
        Format::F32 => {
            let v = f32::from_bits(double()?);
            if scale == 1.0 {
                return Some(v.to_string());
            }
            v as f64
        }
    };
    Some(scaled(number, scale))
}

/// Pārvērš ievadītu vērtību reģistros. Pieņem `223`, `-5`, `12,5` (FLOAT32) un `0x00DF`.
pub fn encode(
    text: &str,
    format: Format,
    high_byte_first: bool,
    high_word_first: bool,
) -> Result<Vec<u16>, String> {
    let (min, max) = match format {
        Format::I16 => (i16::MIN as i64, i16::MAX as i64),
        Format::I32 => (i32::MIN as i64, i32::MAX as i64),
        Format::U32 => (0, u32::MAX as i64),
        _ => (0, u16::MAX as i64),
    };
    let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
    let bits = if format == Format::F32 {
        let number = text.replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite());
        number.map(f32::to_bits)
    } else if let Some(digits) = digits {
        // Heksadecimāli raksta pašus bitus, tāpēc 0xFFFF der arī INT16.
        let limit = if format.width() == 2 { u32::MAX } else { u16::MAX as u32 };
        u32::from_str_radix(digits, 16).ok().filter(|&v| v <= limit)
    } else {
        text.parse::<i64>().ok().filter(|v| (min..=max).contains(v)).map(|v| v as u32)
    };
    let bits = bits.ok_or_else(|| match format {
        Format::F32 => tf!("error_not_number", text = text),
        _ => {
            tf!("error_range", text = text, format = format.name(), min = min, max = max)
        },
    })?;
    let mut words = if format.width() == 1 {
        vec![bits as u16]
    } else if high_word_first {
        vec![(bits >> 16) as u16, bits as u16]
    } else {
        vec![bits as u16, (bits >> 16) as u16]
    };
    if !high_byte_first {
        words.iter_mut().for_each(|w| *w = w.swap_bytes());
    }
    Ok(words)
}

fn scaled(number: f64, scale: f64) -> String {
    if scale == 1.0 {
        return number.to_string();
    }
    // Noapaļo, lai 561 * 0.1 būtu 56.1, nevis 56.1000000001.
    let text = format!("{:.6}", number * scale);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Īsti kadri no Simply Modbus Master ekrānattēla.
    const REQUEST: [u8; 8] = [0x02, 0x03, 0x00, 0x02, 0x00, 0x02, 0x65, 0xF8];
    const RESPONSE: [u8; 9] = [0x02, 0x03, 0x04, 0x00, 0xDF, 0x02, 0x31, 0x38, 0x7D];

    #[test]
    fn request_matches_simply_modbus() {
        assert_eq!(read_request(2, 3, 2, 2), REQUEST);
    }

    #[test]
    fn response_matches_simply_modbus() {
        let data = check_response(&REQUEST, &RESPONSE).unwrap();
        assert_eq!(decode(&data, Format::I16, 1.0, true, true).unwrap(), "223");
        assert_eq!(decode(&data[2..], Format::I16, 1.0, true, true).unwrap(), "561");
        assert_eq!(decode(&data[2..], Format::I16, 0.1, true, true).unwrap(), "56.1");
    }

    #[test]
    fn bad_responses_are_rejected() {
        let mut broken = RESPONSE;
        broken[4] ^= 1;
        assert!(check_response(&REQUEST, &broken).unwrap_err().contains("CRC"));
        assert!(check_response(&REQUEST, &[]).unwrap_err().contains("neatbildēja"));
        assert!(check_response(&REQUEST, &RESPONSE[..6]).unwrap_err().contains("nepilnīga"));
        let other = with_crc(vec![3, 3, 4, 0, 1, 0, 2]);
        assert!(check_response(&REQUEST, &other).unwrap_err().contains("cita ierīce"));
        let short = with_crc(vec![2, 3, 2, 0, 1]);
        assert!(check_response(&REQUEST, &short).unwrap_err().contains("Gaidīti 4"));
        let exception = with_crc(vec![2, 0x83, 2]);
        assert!(check_response(&REQUEST, &exception).unwrap_err().contains("kļūda 2"));
    }

    #[test]
    fn write_frames_and_replies() {
        // Zināms piemērs no Modbus specifikācijas: reģistrā 1 ierakstīt 3.
        let single = write_register(0x11, 1, 3);
        assert_eq!(single, [0x11, 0x06, 0x00, 0x01, 0x00, 0x03, 0x9A, 0x9B]);
        assert_eq!(check_response(&single, &single), Ok(vec![]));
        let other = write_register(0x11, 1, 4);
        assert!(check_response(&single, &other).is_err());

        let many = write_registers(0x11, 1, &[0x000A, 0x0102]);
        assert_eq!(many[..11], [0x11, 0x10, 0, 1, 0, 2, 4, 0, 0x0A, 1, 2]);
        let reply = with_crc(vec![0x11, 0x10, 0, 1, 0, 2]);
        assert_eq!(check_response(&many, &reply), Ok(vec![]));

        assert_eq!(write_coil(1, 0, true)[..6], [1, 5, 0, 0, 0xFF, 0]);

        // Funkcijas 15 piemērs no Modbus specifikācijas: 10 izejas, sākot ar adresi 19.
        let on = [true, false, true, true, false, false, true, true, true, false];
        let coils = write_coils(0x11, 0x13, &on);
        assert_eq!(hex(&coils), "11 0F 00 13 00 0A 02 CD 01 BF 0B");
        assert_eq!(written_coils(&coils), on);
        assert!(is_standard(&coils) && may_write(&coils));
        let reply = with_crc(vec![0x11, 0x0F, 0, 0x13, 0, 0x0A]);
        assert_eq!(check_response(&coils, &reply), Ok(vec![]));
        let short = with_crc(vec![0x11, 0x0F, 0, 0x13, 0, 9]);
        assert!(check_response(&coils, &short).is_err());
        assert!(is_standard(&write_coils(1, 0, &[true; 1968])));
        assert!(!is_standard(&with_crc(vec![1, 15, 0, 0, 0, 9, 1, 0xFF])));
    }

    #[test]
    fn encoding_is_the_reverse_of_decoding() {
        let cases = [
            ("-5", Format::I16),
            ("65535", Format::U16),
            ("-100000", Format::I32),
            ("4294967295", Format::U32),
            ("12.5", Format::F32),
        ];
        for (text, format) in cases {
            for (hb, hw) in [(true, true), (true, false), (false, true), (false, false)] {
                let words = encode(text, format, hb, hw).unwrap();
                let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
                assert_eq!(decode(&bytes, format, 1.0, hb, hw).unwrap(), text);
            }
        }
        assert_eq!(encode("0x00DF", Format::I16, true, true), Ok(vec![223]));
        assert_eq!(encode("0xFFFF", Format::I16, true, true), Ok(vec![0xFFFF]));
        assert_eq!(encode("12,5", Format::F32, true, true), Ok(vec![0x4148, 0]));
        for bad in ["", "40000", "-32769", "0x10000", "0x", "1.5"] {
            assert!(encode(bad, Format::I16, true, true).is_err(), "{bad}");
        }
        assert!(encode("-1", Format::U16, true, true).is_err());
        assert!(encode("nan", Format::F32, true, true).is_err());
    }

    #[test]
    fn raw_code_gets_a_crc() {
        assert_eq!(raw_request("02 03 00 02 00 02"), Ok(REQUEST.to_vec()));
        assert_eq!(raw_request("020300020002"), Ok(REQUEST.to_vec()));
        // Pilnam kadram CRC otrreiz nepieliek.
        assert_eq!(raw_request("02 03 00 02 00 02 65 F8"), Ok(REQUEST.to_vec()));
        for bad in ["", "02", "02 3", "02 0G", "02 03 ž"] {
            assert!(raw_request(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ascii_lines() {
        // Piemērs ar zināmu LRC: 01 03 00 02 00 02 summa ir 08, tāpēc LRC ir F8.
        let frame = raw_request("01 03 00 02 00 02").unwrap();
        assert_eq!(to_ascii(&frame), b":010300020002F8\r\n");
        assert_eq!(from_ascii(b":010300020002F8\r\n"), Ok(frame.clone()));
        assert_eq!(from_ascii(b"\0x:010300020002f8\r"), Ok(frame.clone()));
        assert_eq!(raw_request(" :010300020002F8 "), Ok(frame.clone()));
        for bad in [&b":010300020002F9\r\n"[..], b":010300020002F8", b"0103\r\n", b":01030\r\n", b":01\r\n", b":0G\r\n", b""] {
            assert!(from_ascii(bad).is_err(), "{}", ascii_text(bad));
        }
        assert_eq!(ascii_text(b":01\xFF\r\n"), ":01<FF> CR LF");
        assert_eq!(frame_text(&frame, true), ":010300020002F8");
        let blocks = blocks_for(request_blocks(&frame), true);
        assert_eq!((blocks[4].label, &blocks[4].bytes[..]), ("block_lrc", &[0xF8][..]));
        assert_eq!(blocks_for(request_blocks(&frame), false)[4].label, "block_crc");
    }

    #[test]
    fn only_known_reads_are_harmless() {
        assert!(!may_write(&REQUEST));
        assert!(may_write(&write_register(2, 2, 0)));
        assert!(may_write(&write_coil(2, 2, true)));
        assert!(may_write(&raw_request("02 41 01").unwrap()));
        // Lasīšana ar skaitu 0 nav derīga, tāpēc arī par to nevar būt drošs.
        assert!(may_write(&raw_request("02 03 00 02 00 00").unwrap()));
    }

    #[test]
    fn blocks_cover_every_byte() {
        let labels = |blocks: &[Block]| blocks.iter().map(|b| b.label).collect::<Vec<_>>();
        let many = write_registers(2, 2, &[7, 8]);
        let odd = raw_request("02 41 01 02 03").unwrap();
        let tiny = [2, 3];
        for frame in [&REQUEST[..], &RESPONSE, &many, &odd, &tiny, &[]] {
            let all = |b: Vec<Block>| b.into_iter().flat_map(|b| b.bytes).collect::<Vec<_>>();
            assert_eq!(all(request_blocks(frame)), frame);
            assert_eq!(all(response_blocks(&REQUEST, frame)), frame);
        }
        assert_eq!(labels(&request_blocks(&REQUEST)), ["block_device", "block_function", "block_address", "block_count", "block_crc"]);
        assert_eq!(
            labels(&response_blocks(&REQUEST, &RESPONSE)),
            ["block_device", "block_function", "block_byte_count", "block_data", "block_crc"]
        );
        let error = with_crc(vec![2, 0x83, 2]);
        assert_eq!(response_blocks(&REQUEST, &error)[2].kind, BlockKind::Error);
    }

    #[test]
    fn commands_are_described() {
        assert!(describe(&REQUEST).contains("holding reģistrus: 2, sākot ar adresi 2"));
        assert!(describe(&write_registers(2, 5, &[7, 8])).contains("ierakstīt 7, 8, sākot ar adresi 5"));
        assert!(describe(&write_coil(2, 1, false)).contains("izslēgt izeju 1"));
        assert!(describe(&raw_request("02 41").unwrap()).contains("Nestandarta"));
    }

    #[test]
    fn custom_and_broadcast_replies() {
        let custom = raw_request("02 41 01").unwrap();
        let reply = with_crc(vec![2, 0x41, 9, 8, 7]);
        assert_eq!(check_response(&custom, &reply), Ok(vec![9, 8, 7]));
        assert!(check_response(&custom, &[2, 0x41]).is_err());
        assert!(check_response(&custom, &with_crc(vec![2, 0xC1, 1])).unwrap_err().contains("kļūda 1"));
        assert_eq!(check_response(&write_register(0, 1, 1), &[]), Ok(vec![]));
        // THM-V6 adresi nolasa ar ID 0, tāpēc klusums te ir kļūda.
        let address = read_request(0, 3, 0, 1);
        assert!(check_response(&address, &[]).is_err());
        assert_eq!(check_response(&address, &with_crc(vec![0, 3, 2, 0, 1])), Ok(vec![0, 1]));
    }

    #[test]
    fn formats_and_byte_order() {
        let f = 12.5f32.to_be_bytes();
        assert_eq!(decode(&f, Format::F32, 1.0, true, true).unwrap(), "12.5");
        let swapped = [f[2], f[3], f[0], f[1]];
        assert_eq!(decode(&swapped, Format::F32, 1.0, true, false).unwrap(), "12.5");
        let little = 12.5f32.to_le_bytes();
        assert_eq!(decode(&little, Format::F32, 1.0, false, false).unwrap(), "12.5");
        assert_eq!(decode(&[0xFF, 0xFE], Format::I16, 1.0, true, true).unwrap(), "-2");
        assert_eq!(decode(&[0xFF, 0xFE], Format::U16, 1.0, true, true).unwrap(), "65534");
        assert_eq!(decode(&[0, 1], Format::U32, 1.0, true, true), None);
    }
}
