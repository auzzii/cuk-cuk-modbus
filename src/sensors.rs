//! Cilne "Sensori": vairāki sensori uz vienas līnijas, adreses maiņa un scenāriji.
//! Uz līnijas vienlaikus drīkst runāt tikai viens, tāpēc sensorus lasa pēc kārtas.

use crate::controls::{zoom_header, zoom_of, zoomed, amount, number};
use crate::lang::t;
use crate::link::SIMULATOR;
use crate::modbus;
use crate::profiles::Profile;
use crate::scan::request;
use crate::theme::{self, field, palette};
use crate::window::{choice, history_cell};
use crate::{App, Connection, MAX_HISTORY, Row, Source, aligned_text, now_text, tf, with_unit};
use eframe::egui::{self, Button, CollapsingHeader, ComboBox, Grid, Label, RichText, ScrollArea, Sense, Stroke, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const CARD_WIDTH: f32 = 330.0;
const MAX_POINTS: usize = 300;
/// Vienas ierīces daļas platums un cik ilgā laikā nolasītās daļas vēsturē ir viena rinda.
const PART_WIDTH: f32 = 280.0;
const ONE_READING: Duration = Duration::from_secs(20);
const MAX_SCRIPT_LOG: usize = 200;
/// Pauze starp scenārija atkārtojumiem, lai scenārijs bez gaidīšanas nenoslogo līniju.
const ROUND_PAUSE: Duration = Duration::from_millis(200);
/// Pēc adreses maiņas sensoram vajag laiku, lai sāktu atbildēt.
const SETTLE: Duration = Duration::from_millis(500);
const VERIFY_TRIES: u8 = 3;
/// Pēc tik neveiksmēm pēc kārtas sensoru lasa retāk, lai tā gaidīšana neaizkavē pārējos.
const MAX_MISSES: u32 = 3;
const RETRY: Duration = Duration::from_secs(30);

/// Viens sensors uz līnijas. `key` nemainās, arī ja maina ID vai nosaukumu.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sensor {
    pub key: u32,
    /// Vai to lasa, kad nolasīšana ir ieslēgta (pogas "Sākt" un "Apturēt" kartītē).
    pub active: bool,
    pub profile: Profile,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Script {
    pub name: String,
    pub repeat: bool,
    pub steps: Vec<Step>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Step {
    Read { sensor: u32 },
    /// Nolasa sensoru; ja nosacījums neizpildās, nākamo soli izlaiž.
    If { sensor: u32, value: usize, above: bool, limit: f64 },
    Send { name: String, frame: Vec<u8> },
    Message { text: String },
    Wait { seconds: f64 },
}

struct Value {
    name: String,
    unit: String,
    text: String,
    number: Option<f64>,
}

#[derive(Default)]
struct Track {
    min: f64,
    max: f64,
    points: VecDeque<f64>,
}

/// Pēdējais, ko sensors atbildēja.
#[derive(Default)]
struct Live {
    values: Vec<Value>,
    tracks: Vec<Track>,
    time: String,
    error: Option<String>,
    /// Neveiksmes pēc kārtas un kad mēģināt atkal.
    misses: u32,
    retry: Option<Instant>,
}

struct LogRow {
    time: String,
    sensor: String,
    id: u8,
    /// (nosaukums, vērtība, mērvienība)
    values: Vec<(String, String, String)>,
    /// Kuri sensori (ierīces daļas) šajā rindā jau ir un kad to sāka.
    parts: Vec<u32>,
    started: Instant,
}

#[derive(Clone)]
pub struct AddressForm {
    pub key: u32,
    pub new_id: u8,
    pub register: u32,
    pub function: u8,
    /// Pieslēgts ir tikai šis sensors, tāpēc drīkst rakstīt uz kopējo ID 0.
    pub alone: bool,
    /// Tikko atvērta: jāparitina tā, lai veidlapa ir redzama.
    pub show: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    /// Vai jaunajai adresei neviens neatbild.
    Free,
    /// Pirms rakstīšanas uz kopējo ID 0: vai pārējie saraksta sensori tiešām ir atvienoti.
    Others,
    /// Vai sensors atbild uz pašreizējo adresi.
    Old,
    Write,
    Verify,
}

struct Change {
    form: AddressForm,
    phase: Phase,
    /// Sensori, kas fāzē `Others` vēl jāpārbauda.
    others: Vec<u32>,
    due: Instant,
    tries: u8,
    /// Raksta uz kopējo ID 0. Daži sensori (R4DCB08) to neklausās, tāpēc, ja pašreizējais ID
    /// ir zināms, vispirms raksta uz to.
    to_all: bool,
}

/// Scenārijs, kas pašlaik darbojas; soļi ir nokopēti sākumā.
struct Run {
    script: Script,
    next: usize,
    due: Instant,
}

/// Tas, kas pazūd, aizverot programmu.
#[derive(Default)]
pub struct State {
    pub running: bool,
    live: HashMap<u32, Live>,
    round: VecDeque<u32>,
    /// Ierīces daļas, kas vienreiz jānolasa pēc pogas "Nolasīt".
    once: VecDeque<u32>,
    due: Option<Instant>,
    pub form: Option<AddressForm>,
    change: Option<Change>,
    run: Option<Run>,
    remove: Option<u32>,
    confirm_script: Option<usize>,
    log: VecDeque<LogRow>,
    script_log: VecDeque<String>,
    /// Atvērtie grafiki: sensors un vērtības kārtas numurs.
    charts: HashSet<(u32, usize)>,
    /// Nospiesta poga "Ierakstīt sensorā"; sāk pēc kartīšu uzzīmēšanas, kad sensoru saraksts ir vietā.
    start_address: Option<AddressForm>,
    /// Kā beidzās pēdējā adreses maiņa vai izejas ieraksts; paliek kartītē, jo apakšējo rindu
    /// pārraksta nākamais nolasījums.
    pub card_result: Option<(u32, Result<String, String>)>,
    /// Kartītē izvēlētā, vēl neierakstītā izejas vērtība: sensors un rinda.
    pub outputs: HashMap<(u32, usize), f64>,
    /// Augstākās augšējās daļas augstums iepriekšējā reizē, lai visas ir vienādas.
    top_height: f32,
    #[cfg(test)]
    pub top_rects: Vec<egui::Rect>,
}

impl State {
    fn switch_chart(&mut self, chart: (u32, usize)) {
        if !self.charts.remove(&chart) {
            self.charts.insert(chart);
        }
    }


    /// Vai sensors pēdējā reizē neatbildēja.
    pub fn missed(&self, key: u32) -> bool {
        self.live.get(&key).is_some_and(|l| l.error.is_some())
    }

    /// Vai notiek kas tāds, ko nedrīkst pārtraukt ar citu komandu.
    pub fn busy(&self) -> bool {
        self.change.is_some() || self.run.is_some()
    }

    pub fn stop(&mut self) {
        self.running = false;
        self.round.clear();
        self.once.clear();
        self.change = None;
        self.run = None;
    }
}

/// Kartītē nospiesta poga, ko var izpildīt tikai pēc visu kartīšu uzzīmēšanas.
enum Action {
    Remove,
    Switch(bool),
}

/// Pārvērš atbildes baitus vērtībās pēc profila.
fn decode(p: &Profile, data: &[u8]) -> Vec<Value> {
    let count = p.count as usize;
    let mut values = Vec::new();
    let mut i = 0;
    while i < count {
        let row = p.rows.get(i).cloned().unwrap_or_default();
        let bits = modbus::is_bits(p.function);
        let text = if bits {
            data.get(i / 8).map(|byte| (byte >> (i % 8) & 1).to_string())
        } else {
            let data = data.get(i * 2..).unwrap_or_default();
            row.text(data, p.high_byte_first, p.high_word_first)
        };
        let Row { note, unit, .. } = row;
        let name = match note.trim() {
            "" => (p.first_register + i as u32).to_string(),
            note => note.to_string(),
        };
        let number = text.as_ref().and_then(|t| t.parse().ok()).filter(|n: &f64| n.is_finite());
        let text = text.unwrap_or_else(|| t("needs_two_registers"));
        values.push(Value { name, unit, text, number });
        i += if bits { 1 } else { row.format.width() };
    }
    values
}

/// Vai abi ir vienas ierīces daļas, ko rāda vienā kartītē.
fn same_group(a: &Sensor, b: &Sensor) -> bool {
    a.profile.id == b.profile.id && a.profile.same_device(&b.profile)
}

fn value_names(p: &Profile) -> Vec<(usize, String)> {
    let names = decode(p, &vec![0; p.count as usize * 2]);
    names.into_iter().map(|v| v.name).enumerate().collect()
}

impl App {
    fn sensor(&self, key: u32) -> Option<&Sensor> {
        self.settings.sensors.iter().find(|s| s.key == key)
    }

    /// Pieliek sensoru sarakstam. Ja tā ID jau ir aizņemts, dod nākamo brīvo.
    pub fn add_sensor(&mut self, profile: &Profile) -> u32 {
        let sensors = &self.settings.sensors;
        let mut profile = profile.clone();
        let taken = |id: u8| sensors.iter().any(|s| s.profile.id == id && !s.profile.same_device(&profile));
        if taken(profile.id) {
            let free = (1..=247).find(|&id| !taken(id));
            profile.id = free.unwrap_or(profile.id);
        }
        let base = profile.name.clone();
        let mut n = 2;
        while sensors.iter().any(|s| s.profile.name == profile.name) {
            profile.name = format!("{base} ({n})");
            n += 1;
        }
        let key = sensors.iter().map(|s| s.key).max().unwrap_or(0) + 1;
        self.settings.sensors.push(Sensor { key, active: true, profile });
        key
    }

    /// Pieliek ierīci ar visiem tās profiliem. Ja tā jau ir sarakstā, bet kādas daļas trūkst,
    /// pieliek trūkstošās; ja netrūkst nekā, tā ir otra tāda pati ierīce ar citu ID.
    pub fn add_device(&mut self, profile: &Profile) {
        let mut parts = profile.expand();
        if parts.len() == 1 && parts[0].device.is_empty() {
            self.add_sensor(profile);
            return;
        }
        let device = parts[0].device.clone();
        let same = |p: &Profile| p.id == profile.id && p.device == device;
        let sensors = &self.settings.sensors;
        let present: Vec<_> = sensors.iter().map(|s| &s.profile)
            .filter(|p| same(p)).map(request).collect();
        if !present.is_empty() && parts.iter().any(|p| !present.contains(&request(p))) {
            parts.retain(|p| !present.contains(&request(p)));
        } else {
            let taken = |id: u8| sensors.iter().any(|s| s.profile.id == id);
            let id = if taken(profile.id) { (1..=247).find(|&id| !taken(id)) } else { None };
            let original = device.clone();
            let mut device = device;
            let mut n = 2;
            while sensors.iter().any(|s| s.profile.device == device) {
                device = format!("{original} ({n})");
                n += 1;
            }
            for part in &mut parts {
                part.id = id.unwrap_or(part.id);
                part.rename_device(&device);
            }
        }
        let first = sensors.iter().map(|s| s.key).max().unwrap_or(0) + 1;
        let new = (first..).zip(parts).map(|(key, profile)| Sensor { key, active: true, profile });
        self.settings.sensors.extend(new);
    }

    /// Visas tās pašas ierīces daļas, arī pats sensors.
    fn group(&self, key: u32) -> Vec<u32> {
        let Some(sensor) = self.sensor(key) else { return vec![key] };
        let same = |s: &&Sensor| s.key == key || same_group(s, sensor);
        self.settings.sensors.iter().filter(same).map(|s| s.key).collect()
    }

    /// Profils ir ielādēts: parāda tā sensoru; to pašu sensoru otrreiz nepieliek.
    pub fn show_sensor(&mut self, profile: &Profile) {
        let key = |p: &Profile| (p.id, p.function, p.first_register, p.count);
        match self.settings.sensors.iter_mut().find(|s| key(&s.profile) == key(profile)) {
            Some(sensor) => {
                sensor.profile.address_register = profile.address_register;
                sensor.profile.address_function = profile.address_function;
            }
            None => {
                self.add_device(profile);
            }
        }
    }

    /// Dara nākamo darbu, kad ports ir brīvs. `true`, ja pirmās cilnes lasīšanai jāpagaida.
    pub fn sensors_tick(&mut self, ctx: &egui::Context) -> bool {
        if self.polling {
            self.sensors.running = false; // lietotājs ieslēdza lasīšanu pirmajā cilnē
        }
        if self.sensors.change.is_some() {
            self.advance_change(ctx);
            return true;
        }
        if self.advance_scan() {
            return true;
        }
        self.advance_script(ctx) || self.advance_monitor(ctx)
    }

    fn read_sensor(&mut self, profile: &Profile, source: Source) -> Result<(), String> {
        let frame = profile.frame()?;
        self.send_with(frame, source, profile.timeout);
        Ok(())
    }

    pub fn start_monitor(&mut self) {
        for sensor in &mut self.settings.sensors {
            sensor.active = true;
        }
        for live in self.sensors.live.values_mut() {
            live.misses = 0;
        }
        self.run_monitor();
    }

    fn run_monitor(&mut self) {
        self.polling = false;
        self.sensors.running = true;
        self.sensors.round.clear();
        self.sensors.due = None;
    }

    /// Kartītes poga "Sākt" vai "Apturēt": attiecas tikai uz šo sensoru.
    pub fn switch_sensor(&mut self, key: u32, on: bool) {
        let running = self.sensors.running;
        let group = self.group(key);
        for sensor in &mut self.settings.sensors {
            if group.contains(&sensor.key) {
                sensor.active = on;
            } else if !running {
                sensor.active = false; // pārējos neieslēdz līdzi
            }
        }
        if on {
            for key in &group {
                if let Some(live) = self.sensors.live.get_mut(key) {
                    live.misses = 0;
                }
            }
            self.run_monitor();
        } else {
            self.sensors.round.retain(|k| !group.contains(k));
            self.sensors.running = running && self.settings.sensors.iter().any(|s| s.active);
        }
    }

    /// Vai sensors neatbild un šajā aplī to izlaiž. Vienīgo sensoru lasa vienmēr.
    fn resting(&self, key: u32, now: Instant) -> bool {
        let Some(sensor) = self.sensor(key) else { return false };
        let several = self.settings.sensors.iter().any(|s| s.active && s.key != key && !same_group(s, sensor));
        let live = self.sensors.live.get(&key);
        several && live.is_some_and(|l| l.misses >= MAX_MISSES && l.retry.is_some_and(|r| now < r))
    }

    fn advance_monitor(&mut self, ctx: &egui::Context) -> bool {
        while let Some(key) = self.sensors.once.pop_front() {
            let Some(profile) = self.sensor(key).map(|s| s.profile.clone()) else { continue };
            match self.read_sensor(&profile, Source::Monitor(key)) {
                Ok(()) => return true,
                Err(error) => self.store(key, Err(error), false),
            }
        }
        if !self.sensors.running {
            return false;
        }
        if self.sensors.round.is_empty() {
            let now = Instant::now();
            let wait = self.sensors.due.map_or(Duration::ZERO, |due| due.saturating_duration_since(now));
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return false;
            }
            let active: Vec<u32> = self.settings.sensors.iter().filter(|s| s.active).map(|s| s.key).collect();
            let interval = Duration::from_secs_f64(self.settings.sensor_interval);
            self.sensors.round = active.iter().copied().filter(|&key| !self.resting(key, now)).collect();
            self.sensors.due = Some(now + interval);
            if !active.is_empty() && self.sensors.round.is_empty() {
                ctx.request_repaint_after(interval); // visi uz laiku klusē
                return false;
            }
            if active.is_empty() {
                self.sensors.running = false;
                self.status = Err(t("sensors_none_active"));
                return false;
            }
        }
        let Some(key) = self.sensors.round.pop_front() else { return false };
        let Some(profile) = self.sensor(key).map(|s| s.profile.clone()) else { return false };
        if let Err(error) = self.read_sensor(&profile, Source::Monitor(key)) {
            self.store(key, Err(error), false);
            return false;
        }
        true
    }

    /// Atbilde uz komandu, ko sūtīja šī cilne.
    pub fn sensor_reply(&mut self, source: Source, response: &[u8], silent: bool, result: Result<Vec<u8>, String>) {
        match source {
            Source::Monitor(key) => self.store(key, result, silent),
            Source::Address => {
                let key = self.sensors.change.as_ref().map(|c| c.form.key);
                self.change_reply(response, silent, result);
                if let Some(key) = key.filter(|_| self.sensors.change.is_none()) {
                    self.sensors.card_result = Some((key, self.status.clone()));
                }
            }
            Source::Output(key) => {
                // Ierakstīto uzreiz nolasa, lai kartītē ir tas, ko tiešām rāda ierīce.
                if result.is_ok() {
                    self.sensors.once.push_back(key);
                }
                self.status = result.map(|_| t("status_written"));
                self.sensors.card_result = Some((key, self.status.clone()));
            }
            Source::Script => self.script_reply(result, silent),
            _ => {}
        }
    }

    fn store(&mut self, key: u32, result: Result<Vec<u8>, String>, silent: bool) {
        let group = self.group(key);
        let Some(sensor) = self.sensor(key) else { return };
        let whole = if group.len() > 1 { sensor.profile.device_name() } else { &sensor.profile.name };
        let (name, id) = (whole.to_string(), sensor.profile.id);
        let values = result.map(|data| decode(&sensor.profile, &data));
        let live = self.sensors.live.entry(key).or_default();
        let time = now_text();
        live.time = time.get(11..).unwrap_or_default().into();
        match values {
            Err(error) => {
                self.status = Err(format!("{name}: {error}"));
                live.misses += 1;
                live.error = Some(error.clone());
                live.retry = Some(Instant::now() + RETRY);
                let (misses, time) = (live.misses, live.time.clone());
                // Ierīce klusē: pārējās daļas šajā aplī nejautā, lai neaizkavē citus sensorus.
                if silent {
                    self.sensors.round.retain(|k| !group.contains(k));
                    self.sensors.once.retain(|k| !group.contains(k));
                    for &other in group.iter().filter(|&&k| k != key) {
                        let live = self.sensors.live.entry(other).or_default();
                        live.error = Some(error.clone());
                        live.misses = misses;
                        live.time = time.clone();
                        live.retry = Some(Instant::now() + RETRY);
                    }
                }
            }
            Ok(values) => {
                live.error = None;
                live.misses = 0;
                live.tracks.resize_with(values.len(), Track::default);
                for (track, number) in live.tracks.iter_mut().zip(values.iter().map(|v| v.number)) {
                    let Some(number) = number else { continue };
                    let first = track.points.is_empty();
                    track.min = if first { number } else { track.min.min(number) };
                    track.max = if first { number } else { track.max.max(number) };
                    track.points.push_back(number);
                    if track.points.len() > MAX_POINTS {
                        track.points.pop_front();
                    }
                }
                let cells = values.iter().map(|v| (v.name.clone(), v.text.clone(), v.unit.clone())).collect();
                live.values = values;
                // Vienas ierīces daļas, kas nolasītas pēc kārtas, ir viena vēstures rinda.
                let same = |row: &&mut LogRow| row.id == id && row.parts.iter().any(|k| group.contains(k));
                match self.sensors.log.iter_mut().rev().take(50).find(same) {
                    Some(row) if !row.parts.contains(&key) && row.started.elapsed() < ONE_READING => {
                        row.parts.push(key);
                        row.values.extend::<Vec<_>>(cells);
                    }
                    _ => self.sensors.log.push_back(LogRow {
                        time,
                        sensor: name.clone(),
                        id,
                        values: cells,
                        parts: vec![key],
                        started: Instant::now(),
                    }),
                }
                if self.sensors.log.len() > MAX_HISTORY {
                    self.sensors.log.pop_front();
                }
                // Scenārija teksts, piemēram, brīdinājums, nedrīkst uzreiz pazust.
                if self.sensors.run.is_none() {
                    self.status = Ok(tf!("sensor_read", name = name));
                }
            }
        }
    }

    // ---- Adreses maiņa ----

    fn address_form(sensor: &Sensor, register: u32, others: &[(u32, u8)]) -> AddressForm {
        let new_id = (1..=247).find(|&id| others.iter().all(|&(_, other)| other != id));
        AddressForm {
            key: sensor.key,
            new_id: new_id.unwrap_or(1),
            register,
            function: sensor.profile.address_function,
            alone: false,
            show: true,
        }
    }

    pub fn start_change(&mut self, form: AddressForm) {
        // Simulators atbild uz jebkuru ID, tāpēc tam brīvu adresi meklēt nevar.
        let phase = if self.settings.port.name == SIMULATOR { Phase::Old } else { Phase::Free };
        self.status = Ok(t("address_working"));
        self.sensors.form = None;
        self.sensors.card_result = None;
        let own = self.sensor(form.key).map_or(0, |s| s.profile.id);
        let others = self.settings.sensors.iter().filter(|s| s.key != form.key && s.profile.id != own);
        let others = others.map(|s| s.key).collect();
        let to_all = form.alone && self.sensor(form.key).is_some_and(|s| s.profile.address_by_broadcast());
        self.sensors.change = Some(Change { form, phase, others, due: Instant::now(), tries: 0, to_all });
    }

    fn advance_change(&mut self, ctx: &egui::Context) {
        let Some(change) = &self.sensors.change else { return };
        let wait = change.due.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        let (form, phase) = (change.form.clone(), change.phase);
        let key = match (phase, change.others.first()) {
            (Phase::Others, Some(&other)) => other,
            _ => form.key,
        };
        let Some(mut profile) = self.sensor(key).map(|s| s.profile.clone()) else {
            self.sensors.change = None;
            return;
        };
        if phase == Phase::Write {
            let id = if change.to_all { 0 } else { profile.id };
            let address = (form.register.saturating_sub(profile.offset)).min(65535) as u16;
            let frame = if form.function == 6 {
                modbus::write_register(id, address, form.new_id as u16)
            } else {
                modbus::write_registers(id, address, &[form.new_id as u16])
            };
            self.send_with(frame, Source::Address, profile.timeout);
            return;
        }
        if matches!(phase, Phase::Free | Phase::Verify) {
            profile.id = form.new_id;
        }
        if let Err(error) = self.read_sensor(&profile, Source::Address) {
            self.sensors.change = None;
            self.sensors.card_result = Some((form.key, Err(error.clone())));
            self.status = Err(error);
        }
    }

    fn change_reply(&mut self, response: &[u8], silent: bool, result: Result<Vec<u8>, String>) {
        let Some(mut change) = self.sensors.change.take() else { return };
        let id = change.form.new_id;
        let old = self.sensor(change.form.key).map_or(0, |s| s.profile.id);
        match change.phase {
            // Arī bojāta atbilde nozīmē, ka tur kāds ir.
            Phase::Free if !silent => {
                self.status = Err(tf!("address_taken", id = id));
                return;
            }
            Phase::Free if change.form.alone && !change.others.is_empty() => change.phase = Phase::Others,
            Phase::Free => change.phase = Phase::Old,
            Phase::Others if !silent => {
                let other = change.others.first().and_then(|&key| self.sensor(key));
                let (name, id) = other.map_or_else(Default::default, |s| (s.profile.name.clone(), s.profile.id));
                self.status = Err(tf!("address_others", name = name, id = id));
                return;
            }
            Phase::Others => {
                change.others.remove(0);
                if change.others.is_empty() {
                    change.phase = Phase::Old;
                }
            }
            Phase::Old => match result {
                Ok(_) => change.phase = Phase::Write,
                // Pašreizējā adrese var nebūt zināma, tāpēc klusums netraucē rakstīt uz ID 0.
                Err(_) if change.form.alone && silent => {
                    change.to_all = true;
                    change.phase = Phase::Write;
                }
                // Bojāta atbilde: divi sensori ar vienu ID runā reizē.
                Err(_) if change.form.alone && response.get(1).is_none_or(|f| f & 0x80 == 0) => {
                    self.status = Err(t("address_several"));
                    return;
                }
                Err(_) if change.form.alone => change.phase = Phase::Write,
                Err(_) => {
                    self.status = Err(tf!("address_no_sensor", id = old));
                    return;
                }
            },
            Phase::Write => {
                // Sensors var atbildēt no vecās, jaunās adreses vai nemaz, tāpēc rezultātu
                // rāda pārbaude. Tikai skaidrs atteikums aptur uzreiz.
                if let Err(error) = result
                    && !(change.form.alone && !change.to_all)
                    && response.get(1).is_some_and(|f| f & 0x80 != 0)
                {
                    self.status = Err(tf!("address_refused", error = error));
                    return;
                }
                change.phase = Phase::Verify;
                change.due = Instant::now() + SETTLE;
            }
            Phase::Verify if result.is_ok() => {
                let group = self.group(change.form.key);
                for s in self.settings.sensors.iter_mut().filter(|s| group.contains(&s.key)) {
                    s.profile.id = id;
                }
                if self.settings.id == old {
                    self.settings.id = id; // pirmajā cilnē ir tas pats sensors
                }
                self.status = Ok(tf!("address_done", old = old, new = id));
                return;
            }
            Phase::Verify => {
                change.tries += 1;
                if change.tries >= VERIFY_TRIES && change.form.alone && !change.to_all {
                    (change.to_all, change.phase, change.tries) = (true, Phase::Write, 0);
                } else if change.tries >= VERIFY_TRIES {
                    self.status = Err(tf!("address_not_verified", id = id));
                    return;
                }
                change.due = Instant::now() + SETTLE;
            }
        }
        self.sensors.change = Some(change);
    }

    // ---- Scenāriji ----

    fn script_error(&self, script: &Script) -> Option<String> {
        if script.steps.is_empty() {
            return Some(t("script_empty"));
        }
        for (i, step) in script.steps.iter().enumerate() {
            let good = match step {
                Step::Read { sensor } => self.sensor(*sensor).is_some(),
                Step::If { sensor, value, .. } => {
                    self.sensor(*sensor).is_some_and(|s| *value < value_names(&s.profile).len())
                }
                Step::Send { frame, .. } => frame.len() >= 4,
                Step::Message { text } => !text.trim().is_empty(),
                Step::Wait { .. } => true,
            };
            if !good {
                return Some(tf!("script_bad_step", number = i + 1));
            }
        }
        None
    }

    pub fn start_script(&mut self, script: Script) {
        self.sensors.confirm_script = None;
        self.sensors.script_log.clear();
        self.note(tf!("script_started", name = script.name));
        self.sensors.run = Some(Run { script, next: 0, due: Instant::now() });
    }

    fn note(&mut self, text: String) {
        let time = now_text();
        let line = format!("{}  {text}", time.get(11..).unwrap_or_default());
        self.status = Ok(text);
        self.sensors.script_log.push_back(line);
        if self.sensors.script_log.len() > MAX_SCRIPT_LOG {
            self.sensors.script_log.pop_front();
        }
    }

    fn fail_script(&mut self, error: String) {
        let number = self.sensors.run.take().map_or(0, |r| r.next + 1);
        let text = tf!("script_failed", number = number, error = error);
        self.note(text.clone());
        self.status = Err(text);
    }

    /// Izpilda soļus līdz pirmajam, kam kaut kas jāsūta vai jāgaida. `true`, ja nosūtīja.
    fn advance_script(&mut self, ctx: &egui::Context) -> bool {
        loop {
            let Some(run) = &mut self.sensors.run else { return false };
            let wait = run.due.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return false;
            }
            let Some(step) = run.script.steps.get(run.next).cloned() else {
                if run.script.repeat {
                    run.next = 0;
                    run.due = Instant::now() + ROUND_PAUSE;
                    continue;
                }
                let name = run.script.name.clone();
                self.sensors.run = None;
                self.note(tf!("script_done", name = name));
                return false;
            };
            match step {
                Step::Wait { seconds } => {
                    run.next += 1;
                    run.due = Instant::now() + Duration::from_secs_f64(seconds.clamp(0.0, 86400.0));
                }
                Step::Message { text } => {
                    run.next += 1;
                    self.note(text);
                }
                Step::Send { frame, .. } => {
                    self.send(frame, Source::Script);
                    return true;
                }
                Step::Read { sensor } | Step::If { sensor, .. } => {
                    let profile = self.sensor(sensor).map(|s| s.profile.clone());
                    let sent = match profile {
                        Some(profile) => self.read_sensor(&profile, Source::Script),
                        None => Err(t("script_no_sensor")),
                    };
                    if let Err(error) = sent {
                        self.fail_script(error);
                        return false;
                    }
                    return true;
                }
            }
        }
    }

    fn script_reply(&mut self, result: Result<Vec<u8>, String>, silent: bool) {
        let Some(run) = &mut self.sensors.run else { return };
        let Some(step) = run.script.steps.get(run.next).cloned() else { return };
        run.next += 1;
        match step {
            Step::Send { name, .. } => match result {
                Ok(_) => self.note(tf!("script_sent", name = name)),
                Err(error) => {
                    // Pēc neizdevušās komandas nākamie soļi var būt bīstami.
                    if let Some(run) = &mut self.sensors.run {
                        run.next -= 1;
                    }
                    self.fail_script(error);
                }
            },
            Step::Read { sensor } => {
                self.store(sensor, result, silent);
                let line = self.live_line(sensor);
                self.note(line);
            }
            Step::If { sensor, value, above, limit } => {
                self.store(sensor, result, silent);
                let live = self.sensors.live.get(&sensor).filter(|l| l.error.is_none());
                let found = live.and_then(|l| l.values.get(value)).and_then(|v| Some((v.name.clone(), v.number?)));
                let (yes, text) = match found {
                    Some((name, number)) => {
                        let yes = if above { number > limit } else { number < limit };
                        let sign = if above { '>' } else { '<' };
                        let answer = if yes { t("script_yes") } else { t("script_no") };
                        (yes, format!("{name} {number} {sign} {limit}: {answer}"))
                    }
                    // Bez svaigas vērtības nosacījums nekad nav izpildīts.
                    None => (false, self.live_line(sensor)),
                };
                if !yes && let Some(run) = &mut self.sensors.run {
                    run.next += 1;
                }
                self.note(text);
            }
            _ => {}
        }
    }

    fn live_line(&self, key: u32) -> String {
        let name = self.sensor(key).map_or(String::new(), |s| s.profile.name.clone());
        let text = match self.sensors.live.get(&key) {
            Some(Live { error: Some(error), .. }) => error.clone(),
            Some(live) => {
                let values = live.values.iter().map(|v| with_unit(&v.text, &v.unit));
                values.collect::<Vec<_>>().join("   ")
            }
            None => t("nothing"),
        };
        format!("{name}: {text}")
    }

    /// Scenārija gaita un poga "Apturēt" loga apakšējā joslā.
    pub fn script_status(&mut self, ui: &mut Ui) {
        let Some(run) = &self.sensors.run else { return };
        let (name, total) = (run.script.name.clone(), run.script.steps.len());
        let number = (run.next + 1).min(total);
        ui.horizontal(|ui| {
            if ui.add(theme::primary(ui, t("stop"))).clicked() {
                self.sensors.run = None;
                self.note(tf!("script_stopped", name = name));
            }
            ui.label(tf!("script_running", name = name, number = number, total = total));
        });
    }

    // ---- Logs ----

    /// `free`: logus var bīdīt; šaurā logā tie vienmēr ir cits zem cita.
    pub fn sensors_panel(&mut self, ui: &mut Ui, free: bool) {
        self.tiles.begin(ui, free);
        if !free || self.settings.layout.is_empty() {
            self.top_parts(ui, None);
            self.sensor_cards(ui, None);
            self.tile(ui, "scripts", Self::scripts_view);
            return;
        }
        // Platums un aptuvenais augstums tiem, kam vietas vēl nav.
        let all = ui.available_width();
        let mut tiles = vec![("sensors".to_string(), all * 0.5, 130.0), ("scan_title".into(), all * 0.5, 130.0)];
        if self.scan.shown {
            tiles.push(("scan_found".into(), self.card_width(), 250.0));
        }
        let sensors = &self.settings.sensors;
        for (i, sensor) in sensors.iter().enumerate() {
            if sensors[..i].iter().any(|s| same_group(s, sensor)) {
                continue;
            }
            let device = sensors[i + 1..].iter().any(|s| same_group(s, sensor));
            let (width, height) = if device { (all, 900.0) } else { (self.card_width() + 40.0, 380.0) };
            tiles.push((format!("sensor {}", sensor.key), width, height));
        }
        tiles.push(("scripts".into(), all, 200.0));
        self.place_tiles(&tiles);
        for (key, ..) in tiles {
            match key.strip_prefix("sensor ").and_then(|k| k.parse().ok()) {
                Some(sensor) => self.sensor_cards(ui, Some(sensor)),
                None if key == "scripts" => self.tile(ui, &key, Self::scripts_view),
                None => self.top_parts(ui, Some(&key)),
            }
        }
    }

    /// Ar mazākiem burtiem rindā ietilpst vairāk kartīšu.
    fn card_width(&self) -> f32 {
        (CARD_WIDTH * self.settings.zoom.all as f32 / 100.0).max(230.0)
    }

    /// `only`: tikai šī sensora kartīte (kad vietas ir izvēlējies lietotājs).
    fn sensor_cards(&mut self, ui: &mut Ui, only: Option<u32>) {
        let now = Instant::now();
        let keys = self.settings.sensors.iter().filter(|s| self.sensors.running && s.active);
        let resting: Vec<u32> = keys.map(|s| s.key).filter(|&key| self.resting(key, now)).collect();
        // Uz laiku izņem, lai kartītes var mainīt sensoru un reizē lietot pārējo programmu.
        let mut sensors = std::mem::take(&mut self.settings.sensors);
        let ids: Vec<(u32, u8)> = sensors.iter().map(|s| (s.key, s.profile.id)).collect();
        // Vienas ierīces profiliem kopīgs ID ir pareizi, citiem par to brīdina.
        let clash = |s: &Sensor| {
            let mut others = sensors.iter().filter(|o| o.key != s.key && o.profile.id == s.profile.id);
            others.any(|o| !o.profile.same_device(&s.profile))
        };
        let clashes: Vec<u32> = sensors.iter().filter(|s| clash(s)).map(|s| s.key).collect();
        let gap = ui.spacing().item_spacing.x;
        let columns = ((ui.available_width() + gap) / (self.card_width() + gap)).max(1.0) as usize;
        let columns = if only.is_some() { 1 } else { columns };
        let mut remove = None;
        let mut switch = None;
        // Ierīcei ar vairākiem profiliem ir viena plata kartīte zem pārējām.
        let mut groups: Vec<Vec<&mut Sensor>> = Vec::new();
        for sensor in &mut sensors {
            match groups.iter_mut().find(|g| same_group(g[0], sensor)) {
                Some(group) => group.push(sensor),
                None => groups.push(vec![sensor]),
            }
        }
        groups.retain(|g| only.is_none_or(|key| g[0].key == key));
        let (mut devices, mut singles): (Vec<_>, Vec<_>) = groups.into_iter().partition(|g| g.len() > 1);
        let lines = singles.chunks_mut(columns).map(|line| (columns, line));
        for (columns, line) in lines.chain(devices.chunks_mut(1).map(|line| (1, line))) {
            ui.columns(columns, |uis| {
                for (parts, ui) in line.iter_mut().zip(uis) {
                    let key = parts[0].key;
                    self.tile(ui, &format!("sensor {key}"), |app, ui| {
                        let name = format!("sensor {key}");
                        let mut percent = app.percent(&name);
                        app.card_title(ui, &mut percent, parts);
                        app.set_percent(&name, percent);
                        zoomed(ui, percent, |ui| {
                            match app.sensor_card(ui, parts, &ids, &clashes, resting.contains(&key)) {
                                Some(Action::Remove) => remove = Some(parts.iter().map(|s| s.key).collect::<Vec<_>>()),
                                Some(Action::Switch(on)) => switch = Some((key, on)),
                                None => {}
                            }
                            if parts.len() > 1 {
                                app.parts_view(ui, parts);
                            }
                        });
                    });
                }
            });
        }
        if let Some(keys) = remove {
            sensors.retain(|s| !keys.contains(&s.key));
            self.sensors.live.retain(|key, _| !keys.contains(key));
            self.sensors.charts.retain(|(key, _)| !keys.contains(key));
            self.sensors.outputs.retain(|(key, _), _| !keys.contains(key));
            for key in keys.iter().map(|key| format!("sensor {key}")) {
                self.settings.layout.retain(|p| p.key != key);
                self.settings.tile_zoom.remove(&key);
            }
            self.sensors.remove = None;
        }
        self.settings.sensors = sensors;
        if let Some(form) = self.sensors.start_address.take() {
            self.start_change(form);
        }
        if let Some((key, on)) = switch {
            self.switch_sensor(key, on);
            ui.ctx().request_repaint();
        }
    }

    /// Nolasīšana, ID meklēšana un, kad ir meklēts, atrastais: vienāda augstuma daļas, katrai
    /// savs izmērs.
    fn top_parts(&mut self, ui: &mut Ui, only: Option<&str>) {
        type Part = (&'static str, fn(&mut App, &mut Ui));
        let parts: [Part; 3] = [
            ("sensors", Self::sensors_header),
            ("scan_title", Self::scan_view),
            ("scan_found", Self::found_view),
        ];
        let count = if self.scan.shown { 3 } else { 2 };
        let beside = only.is_none() && ui.available_width() >= 300.0 * count as f32;
        let height = if beside { self.sensors.top_height } else { 0.0 };
        let mut tallest = 0.0f32;
        #[cfg(test)]
        self.sensors.top_rects.clear();
        ui.columns(if beside { count } else { 1 }, |uis| {
            for (i, (title, view)) in parts.into_iter().take(count).enumerate() {
                if only.is_some_and(|key| key != title) {
                    continue;
                }
                let ui = &mut uis[if beside { i } else { 0 }];
                self.tile(ui, title, |app, ui| {
                    let mut percent = app.percent(title);
                    zoom_header(ui, &mut percent, |ui| {
                        ui.heading(t(title));
                    });
                    app.set_percent(title, percent);
                    zoomed(ui, percent, |ui| view(app, ui));
                    tallest = tallest.max(ui.min_rect().height());
                    let full = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(0.0, height));
                    ui.expand_to_include_rect(full);
                });
                #[cfg(test)]
                self.sensors.top_rects.push(self.tiles.screen_rect(title).unwrap());
            }
        });
        if beside && tallest != self.sensors.top_height {
            self.sensors.top_height = tallest;
            ui.ctx().request_repaint();
        }
    }

    fn sensors_header(&mut self, ui: &mut Ui) {
        ui.weak(if self.settings.sensors.is_empty() { t("sensors_empty") } else { t("sensors_hint") });
        ui.horizontal_wrapped(|ui| {
            let mut add = None;
            ui.menu_button(t("sensor_add"), |ui| {
                for profile in &self.settings.profiles {
                    if ui.button(&profile.name).clicked() {
                        add = Some(profile.clone());
                    }
                }
                if self.settings.profiles.is_empty() {
                    ui.weak(t("profiles_empty"));
                }
            });
            if let Some(profile) = add {
                self.add_device(&profile);
            }
            if self.sensors.running {
                if ui.add(theme::primary(ui, t("sensors_stop"))).clicked() {
                    self.sensors.running = false;
                }
            } else {
                let ready = self.connection == Connection::Open && !self.settings.sensors.is_empty();
                if ui.add_enabled(ready, theme::primary(ui, t("sensors_start"))).clicked() {
                    self.start_monitor();
                    ui.ctx().request_repaint();
                }
            }
            ui.label(t("sensors_every"));
            amount(ui, "sensor_interval", &mut self.settings.sensor_interval, 0.5..=3600.0, 0.5, " s");
        });
        if self.connection != Connection::Open {
            ui.weak(t("connect_first"));
        } else if self.sensors.running {
            ui.colored_label(palette(ui).green, t("sensors_on"));
        } else if !self.settings.sensors.is_empty() {
            ui.colored_label(palette(ui).orange, t("sensors_off"));
        }
        if self.tiles.free {
            ui.weak(t("layout_hint"));
        }
    }

    /// Kartītes pirmā rinda: vai lasa, nosaukums un burtu izmērs.
    fn card_title(&mut self, ui: &mut Ui, percent: &mut u16, parts: &mut [&mut Sensor]) {
        let (active, several) = (parts.iter().any(|s| s.active), parts.len() > 1);
        let keys: Vec<u32> = parts.iter().map(|s| s.key).collect();
        zoom_header(ui, percent, |ui| {
            // Zaļš: lasa; oranžs: neatbild; pelēks: apturēts.
            let on = self.sensors.running && active;
            let failed = keys.iter().any(|&key| self.sensors.missed(key));
            let color = match (on, failed) {
                (true, false) => palette(ui).green,
                (true, true) => palette(ui).orange,
                _ => ui.visuals().weak_text_color(),
            };
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, color);
            let width = (ui.available_size_before_wrap().x - 20.0).max(80.0);
            if !several {
                ui.add(field(&mut parts[0].profile.name).desired_width(width));
                return;
            }
            let mut device = parts[0].profile.device.clone();
            let changed = ui.add(field(&mut device).desired_width(width.min(CARD_WIDTH))).changed();
            // Tukšs nosaukums daļas sadalītu atsevišķās kartītēs.
            if changed && !device.trim().is_empty() {
                parts.iter_mut().for_each(|s| s.profile.rename_device(&device));
            }
        });
    }

    /// Kāpēc sensoru pašlaik nevar nolasīt (valodas faila atslēga).
    fn busy_reason(&self) -> Option<&'static str> {
        if self.sensors.change.is_some() {
            Some("wait_address")
        } else if self.sensors.run.is_some() {
            Some("wait_script")
        } else if self.scan.running() {
            Some("wait_scan")
        } else {
            None
        }
    }

    fn sensor_card(
        &mut self,
        ui: &mut Ui,
        parts: &mut [&mut Sensor],
        ids: &[(u32, u8)],
        clashes: &[u32],
        resting: bool,
    ) -> Option<Action> {
        let keys: Vec<u32> = parts.iter().map(|s| s.key).collect();
        // ID meklēšana saraksta sensorus neaiztiek, tāpēc tad ID un sarakstu drīkst mainīt.
        let (key, locked, several) = (keys[0], self.sensors.busy(), keys.len() > 1);
        let busy = locked || self.scan.running();
        let reason = self.busy_reason();
        let active = parts.iter().any(|s| s.active);
        let before = parts[0].profile.id;
        let mut id = before;
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.weak(t("device_id")).on_hover_text(t("sensor_id_hint"));
            let field = ui.add_enabled_ui(!locked, |ui| number(ui, "id", &mut id, 1..=254));
            if locked && let Some(reason) = reason {
                field.response.on_hover_text(t(reason));
            }
            if self.sensors.running && active {
                if ui.button(t("stop")).on_hover_text(t("sensor_stop_hint")).clicked() {
                    action = Some(Action::Switch(false));
                }
            } else {
                let ready = self.connection == Connection::Open;
                let start = ui.add_enabled(ready, theme::primary(ui, t("sensor_start")));
                if start.on_hover_text(t("sensor_start_hint")).clicked() {
                    action = Some(Action::Switch(true));
                }
            }
        });
        if id != before {
            for part in parts.iter_mut() {
                part.profile.id = id;
                self.sensors.live.remove(&part.key); // vecās vērtības ir no citas adreses
            }
        }
        let sensor = &*parts[0];
        let others: Vec<(u32, u8)> = ids.iter().copied().filter(|(k, _)| !keys.contains(k)).collect();
        let orange = palette(ui).orange;
        if clashes.contains(&key) {
            ui.colored_label(orange, t("sensor_same_id"));
        }
        let (p, port) = (&sensor.profile, &self.settings.port);
        let line = (port.baud, port.data_bits, port.parity, port.stop_bits, self.settings.ascii);
        if port.name != SIMULATOR && (p.baud, p.data_bits, p.parity, p.stop_bits, p.ascii) != line {
            let text = tf!("sensor_other_port", baud = p.baud, data = p.data_bits, parity = p.parity, stop = p.stop_bits);
            ui.colored_label(orange, text);
        }
        match self.sensors.live.get(&key) {
            _ if several => {} // vērtības ir zem pogām, citādi līdz tām būtu jāritina
            Some(live) => {
                let clicked = live_view(ui, live, |i| self.sensors.charts.contains(&(key, i)));
                if let Some(i) = clicked {
                    self.sensors.switch_chart((key, i));
                }
            }
            None => match reason {
                Some(reason) => _ = ui.colored_label(orange, t(reason)),
                None => _ = ui.weak(t("no_results")),
            },
        }
        for part in parts.iter() {
            self.output_view(ui, part);
        }
        if resting {
            ui.colored_label(orange, tf!("sensor_resting", seconds = RETRY.as_secs()));
        }
        if let Some(mut form) = self.sensors.form.take_if(|f| f.key == key) {
            if self.address_view(ui, sensor, &mut form, &others) {
                self.sensors.form = Some(form);
            }
            return action;
        }
        if self.sensors.remove == Some(key) {
            let mut remove = false;
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(palette(ui).red, t("sensor_confirm_remove"));
                remove = ui.button(t("yes_delete")).clicked();
                if ui.button(t("cancel")).clicked() {
                    self.sensors.remove = None;
                }
            });
            return if remove { Some(Action::Remove) } else { action };
        }
        if self.sensors.change.as_ref().is_some_and(|c| keys.contains(&c.form.key)) {
            ui.colored_label(orange, t("address_working"));
        } else if let Some((_, result)) = self.sensors.card_result.as_ref().filter(|(k, _)| keys.contains(k)) {
            match result {
                Ok(text) => ui.colored_label(palette(ui).green, text),
                Err(text) => ui.colored_label(palette(ui).red, text),
            };
        }
        ui.horizontal_wrapped(|ui| {
            let mut read = ui.add_enabled(self.can_send(), Button::new(t("read_button")));
            if let Some(reason) = reason {
                read = read.on_disabled_hover_text(t(reason));
            }
            if read.clicked() {
                match sensor.profile.frame() {
                    _ if several => {
                        self.sensors.once = keys.iter().copied().collect();
                        ui.ctx().request_repaint();
                    }
                    Ok(frame) => self.queued = Some((frame, Source::Monitor(key))),
                    Err(error) => self.status = Err(error),
                }
            }
            // Dažiem sensoriem ID maina tikai ar slēdzīšiem; tad pogas nav.
            if let Some(register) = sensor.profile.address_register
                && ui.add_enabled(!busy, Button::new(t("address_change"))).clicked()
            {
                self.sensors.card_result = None;
                self.sensors.form = Some(Self::address_form(sensor, register, ids));
            }
            if ui.add_enabled(!locked, Button::new(t("delete"))).clicked() {
                self.sensors.remove = Some(key);
            }
        });
        action
    }

    /// Izejas vērtību iestatīšana. Ierīcē neko nemaina, kamēr nav nospiesta poga.
    fn output_view(&mut self, ui: &mut Ui, sensor: &Sensor) {
        let (key, p) = (sensor.key, &sensor.profile);
        for (i, number, name, (low, high)) in p.outputs() {
            let row = &p.rows[i];
            // Kamēr cits nav izvēlēts, rāda to, kas ierīcē ir tagad.
            let now = self.sensors.live.get(&key).and_then(|l| l.values.get(number)?.number);
            let chosen = self.sensors.outputs.get(&(key, i)).copied().or(now).unwrap_or(low).clamp(low, high);
            let mut value = chosen;
            ui.push_id(("output", key, i), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(name);
                    let suffix = if row.unit.is_empty() { String::new() } else { format!(" {}", row.unit) };
                    let step = (row.scale.abs() * 10.0).min(1.0);
                    amount(ui, "value", &mut value, low..=high, step, &suffix);
                    if value != chosen {
                        self.sensors.outputs.insert((key, i), value);
                    }
                    let button = ui.add_enabled(self.can_send(), theme::warning(ui, t("output_write")));
                    let button = button.on_hover_text(tf!("output_limits", min = low, max = high));
                    if button.clicked() {
                        self.sensors.card_result = None;
                        match p.write_frame(i, value) {
                            Ok(frame) => self.queued = Some((frame, Source::Output(key))),
                            Err(error) => self.sensors.card_result = Some((key, Err(error))),
                        }
                        ui.ctx().request_repaint();
                    }
                });
            });
        }
    }

    /// Ierīces daļas blakus; katru var aizvērt, nospiežot uz nosaukuma.
    fn parts_view(&mut self, ui: &mut Ui, parts: &[&mut Sensor]) {
        let mut clicked = None;
        let live = |s: &Sensor| self.sensors.live.get(&s.key);
        // Kļūda parasti visām daļām ir viena, tāpēc to raksta vienreiz.
        let mut errors: Vec<&str> = Vec::new();
        for (part, live) in parts.iter().filter_map(|s| Some((s, live(s)?))) {
            if let Some(error) = &live.error
                && !errors.contains(&error.as_str())
            {
                errors.push(error);
                let name = part.profile.part_name();
                ui.colored_label(palette(ui).red, format!("{}  {name}: {error}", live.time));
            }
        }
        let gap = ui.spacing().item_spacing.x;
        let columns = ((ui.available_width() + gap) / (PART_WIDTH * zoom_of(ui) + gap)).max(1.0) as usize;
        for line in parts.chunks(columns) {
            ui.columns(columns, |uis| {
                for (part, ui) in line.iter().zip(uis) {
                    let title = RichText::new(part.profile.part_name()).strong();
                    CollapsingHeader::new(title).id_salt(part.key).default_open(true).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let fresh = live(part).filter(|l| !l.values.is_empty());
                        let names = value_names(&part.profile);
                        for (i, name) in names {
                            let row = fresh.and_then(|l| Some((l, l.values.get(i)?, l.tracks.get(i)?)));
                            let Some((live, value, track)) = row else {
                                ui.horizontal(|ui| {
                                    ui.weak(name);
                                    ui.weak("-");
                                });
                                continue;
                            };
                            let open = self.sensors.charts.contains(&(part.key, i));
                            if value_row(ui, i, value, track, live.error.is_some(), open) {
                                clicked = Some((part.key, i));
                            }
                        }
                    });
                }
            });
        }
        let last = parts.iter().filter_map(|s| live(s)).filter(|l| l.error.is_none()).map(|l| &l.time).max();
        if let Some(time) = last {
            ui.weak(tf!("sensor_time", time = time));
            ui.weak(t("chart_click"));
        }
        if let Some(chart) = clicked {
            self.sensors.switch_chart(chart);
        }
    }

    /// Atgriež `false`, kad veidlapa ir jāaizver.
    fn address_view(&mut self, ui: &mut Ui, sensor: &Sensor, form: &mut AddressForm, others: &[(u32, u8)]) -> bool {
        ui.separator();
        ui.strong(t("address_title"));
        let offset = sensor.profile.offset;
        Grid::new("address").num_columns(2).show(ui, |ui| {
            ui.weak(t("address_new"));
            number(ui, "new_id", &mut form.new_id, 1..=247);
            ui.end_row();
            ui.weak(t("address_register")).on_hover_text(t("address_register_hint"));
            number(ui, "address_register", &mut form.register, offset..=offset + 65535);
            ui.end_row();
            ui.weak(t("function"));
            choice(ui, "address_function", &mut form.function, &[(6, "6"), (16, "16")]);
            ui.end_row();
        });
        ui.checkbox(&mut form.alone, t("address_alone")).on_hover_text(t("address_alone_hint"));
        let taken = others.iter().any(|&(_, id)| id == form.new_id);
        let same = form.new_id == sensor.profile.id;
        let orange = palette(ui).orange;
        let must_be_alone = sensor.profile.address_by_broadcast() && !form.alone;
        if taken || same {
            ui.colored_label(palette(ui).red, tf!("address_taken", id = form.new_id));
        } else if must_be_alone {
            ui.colored_label(orange, t("address_broadcast_only"));
        } else if form.alone {
            ui.colored_label(orange, tf!("address_confirm_all", new = form.new_id));
        } else {
            ui.colored_label(orange, tf!("address_confirm", old = sensor.profile.id, new = form.new_id));
        }
        let mut keep = true;
        ui.horizontal_wrapped(|ui| {
            let ready = self.can_send() && !taken && !same && !must_be_alone;
            if ui.add_enabled(ready, theme::warning(ui, t("address_write"))).clicked() {
                self.sensors.start_address = Some(form.clone());
                keep = false;
                ui.ctx().request_repaint();
            }
            if ui.button(t("cancel")).clicked() {
                keep = false;
            }
        });
        if std::mem::take(&mut form.show) {
            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
        }
        keep
    }

    fn scripts_view(&mut self, ui: &mut Ui) {
        let mut percent = self.percent("scripts");
        zoom_header(ui, &mut percent, |ui| {
            ui.heading(t("scripts"));
        });
        self.set_percent("scripts", percent);
        zoomed(ui, percent, |ui| self.scripts_body(ui));
    }

    fn scripts_body(&mut self, ui: &mut Ui) {
        ui.weak(t("scripts_hint"));
        let mut scripts = std::mem::take(&mut self.settings.scripts);
        let mut remove = None;
        for (i, script) in scripts.iter_mut().enumerate() {
            ui.push_id(("script", i), |ui| {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.add(field(&mut script.name).desired_width(170.0));
                    ui.checkbox(&mut script.repeat, t("script_repeat"));
                    if ui.add_enabled(!self.sensors.busy(), Button::new(t("delete"))).clicked() {
                        remove = Some(i);
                    }
                });
                self.steps_view(ui, script);
                self.script_controls(ui, i, script);
            });
        }
        if let Some(i) = remove {
            scripts.remove(i);
            self.sensors.confirm_script = None;
        }
        ui.separator();
        if ui.button(t("script_new")).clicked() {
            let name = format!("{} {}", t("script"), scripts.len() + 1);
            scripts.push(Script { name, ..Default::default() });
        }
        self.settings.scripts = scripts;
        if !self.sensors.script_log.is_empty() {
            ui.strong(t("script_log"));
            let area = ScrollArea::vertical().id_salt("script_log").max_height(140.0).stick_to_bottom(true);
            area.auto_shrink([false, true]).show(ui, |ui| {
                for line in &self.sensors.script_log {
                    ui.label(line);
                }
            });
        }
    }

    fn steps_view(&mut self, ui: &mut Ui, script: &mut Script) {
        let sensors: Vec<(u32, String)> =
            self.settings.sensors.iter().map(|s| (s.key, s.profile.name.clone())).collect();
        let last = script.steps.len().saturating_sub(1);
        let (mut remove, mut swap) = (None, None);
        let mut after_if = false;
        for (i, step) in script.steps.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if after_if {
                        ui.add_space(24.0); // šis solis notiek tikai tad, ja nosacījums izpildās
                    }
                    ui.label(format!("{}.", i + 1));
                    self.step_view(ui, step, &sensors);
                    if ui.add_enabled(i > 0, Button::new(t("move_up"))).clicked() {
                        swap = Some((i, i - 1));
                    }
                    if ui.add_enabled(i < last, Button::new(t("move_down"))).clicked() {
                        swap = Some((i, i + 1));
                    }
                    if ui.button(t("delete")).clicked() {
                        remove = Some(i);
                    }
                });
            });
            after_if = matches!(step, Step::If { .. });
        }
        if let Some((a, b)) = swap {
            script.steps.swap(a, b);
        }
        if let Some(i) = remove {
            script.steps.remove(i);
        }
        if swap.is_some() || remove.is_some() {
            self.sensors.confirm_script = None;
        }
        ui.menu_button(t("step_add"), |ui| {
            let sensor = sensors.first().map_or(0, |s| s.0);
            if ui.button(t("step_read")).clicked() {
                script.steps.push(Step::Read { sensor });
            }
            if ui.button(t("step_if")).clicked() {
                script.steps.push(Step::If { sensor, value: 0, above: true, limit: 30.0 });
            }
            if ui.button(t("step_send")).clicked() {
                let command = self.settings.saved.first();
                let (name, frame) = command.map(|c| (c.name.clone(), c.frame.clone())).unwrap_or_default();
                script.steps.push(Step::Send { name, frame });
            }
            if ui.button(t("step_message")).clicked() {
                script.steps.push(Step::Message { text: String::new() });
            }
            if ui.button(t("step_wait")).clicked() {
                script.steps.push(Step::Wait { seconds: 5.0 });
            }
        });
    }

    fn step_view(&self, ui: &mut Ui, step: &mut Step, sensors: &[(u32, String)]) {
        match step {
            Step::Read { sensor } => {
                ui.label(t("step_read"));
                choice(ui, "sensor", sensor, sensors);
            }
            Step::If { sensor, value, above, limit } => {
                ui.label(t("step_if"));
                choice(ui, "sensor", sensor, sensors);
                let names = self.sensor(*sensor).map(|s| value_names(&s.profile)).unwrap_or_default();
                choice(ui, "value", value, &names);
                choice(ui, "above", above, &[(true, ">"), (false, "<")]);
                amount(ui, "limit", limit, -1_000_000.0..=1_000_000.0, 1.0, "");
                ui.label(t("step_then"));
            }
            Step::Send { name, frame } => {
                ui.label(t("step_send"));
                if self.settings.saved.is_empty() {
                    ui.colored_label(palette(ui).orange, t("step_no_commands"));
                }
                let shown = if name.is_empty() { modbus::hex(frame) } else { name.clone() };
                ComboBox::from_id_salt("command").width(160.0).selected_text(shown).show_ui(ui, |ui| {
                    for (i, command) in self.settings.saved.iter().enumerate() {
                        let text = if command.name.is_empty() { modbus::hex(&command.frame) } else { command.name.clone() };
                        ui.push_id(i, |ui| {
                            if ui.selectable_label(command.frame == *frame, text).clicked() {
                                (*name, *frame) = (command.name.clone(), command.frame.clone());
                            }
                        });
                    }
                });
            }
            Step::Message { text } => {
                ui.label(t("step_message"));
                ui.add(field(text).desired_width(220.0));
            }
            Step::Wait { seconds } => {
                ui.label(t("step_wait"));
                amount(ui, "seconds", seconds, 0.1..=86400.0, 1.0, " s");
            }
        }
    }

    fn script_controls(&mut self, ui: &mut Ui, i: usize, script: &Script) {
        let error = self.script_error(script);
        let writes = script.steps.iter();
        let writes = writes.filter(|s| matches!(s, Step::Send { frame, .. } if modbus::may_write(frame))).count();
        ui.horizontal_wrapped(|ui| {
            let ready = error.is_none() && self.can_send();
            if self.sensors.confirm_script == Some(i) {
                ui.colored_label(palette(ui).orange, tf!("script_confirm", count = writes));
                if ui.add_enabled(ready, theme::warning(ui, t("script_yes_start"))).clicked() {
                    self.start_script(script.clone());
                    ui.ctx().request_repaint();
                }
                if ui.button(t("cancel")).clicked() {
                    self.sensors.confirm_script = None;
                }
                return;
            }
            if ui.add_enabled(ready, theme::primary(ui, t("script_start"))).clicked() {
                if writes > 0 {
                    self.sensors.confirm_script = Some(i);
                } else {
                    self.start_script(script.clone());
                    ui.ctx().request_repaint();
                }
            }
            if let Some(error) = error {
                ui.weak(error);
            }
        });
    }

    /// Visu sensoru nolasījumi: laiks, sensors, vērtības; jaunākais augšā.
    pub fn sensor_log(&mut self, ui: &mut Ui, max_height: f32) {
        let empty = self.sensors.log.is_empty();
        let mut zoom = self.settings.zoom.history;
        zoom_header(ui, &mut zoom, |ui| {
            ui.strong(t("history"));
            if ui.add_enabled(!empty, Button::new(t("clear"))).clicked() {
                self.sensors.log.clear();
            }
            let copy = ui.add_enabled(!empty, Button::new(t("copy")));
            if copy.on_hover_text(t("history_copy_hint")).clicked() {
                let lines = self.sensor_cells(true);
                ui.ctx().copy_text(lines.iter().map(|line| line.join("\t") + "\r\n").collect());
                self.status = Ok(tf!("history_copied", count = lines.len() - 1));
            }
            if ui.add_enabled(!empty && self.dialog.is_none(), Button::new(t("save_txt"))).clicked() {
                self.pick_text_file(ui.ctx(), aligned_text(&self.sensor_cells(false)));
            }
        });
        self.settings.zoom.history = zoom;
        zoomed(ui, zoom, |ui| self.sensor_log_rows(ui, max_height));
    }

    fn sensor_log_rows(&self, ui: &mut Ui, max_height: f32) {
        if self.sensors.log.is_empty() {
            ui.weak(t("no_results"));
            return;
        }
        let zoom = zoom_of(ui);
        let (height, count) = (20.0 * zoom, self.sensors.log.len());
        let area = ScrollArea::vertical().id_salt("sensor_log").max_height(max_height);
        area.auto_shrink([false, true]).show_rows(ui, height, count, |ui, range| {
            for n in range {
                let row = &self.sensors.log[count - 1 - n];
                ui.horizontal(|ui| {
                    history_cell(ui, 62.0, RichText::new(row.time.get(11..).unwrap_or_default()).weak());
                    history_cell(ui, 110.0, RichText::new(&row.sensor));
                    let values = row.values.iter().map(|(_, text, unit)| with_unit(text, unit));
                    let text = RichText::new(values.collect::<Vec<_>>().join("    ")).size(15.0 * zoom);
                    ui.add(Label::new(text).truncate());
                });
            }
        });
    }

    /// Viens nolasījums vienā rindā. Kolonnas ir visu sensoru vērtības kopā; ko sensors nemēra,
    /// paliek tukšs. Vienādas vērtības (piemēram, divu sensoru temperatūra) ir vienā kolonnā.
    fn sensor_cells(&self, excel: bool) -> Vec<Vec<String>> {
        let mut columns: Vec<(String, usize)> = Vec::new();
        let mut rows = Vec::new();
        for row in self.sensors.log.iter().rev() {
            let mut used: Vec<usize> = Vec::new();
            let mut line = vec![row.time.clone(), row.sensor.clone(), row.id.to_string()];
            line.resize(3 + columns.len(), String::new());
            for (name, text, unit) in &row.values {
                let title = if unit.is_empty() { name.clone() } else { format!("{name} ({unit})") };
                // Ja vienam sensoram divas vērtības sauc vienādi, otrai ir sava kolonna.
                let nth = used.iter().filter(|&&c| columns[c].0 == title).count();
                let key = (title, nth);
                let column = columns.iter().position(|c| *c == key).unwrap_or_else(|| {
                    columns.push(key);
                    line.push(String::new());
                    columns.len() - 1
                });
                used.push(column);
                line[3 + column] = if excel { text.replace('.', ",") } else { text.clone() };
            }
            rows.push(line);
        }
        let mut lines = vec![vec![t("time"), t("sensor"), "ID".into()]];
        lines[0].extend(columns.into_iter().map(|(title, _)| title));
        let width = lines[0].len();
        for mut line in rows {
            line.resize(width, String::new());
            lines.push(line);
        }
        lines
    }
}

/// Vērtība vienā rindā; klikšķis uz tās atver vai aizver grafiku zem tās.
fn value_row(ui: &mut Ui, i: usize, value: &Value, track: &Track, old: bool, open: bool) -> bool {
    let text = RichText::new(with_unit(&value.text, &value.unit));
    let text = if old { text.weak() } else { text.strong() };
    let accent = palette(ui).accent;
    let row = ui.horizontal_wrapped(|ui| {
        let name = RichText::new(&value.name);
        ui.add(Label::new(if open { name.color(accent) } else { name.weak() }).selectable(false));
        ui.add(Label::new(text).selectable(false));
    });
    // Teksta, piemēram, kļūdu bitu, grafika nav. Ja sensors tikko atvienots, iepriekšējais paliek.
    if value.number.is_none() && track.points.is_empty() {
        return false;
    }
    let row = ui.interact(row.response.rect, ui.scope_id().with(("value", i)), Sense::click());
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &value.name));
    let row = row.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t("chart_click"));
    if open {
        if track.points.len() > 1 {
            chart(ui, track);
            ui.weak(tf!("sensor_min_max", min = track.min, max = track.max));
        } else {
            ui.weak(t("chart_wait"));
        }
    }
    row.clicked()
}

/// `open`: vai šīs vērtības grafiks ir atvērts. Atgriež vērtību, uz kuras uzspieda.
fn live_view(ui: &mut Ui, live: &Live, open: impl Fn(usize) -> bool) -> Option<usize> {
    let mut clicked = None;
    if let Some(error) = &live.error {
        ui.colored_label(palette(ui).red, format!("{}  {error}", live.time));
    }
    let many = live.values.len() > 4;
    for (i, (value, track)) in live.values.iter().zip(&live.tracks).enumerate() {
        if many {
            if value_row(ui, i, value, track, live.error.is_some(), open(i)) {
                clicked = Some(i);
            }
            continue;
        }
        let text = RichText::new(with_unit(&value.text, &value.unit));
        ui.horizontal_wrapped(|ui| {
            ui.weak(&value.name);
            if !track.points.is_empty() {
                let (min, max) = (track.min, track.max);
                ui.weak(tf!("sensor_min_max", min = min, max = max));
            }
        });
        // Vecu vērtību pēc kļūdas rāda pelēku, lai to nenotur par pašreizējo.
        let text = text.size(zoom_of(ui) * if value.text.chars().count() > 10 { 17.0 } else { 26.0 });
        let text = if live.error.is_some() { text.weak() } else { text.strong() };
        ui.add(Label::new(text));
        if track.points.len() > 1 {
            chart(ui, track);
        }
    }
    if live.error.is_none() {
        ui.weak(tf!("sensor_time", time = live.time));
    }
    if many {
        ui.weak(t("chart_click"));
    }
    clicked
}

/// Vienkārša līnija ar pēdējām vērtībām, vecākā pa kreisi.
fn chart(ui: &mut Ui, track: &Track) {
    let size = egui::vec2(ui.available_width(), 36.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let rect = rect.shrink(3.0);
    let low = track.points.iter().copied().fold(f64::INFINITY, f64::min);
    let high = track.points.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let step = rect.width() / (track.points.len() - 1) as f32;
    let points = track.points.iter().enumerate().map(|(i, value)| {
        let part = if high > low { (value - low) / (high - low) } else { 0.5 };
        egui::pos2(rect.left() + step * i as f32, rect.bottom() - rect.height() * part as f32)
    });
    let stroke = Stroke::new(2.0, palette(ui).accent);
    ui.painter().add(egui::Shape::line(points.collect(), stroke));
    response.on_hover_text(tf!("sensor_chart_hint", count = track.points.len(), low = low, high = high));
}

#[cfg(test)]
impl State {
    pub fn log_len(&self) -> usize {
        self.log.len()
    }
    pub fn script_text(&self) -> String {
        self.script_log.iter().cloned().collect::<Vec<_>>().join("\n")
    }
    pub fn changing(&self) -> bool {
        self.change.is_some()
    }
    pub fn others_to_check(&self) -> Option<usize> {
        self.change.as_ref().map(|c| c.others.len())
    }
    pub fn scripting(&self) -> bool {
        self.run.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    #[test]
    fn m701_profile_reads_the_datasheet_example() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let before = app.settings.profiles.len();
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/M701.json").into()]);
        assert_eq!(app.settings.profiles.len(), before + 1, "{:?}", app.status);
        let profile = &app.settings.profiles[before];
        assert_eq!(modbus::hex(&profile.frame().unwrap()[..6]), "01 03 00 02 00 07");
        // Dati no ražotāja apraksta 1. piemēra.
        let data = [1, 0xE2, 0, 5, 0, 0x24, 0, 0x2D, 0, 0, 0, 0xFF, 3, 0x11];
        let values: Vec<String> =
            decode(profile, &data).iter().map(|v| format!("{} {} {}", v.name, v.text, v.unit)).collect();
        assert_eq!(
            values,
            ["CO2 482 ppm", "CH2O 5 µg/m³", "TVOC 36 µg/m³", "PM2.5 45 µg/m³", "PM10 0 µg/m³", "Temperature 25.5 °C", "Humidity 78.5 %"]
        );
    }

    /// Reģistri no CHINT rokasgrāmatas ZTW0.464.0104, 11. tabula.
    #[test]
    fn dtsu666_profile_follows_the_manual() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let before = app.settings.profiles.len();
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/DTSU666.json").into()]);
        assert_eq!(app.settings.profiles.len(), before + 1, "{:?}", app.status);
        let meter = &app.settings.profiles[before];
        assert_eq!((meter.address_register, meter.address_by_broadcast()), (Some(0x2E), false));
        let parts = meter.expand();
        let asked: Vec<String> = parts.iter().map(|p| modbus::hex(&p.frame().unwrap()[..6])).collect();
        assert_eq!(
            asked,
            [
                "01 03 20 00 00 0C", "01 03 20 0C 00 06", "01 03 20 12 00 08", "01 03 20 1A 00 08",
                "01 03 20 2A 00 08", "01 03 20 44 00 02", "01 03 10 1E 00 08", "01 03 10 28 00 08",
            ]
        );
        let show = |part: usize, raw: &[f32]| -> Vec<String> {
            let data: Vec<u8> = raw.iter().flat_map(|v| v.to_be_bytes()).collect();
            decode(&parts[part], &data).iter().map(|v| format!("{} {} {}", v.name, v.text, v.unit).trim().to_string()).collect()
        };
        let volts = show(0, &[4001.0, 4002.0, 4003.0, 2301.0, 2302.0, 2303.0]);
        assert_eq!((volts.len(), volts[0].as_str(), volts[5].as_str()), (6, "Voltage L1-L2 400.1 V", "Voltage L3 230.3 V"));
        assert_eq!(show(1, &[5001.0, 0.0, 250.0]), ["Current L1 5.001 A", "Current L2 0 A", "Current L3 0.25 A"]);
        assert_eq!(show(2, &[-15000.0, 1.0, 2.0, 3.0])[..2], ["Active power -1500 W", "Active power L1 0.1 W"]);
        assert_eq!(show(4, &[985.0, 1000.0, -500.0, 0.0])[..3], ["Power factor 0.985", "Power factor L1 1", "Power factor L2 -0.5"]);
        assert_eq!(show(5, &[5001.0]), ["Frequency 50.01 Hz"]);
        assert_eq!(show(6, &[123.5, 100.0, 20.0, 3.5])[0], "Imported energy 123.5 kWh");
    }

    /// Piemēri no ražotāja apraksta "R4DCB08 modbus rtu protocol".
    #[test]
    fn r4dcb08_profile_follows_the_manual() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let before = app.settings.profiles.len();
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/R4DCB08.json").into()]);
        assert_eq!(app.settings.profiles.len(), before + 1, "{:?}", app.status);
        let module = &app.settings.profiles[before];
        assert_eq!(modbus::hex(&module.frame().unwrap()[..6]), "01 03 00 00 00 08");
        let data = [0, 0xDB, 0xFF, 0x90, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0xE2];
        let values: Vec<String> = decode(module, &data).iter().map(|v| format!("{} {} {}", v.name, v.text, v.unit)).collect();
        assert_eq!(values[..3], ["Temperature 1 21.9 °C", "Temperature 2 -11.2 °C", "Temperature 3 nav sensora °C"]);
        assert_eq!((values.len(), values[7].as_str()), (8, "Temperature 8 125 °C"));
        let find = modbus::raw_request(&module.commands[2].hex).unwrap();
        assert_eq!(modbus::hex(&find), "FF 03 00 FE 00 01 F0 24");
        let change = modbus::write_register(1, module.address_register.unwrap() as u16, 3);
        assert_eq!((module.address_function, modbus::hex(&change).as_str()), (6, "01 06 00 FE 00 03 A8 3B"));
    }

    /// ID maina tikai ar slēdžiem uz plates, tāpēc adreses reģistra profilā nedrīkst būt.
    #[test]
    fn pta8e16_profile_follows_the_manual() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/PTA8E16.json").into()]);
        let module = app.settings.profiles.last().unwrap();
        assert_eq!((module.name.as_str(), module.address_register), ("PTA8E16", None), "{:?}", app.status);
        assert_eq!(modbus::hex(&module.frame().unwrap()), "01 03 00 00 00 10 44 06");
        // 3266 ir kanāls bez sensora, -474 ir īsslēgts.
        let data = [vec![0, 0xDB, 0xFF, 0x90, 0x0C, 0xC2, 0xFE, 0x26], vec![0; 22], vec![8, 0x98]].concat();
        let values: Vec<String> = decode(module, &data).iter().map(|v| format!("{} {} {}", v.name, v.text, v.unit)).collect();
        assert_eq!(values[..2], ["Temperature 1 21.9 °C", "Temperature 2 -11.2 °C"]);
        assert_eq!(values[2..4], ["Temperature 3 nav sensora °C", "Temperature 4 nav sensora °C"]);
        assert_eq!((values.len(), values[15].as_str()), (16, "Temperature 16 220 °C"));
        let find = modbus::raw_request(&module.commands[2].hex).unwrap();
        assert_eq!(modbus::hex(&find), "FF 03 00 FD 00 01 00 24");
        // Robežas saglabājas, un min un max tukšos kanālus neņem vērā.
        let module = module.clone();
        let saved: Profile = serde_json::from_str(&serde_json::to_string(&module).unwrap()).unwrap();
        assert_eq!(saved, module);
        let key = app.add_sensor(&module);
        for first in [3328u16, 0xFF9D, 0xFE26, 0xFFCB] {
            let mut data = vec![0x0C, 0xC2].repeat(16);
            data[..2].copy_from_slice(&first.to_be_bytes());
            app.store(key, Ok(data), false);
        }
        let live = &app.sensors.live[&key];
        assert_eq!((live.tracks[0].min, live.tracks[0].max, live.tracks[0].points.len()), (-9.9, -5.3, 2));
        assert!(live.tracks[1].points.is_empty());
        // B variants mēra līdz 500 °C, tāpēc 326.6 °C tur ir īsta temperatūra.
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/PTA8E16-B.json").into()]);
        let b = app.settings.profiles.last().unwrap();
        assert_eq!((b.name.as_str(), decode(b, &data)[2].text.as_str()), ("PTA8E16-B", "326.6"), "{:?}", app.status);
        let same = |p: &Profile| (p.frame(), p.commands.iter().map(|c| c.hex.clone()).collect::<Vec<_>>());
        assert_eq!(same(b), same(&module));
    }

    /// Izejas moduļi: nolasa to, kas iestatīts, un iestata ar komandām.
    #[test]
    fn output_module_profiles_follow_the_manual() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/");
        app.import_profiles(&[format!("{folder}N4DAC02.json").into(), format!("{folder}N4IOA01.json").into()]);
        let all = &app.settings.profiles;
        let (volts, current) = (&all[all.len() - 2], &all[all.len() - 1]);
        assert_eq!((volts.name.as_str(), current.name.as_str()), ("N4DAC02", "N4IOA01"), "{:?}", app.status);
        let shown = |p: &Profile, data: &[u8]| decode(p, data).iter().map(|v| format!("{} {}", v.text, v.unit)).collect::<Vec<_>>();
        assert_eq!(shown(volts, &[0, 0xC8, 1, 0xF4]), ["2 V", "5 V"]);
        assert_eq!(shown(current, &[3, 0x20]), ["8 mA"]);
        let code = |p: &Profile, i: usize| modbus::hex(&modbus::raw_request(&p.commands[i].hex).unwrap());
        assert_eq!(code(volts, 2), "01 06 00 00 01 4A 09 AD"); // piemēri no ražotāja aprakstiem
        assert_eq!(code(current, 2), "01 06 00 00 04 B0 8A BE");
        assert_eq!((code(volts, 5), code(current, 4)), ("FF 03 00 0E 00 01 F0 17".into(), "FF 03 00 0E 00 01 F0 17".into()));
        assert_eq!(modbus::hex(&modbus::write_register(1, 14, 3)), "01 06 00 0E 00 03 A8 08");
        // Kartītē var ierakstīt tikai robežās, un saglabājot robežas nepazūd.
        assert_eq!(modbus::hex(&current.write_frame(0, 12.0).unwrap()), "01 06 00 00 04 B0 8A BE");
        assert_eq!(modbus::hex(&volts.write_frame(1, 4.0).unwrap())[..17], *"01 06 00 01 01 90");
        assert!(current.write_frame(0, 21.01).is_err() && current.write_frame(0, 0.0).is_err());
        assert!(volts.write_frame(0, 5.01).is_err() && volts.write_frame(1, 10.0).is_ok());
        assert!(Profile::thm_v6().outputs().is_empty() && Profile::thm_v6().write_frame(0, 1.0).is_err());
        let mut mixed = volts.clone();
        mixed.rows = vec![Row { format: modbus::Format::F32, ..Row::default() }, Row::default(), Row { write: Some((-5.0, 5.0)), ..Row::default() }];
        mixed.count = 3;
        let found: Vec<_> = mixed.outputs().iter().map(|o| (o.0, o.1)).collect();
        assert_eq!(found, [(2, 1)]); // pēc 32 bitu vērtības kārtas numurs atšķiras no reģistra
        assert_eq!(modbus::hex(&mixed.write_frame(2, -5.0).unwrap())[..17], *"01 06 00 02 FF FB");
        mixed.address_function = 16;
        assert_eq!(modbus::hex(&mixed.write_frame(2, -5.0).unwrap())[..26], *"01 10 00 02 00 01 02 FF FB");
        mixed.function = 4;
        assert!(mixed.outputs().is_empty() && mixed.write_frame(2, 1.0).is_err());
        // Katra iestatīšanas komanda raksta to, ko sola nosaukums, un nepārsniedz izejas robežu.
        for (p, limits) in [(volts, [5.0, 10.0]), (current, [21.0, 21.0])] {
            assert_eq!((p.address_register, p.address_function), (Some(14), 6));
            let sets = p.commands.iter().filter(|c| c.name.contains(" set "));
            assert!(sets.clone().count() >= 3);
            for c in sets {
                let f = modbus::raw_request(&c.hex).unwrap();
                let value = u16::from_be_bytes([f[4], f[5]]) as f64 / 100.0;
                assert!(f[1] == 6 && value <= limits[f[3] as usize], "{}", c.name);
                assert!(c.name.contains(&format!(" {value:.2} {}", p.rows[f[3] as usize].unit)), "{}", c.name);
                assert!(p.rows.len() == 1 || c.name.contains(["O1", "O2"][f[3] as usize]), "{}", c.name);
            }
        }
    }

    /// Atvienots sensors nedrīkst sabojāt min un grafiku, arī ja profils saglabāts ar vecāku programmu.
    #[test]
    fn missing_sensor_is_text_and_not_a_number() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/R4DCB08.json").into()]);
        let mut module = app.settings.profiles.last().unwrap().clone();
        let new = module.clone();
        module.rows.iter_mut().for_each(|r| r.no_sensor = None);
        module.update_old();
        assert_eq!(module, new);
        let mut thm = Profile::thm_v6();
        thm.update_old();
        assert!(thm.rows.iter().all(|r| r.no_sensor.is_none()));
        let key = app.add_sensor(&module);
        for first in [265u16, 0x8000, 271, 0x8000] {
            let mut data = vec![0x80, 0].repeat(8);
            data[..2].copy_from_slice(&first.to_be_bytes());
            app.store(key, Ok(data), false);
        }
        let live = &app.sensors.live[&key];
        let track = &live.tracks[0];
        assert_eq!((track.min, track.max, track.points.len()), (26.5, 27.1, 2));
        assert!(live.tracks[1].points.is_empty());
        assert!(app.live_line(key).contains(": nav sensora   nav sensora"));
        let cells = app.sensor_cells(false);
        assert_eq!((cells[0].len(), cells[0][3].as_str()), (11, "Temperature 1 (°C)"));
        assert_eq!((cells[1][3].as_str(), cells[2][3].as_str()), ("nav sensora", "27.1"));
        // Tas pats cilnē "Lasīt / rakstīt"; HEX rāda, kas tiešām nolasīts.
        let row = &module.rows[0];
        assert_eq!(row.text(&[0x80, 0], true, true).unwrap(), "nav sensora");
        assert_eq!(Row { format: modbus::Format::Hex, ..row.clone() }.text(&[0x80, 0], true, true).unwrap(), "0x8000");
        assert_eq!((crate::with_unit("27.1", "°C"), crate::with_unit("nav sensora", "°C")), ("27.1 °C".into(), "nav sensora".into()));
    }

    #[test]
    fn flm_profiles_share_one_id() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let before = app.settings.profiles.len();
        app.import_profiles(&[concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/FLM.json").into()]);
        let flm = app.settings.profiles.split_off(before);
        assert_eq!(flm.len(), 1, "{:?}", app.status);
        // Vecie saraksti un faili, kur katra grupa bija savs profils, kļūst par to pašu.
        let merged = crate::profiles::merge(flm[0].expand());
        assert_eq!(merged, flm);
        let flm = flm[0].expand();
        assert_eq!((flm.len(), flm.iter().map(|p| p.count).sum::<u16>()), (11, 82));
        app.add_sensor(&Profile { id: 1, ..Profile::thm_v6() });
        for profile in &flm {
            assert!(profile.count <= 8, "{}", profile.name); // vairāk ierīce vienā reizē nedod
            app.add_sensor(profile);
        }
        // ID 1 jau aizņem cits sensors, tāpēc visa ierīce kopā dabū nākamo.
        assert!(app.settings.sensors[1..].iter().all(|s| s.profile.id == 2));
        assert_eq!(modbus::hex(&flm[0].frame().unwrap()[..6]), "01 03 00 C8 00 08");
        let show = |p: &Profile, code: &str| -> Vec<String> {
            let data: Vec<u8> = code.split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
            decode(p, &data).iter().map(|v| format!("{} {} {}", v.name, v.text, v.unit).trim().to_string()).collect()
        };
        let values = show(&flm[0], "00 2D FF F7 00 0A 00 00 00 00 00 00 00 00 00 5B");
        assert_eq!(values[..3], ["External coil 22.5 °C", "Exhaust gas -4.5 °C", "Ambient 5 °C"]);
        assert_eq!(values[7], "Water inlet 45.5 °C");
        let errors = show(&flm[9], "80 01 00 00 00 00 00 00 00 00 00 00");
        assert_eq!(errors[0], "E1-E16 10000000 00000001");
    }

    #[test]
    fn one_reading_is_one_line() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let value = |name: &str, text: &str, unit: &str| (name.to_string(), text.to_string(), unit.to_string());
        let all = [
            ("A", 1, vec![value("CO2", "482", "ppm"), value("Temp", "25.5", "°C")]),
            ("B", 2, vec![value("Temp", "-3.5", "°C"), value("X", "1", ""), value("X", "2", "")]),
        ];
        for (sensor, id, values) in all {
            app.sensors.log.push_back(LogRow { time: "12:00".into(), sensor: sensor.into(), id, values, parts: vec![], started: Instant::now() });
        }
        let lines = app.sensor_cells(true);
        assert_eq!(lines[0][2..], ["ID", "Temp (°C)", "X", "X", "CO2 (ppm)"]);
        assert_eq!(lines[1], ["12:00", "B", "2", "-3,5", "1", "2", ""]);
        assert_eq!(lines[2], ["12:00", "A", "1", "25,5", "", "", "482"]);
        assert_eq!(app.sensor_cells(false)[2][3], "25.5");
        assert_eq!(crate::aligned_text(&lines).lines().count(), 3);
    }
}
