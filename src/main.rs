#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod builder;
mod controls;
mod lang;
mod layout;
mod link;
mod look;
mod modbus;
mod profiles;
mod scan;
mod sensors;
mod theme;
mod window;

use builder::{BlockEdit, CommandEdit, Draft, Exchange, SavedCommand, Sequence};
use eframe::egui::{self, ComboBox};
use lang::{Language, t};
use link::{Command, Event, PortConfig, PortError, SIMULATOR};
use modbus::Format;
use profiles::{Dialog, Editing, Profile};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const MAX_TRAFFIC_LINES: usize = 500;
/// Vairāk nekā pusstunda, ja lasa reizi sekundē.
const MAX_HISTORY: usize = 2000;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1040.0, 720.0])
            .with_min_inner_size([360.0, 480.0])
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native("CUK-CUK MODBUS", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Loga ikona; faila ikonu pieliek `build.rs`.
fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo/icon-256.png")).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Tab {
    ReadWrite,
    Builder,
    Profiles,
    Sensors,
    About,
}

/// Tabulas rindas iestatījumi. Tie pieder rindai un saglabājas starp nolasījumiem.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Row {
    format: Format,
    scale: f64,
    note: String,
    /// Mērvienība, piemēram, °C.
    unit: String,
    /// Nolasītais skaitlis (pirms reizināšanas), ar ko ierīce pasaka, ka sensora nav.
    #[serde(skip_serializing_if = "Option::is_none")]
    no_sensor: Option<u16>,
    /// Ierīces mērījumu robežas mērvienībās; ārpus tām sensora nav vai tas ir bojāts.
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
    /// Izeja: mazākā un lielākā vērtība, ko drīkst ierakstīt no sensora kartītes. `None`: tikai lasa.
    #[serde(skip_serializing_if = "Option::is_none")]
    write: Option<(f64, f64)>,
}

impl Row {
    /// Vērtība kā teksts; `None`, ja 32 bitu skaitlim nepietiek reģistru.
    fn text(&self, bytes: &[u8], high_byte_first: bool, high_word_first: bool) -> Option<String> {
        if self.no_sensor.is_some()
            && matches!(self.format, Format::I16 | Format::U16)
            && let Some(&[a, b]) = bytes.get(..2)
            && self.no_sensor == Some(if high_byte_first { u16::from_be_bytes([a, b]) } else { u16::from_le_bytes([a, b]) })
        {
            return Some(t("no_sensor"));
        }
        let text = modbus::decode(bytes, self.format, self.scale, high_byte_first, high_word_first)?;
        let outside = |n: f64| self.min.is_some_and(|min| n < min) || self.max.is_some_and(|max| n > max);
        Some(if text.parse().is_ok_and(outside) { t("no_sensor") } else { text })
    }
}

/// Mērvienību pieliek tikai skaitlim, nevis tekstam, piemēram, "nav sensora".
fn with_unit(text: &str, unit: &str) -> String {
    if unit.is_empty() || text.parse::<f64>().is_err() { text.to_string() } else { format!("{text} {unit}") }
}

impl Default for Row {
    fn default() -> Self {
        Self { format: Format::I16, scale: 1.0, note: String::new(), unit: String::new(), no_sensor: None, min: None, max: None, write: None }
    }
}

/// Viss, ko programma atceras līdz nākamajai palaišanai.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    language: String,
    dark: bool,
    /// Lieto paša lietotāja krāsas `colors`, nevis tumšo vai gaišo izskatu.
    custom: bool,
    colors: Option<look::Colors>,
    port: PortConfig,
    /// Modbus ASCII režīms; citādi RTU.
    ascii: bool,
    id: u8,
    function: u8,
    first_register: u32,
    offset: u32,
    count: u16,
    timeout: f64,
    interval: f64,
    remove_echo: bool,
    high_byte_first: bool,
    high_word_first: bool,
    rows: Vec<Row>,
    /// Konstruktorā lasītiem reģistriem, kas nav tie paši, ko lasa pirmajā cilnē.
    other_rows: Vec<Row>,
    /// (funkcija, pirmais reģistrs), kam pieder `other_rows`.
    other_rows_for: (u8, u32),
    log_path: String,
    write_function: u8,
    /// Vai funkcija 16 raksta 32 bitu vērtības (pa diviem reģistriem).
    write_32: bool,
    write_register: u32,
    write_values: String,
    tab: Tab,
    draft: Draft,
    saved: Vec<SavedCommand>,
    pause_ms: u64,
    profiles: Vec<Profile>,
    /// Vai sākuma profils jau ir pielikts.
    profiles_ready: bool,
    sensors: Vec<sensors::Sensor>,
    /// Cik bieži nolasa visus sensorus (sekundes).
    sensor_interval: f64,
    /// Cilnes "Sensori" logu vietas; tukšs, kamēr lietotājs neko nav pārbīdījis.
    layout: Vec<layout::Place>,
    /// Sensoru kartīšu un skriptu loga burtu izmērs procentos; ja nav, 100.
    tile_zoom: std::collections::BTreeMap<String, u16>,
    scripts: Vec<sensors::Script>,
    zoom: Zoom,
}

/// Apakšējo logu un cilnes "Sensori" augšējo daļu satura izmērs procentos.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Zoom {
    traffic: u16,
    results: u16,
    /// Vēsturei un sensoru vēsturei, jo tās ir vienā vietā.
    history: u16,
    sensors: u16,
    scan: u16,
    found: u16,
    /// Kopējais izmērs, ko maina visiem logiem reizē.
    all: u16,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { traffic: 100, results: 100, history: 100, sensors: 100, scan: 100, found: 100, all: 100 }
    }
}

impl Settings {
    /// Ar ko sāk jauns lietotājs, kuram saglabātu iestatījumu vēl nav.
    fn first_run() -> Self {
        Self { language: "en".into(), dark: true, ..Self::default() }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: lang::DEFAULT.into(),
            dark: false,
            custom: false,
            colors: None,
            port: PortConfig {
                name: "COM6".into(),
                baud: 9600,
                data_bits: 8,
                stop_bits: 1,
                parity: 'N',
            },
            ascii: false,
            id: 2,
            function: 3,
            first_register: 40002,
            offset: 40000,
            count: 2,
            timeout: 2.0,
            interval: 1.0,
            remove_echo: false,
            high_byte_first: true,
            high_word_first: true,
            rows: Vec::new(),
            other_rows: Vec::new(),
            other_rows_for: (0, 0),
            log_path: "modbus_log.csv".into(),
            write_function: 6,
            write_32: false,
            write_register: 40002,
            write_values: "0".into(),
            tab: Tab::ReadWrite,
            draft: Draft::default(),
            saved: Vec::new(),
            pause_ms: 200,
            profiles: Vec::new(),
            profiles_ready: false,
            sensors: Vec::new(),
            sensor_interval: 2.0,
            layout: Vec::new(),
            tile_zoom: Default::default(),
            scripts: Vec::new(),
            zoom: Zoom::default(),
        }
    }
}

impl Reading {
    /// Vai abi ir vienas ierīces vienu un to pašu reģistru nolasījumi.
    fn same_source(&self, other: &Reading) -> bool {
        let key = |r: &Reading| (r.id, r.function, r.first_register, r.count, r.from_panel);
        key(self) == key(other)
    }
}

impl Settings {
    /// Nosaukumi, tipi un reizinātāji, kas pieder tieši šiem reģistriem. Citādi, piemēram,
    /// nolasītu ierīces adresi rādītu kā temperatūru.
    fn rows(&self, reading: &Reading) -> &Vec<Row> {
        if reading.from_panel { &self.rows } else { &self.other_rows }
    }

    fn rows_mut(&mut self, reading: &Reading) -> &mut Vec<Row> {
        if reading.from_panel { &mut self.rows } else { &mut self.other_rows }
    }

    fn address(&self, register: u32) -> Result<u16, String> {
        register
            .checked_sub(self.offset)
            .and_then(|a| u16::try_from(a).ok())
            .ok_or_else(|| tf!("error_register", register = register, offset = self.offset))
    }

    fn read_frame(&self) -> Result<Vec<u8>, String> {
        let address = self.address(self.first_register)?;
        let max = modbus::max_count(self.function);
        if self.count == 0 || self.count > max {
            return Err(tf!("error_count", max = max));
        }
        if address as u32 + self.count as u32 > 65536 {
            return Err(t("error_last_address"));
        }
        Ok(modbus::read_request(self.id, self.function, address, self.count))
    }

    fn write_frame(&self) -> Result<Vec<u8>, String> {
        let address = self.address(self.write_register)?;
        let order = (self.high_byte_first, self.high_word_first);
        let (function, format) = (self.write_function, self.write_format());
        write_request(self.id, function, address, format, &self.write_values, order)
    }
}

/// Ko raksta: viens bits, 16 vai 32 bitu reģistri.
#[derive(Clone, Copy, PartialEq, Debug)]
enum WriteSize {
    Coil,
    Bits16,
    Bits32,
}

impl Settings {
    fn write_size(&self) -> WriteSize {
        match self.write_function {
            5 | 15 => WriteSize::Coil,
            16 if self.write_32 => WriteSize::Bits32,
            _ => WriteSize::Bits16,
        }
    }

    /// Līdz ar izmēru nomaina funkciju, ja līdzšinējā tādu izmēru rakstīt nevar.
    fn set_write_size(&mut self, size: WriteSize) {
        self.write_32 = size == WriteSize::Bits32;
        match size {
            WriteSize::Coil => {
                if coil_values(&self.write_values).is_err() {
                    self.write_values = "0".into();
                }
                self.write_function = 5;
                self.fit_coil_function();
            }
            WriteSize::Bits16 if matches!(self.write_function, 5 | 15) => {
                let many = self.write_values.split_whitespace().count() > 1;
                self.write_function = if many { 16 } else { 6 };
            }
            WriteSize::Bits16 => {}
            WriteSize::Bits32 => self.write_function = 16,
        }
    }

    /// Vairākām izejām der tikai funkcija 15. Atpakaļ uz 5 nepārslēdz: dažas ierīces pieņem
    /// tikai 15 arī vienai izejai, un lietotājs to varēja izvēlēties pats.
    fn fit_coil_function(&mut self) {
        if coil_values(&self.write_values).is_ok_and(|coils| coils.len() > 1) {
            self.write_function = 15;
        }
    }

    /// Datu tips pēc ierakstītā: skaitlis ar punktu 32 bitos ir FLOAT32, ar mīnusu tas ir INT.
    fn write_format(&self) -> Format {
        let text = &self.write_values;
        match (self.write_size(), text.contains('-')) {
            (WriteSize::Bits32, _) if text.contains(['.', ',']) => Format::F32,
            (WriteSize::Bits32, true) => Format::I32,
            (WriteSize::Bits32, false) => Format::U32,
            (_, true) => Format::I16,
            (_, false) => Format::U16,
        }
    }
}

/// Izeju stāvokļi no teksta: `1 0 1 1` vai `1011`.
fn coil_values(text: &str) -> Result<Vec<bool>, String> {
    let digits = text.chars().filter(|c| !c.is_whitespace());
    let coils: Option<Vec<bool>> = digits.map(|c| matches!(c, '0' | '1').then_some(c == '1')).collect();
    match coils {
        Some(coils) if coils.is_empty() => Err(t("error_no_value")),
        Some(coils) => Ok(coils),
        None => Err(t("error_coil_value")),
    }
}

/// Izveido rakstīšanas kadru no ievadīta teksta. `order` ir (augstākais baits, vārds pirmais).
fn write_request(
    id: u8,
    function: u8,
    address: u16,
    format: Format,
    text: &str,
    order: (bool, bool),
) -> Result<Vec<u8>, String> {
    if function == 5 {
        return match text.trim() {
            "1" => Ok(modbus::write_coil(id, address, true)),
            "0" => Ok(modbus::write_coil(id, address, false)),
            _ => Err(t("error_coil_value")),
        };
    }
    if function == 15 {
        let coils = coil_values(text)?;
        if coils.len() > modbus::MAX_WRITE_COILS as usize {
            return Err(tf!("error_count", max = modbus::MAX_WRITE_COILS));
        }
        if address as usize + coils.len() > 65536 {
            return Err(t("error_last_address"));
        }
        return Ok(modbus::write_coils(id, address, &coils));
    }
    let mut words = Vec::new();
    for value in text.split_whitespace() {
        words.extend(modbus::encode(value, format, order.0, order.1)?);
    }
    if words.is_empty() {
        return Err(t("error_no_value"));
    }
    if function == 6 {
        return match words[..] {
            [word] => Ok(modbus::write_register(id, address, word)),
            _ => Err(t("error_one_register")),
        };
    }
    if words.len() > 123 {
        return Err(t("error_too_many"));
    }
    if address as usize + words.len() > 65536 {
        return Err(t("error_last_address"));
    }
    Ok(modbus::write_registers(id, address, &words))
}

/// Pēdējais veiksmīgais nolasījums kopā ar to, kas tieši tika prasīts.
#[derive(Clone)]
struct Reading {
    time: String,
    id: u8,
    function: u8,
    first_register: u32,
    count: u16,
    data: Vec<u8>,
    /// Vai šie ir reģistri no lasīšanas cilnes (arī tad, ja tos nolasīja konstruktors).
    from_panel: bool,
}

/// No kurienes komanda nosūtīta; no tā atkarīgs, kur parādīt atbildi.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Panel,
    Builder,
    Sequence,
    /// Sensora nolasīšana cilnē "Sensori"; skaitlis ir sensora atslēga.
    Monitor(u32),
    Address,
    /// Kartītē iestatītā izejas vērtība; skaitlis ir sensora atslēga.
    Output(u32),
    Script,
    /// ID meklēšana; līnijas datos rāda tikai tos, kas atbild.
    Scan,
}

struct Pending {
    frame: Vec<u8>,
    ascii: bool,
    source: Source,
    first_register: u32,
    count: u16,
}

#[derive(Default)]
struct Stats {
    ok: u32,
    failed: u32,
    last: f64,
    min: f64,
    max: f64,
    sum: f64,
}

impl Stats {
    fn add(&mut self, ms: f64) {
        self.min = if self.ok == 0 { ms } else { self.min.min(ms) };
        self.max = self.max.max(ms);
        self.last = ms;
        self.sum += ms;
        self.ok += 1;
    }
}

#[derive(PartialEq)]
enum Connection {
    Closed,
    Opening,
    Open,
}

struct App {
    settings: Settings,
    languages: Vec<Language>,
    /// Vai krāsas jau ir ieliktas programmas stilā.
    /// Vai ir atvērts krāsu logs.
    colors_open: bool,
    /// Attēls cilnei "Par programmu"; ielādē, kad to pirmoreiz atver.
    logo: Option<egui::TextureHandle>,
    /// Vai logs ir telefona platumā; nosaka katrā kadrā.
    narrow: bool,
    commands: Sender<Command>,
    events: Receiver<Event>,
    ports: Vec<(String, String)>,
    connection: Connection,
    pending: Option<Pending>,
    /// Nospiestās pogas komanda, kas gaida, līdz atbrīvosies ports.
    queued: Option<(Vec<u8>, Source)>,
    sequence: Option<Sequence>,
    confirm_sequence: bool,
    exchange: Option<Exchange>,
    reading: Option<Reading>,
    /// Nolasījumi pēc kārtas, jaunākais beigās. Vērtības aprēķina tikai rādot, tāpēc
    /// datu tipa vai reizinātāja maiņa attiecas arī uz vecajiem.
    history: VecDeque<Reading>,
    polling: bool,
    last_send: Option<Instant>,
    logging: bool,
    stats: Stats,
    traffic: VecDeque<String>,
    status: Result<String, String>,
    editing: Option<Editing>,
    command_edit: Option<CommandEdit>,
    block_edit: Option<BlockEdit>,
    confirm_delete: Option<usize>,
    /// Kuru profilu velk un kur kartītes bija iepriekšējā kadrā.
    profile_drag: Option<usize>,
    profile_rects: Vec<egui::Rect>,
    delete_now: Option<usize>,
    /// Atvērts Windows faila logs.
    dialog: Option<Dialog>,
    sensors: sensors::State,
    scan: scan::State,
    tiles: layout::State,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings =
            cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_else(Settings::first_run);
        Self::with_settings(settings, &cc.egui_ctx)
    }

    fn with_settings(settings: Settings, ctx: &egui::Context) -> Self {
        let (commands, events) = link::start(ctx.clone());
        let mut app = Self {
            settings,
            languages: Vec::new(),
            colors_open: false,
            logo: None,
            narrow: false,
            commands,
            events,
            ports: list_ports(),
            connection: Connection::Closed,
            pending: None,
            queued: None,
            sequence: None,
            confirm_sequence: false,
            exchange: None,
            reading: None,
            history: VecDeque::new(),
            polling: false,
            last_send: None,
            logging: false,
            stats: Stats::default(),
            traffic: VecDeque::new(),
            status: Ok(String::new()),
            editing: None,
            command_edit: None,
            block_edit: None,
            confirm_delete: None,
            profile_drag: None,
            profile_rects: Vec::new(),
            delete_now: None,
            dialog: None,
            sensors: sensors::State::default(),
            scan: scan::State::default(),
            tiles: Default::default(),
        };
        app.load_languages(&lang::folder());
        app.add_first_profile();
        // Agrāk ierīce ar vairākām reģistru grupām bija vairāki ieraksti.
        app.settings.profiles = profiles::merge(std::mem::take(&mut app.settings.profiles));
        let sensors = app.settings.sensors.iter_mut().map(|s| &mut s.profile);
        app.settings.profiles.iter_mut().chain(sensors).for_each(Profile::update_old);
        if app.status == Ok(String::new()) {
            app.status = Ok(t("status_start"));
        }
        app
    }

    /// No jauna nolasa valodu failus un ieslēdz iestatījumos izvēlēto valodu.
    fn load_languages(&mut self, folder: &std::path::Path) {
        let (languages, errors) = lang::available(folder);
        self.languages = languages;
        self.select_language();
        if !errors.is_empty() {
            self.status = Err(errors.join("  "));
        }
    }

    /// Ja izvēlētās valodas fails ir pazudis, rāda angliski.
    fn select_language(&self) {
        let find = |code: &str| self.languages.iter().find(|l| l.code == code);
        if let Some(language) = find(&self.settings.language).or_else(|| find("en")) {
            lang::select(language);
        }
    }

    fn language_menu(&mut self, ui: &mut egui::Ui) {
        let current = self.settings.language.clone();
        let name = self.languages.iter().find(|l| l.code == current).map_or("English", |l| &l.name);
        let menu = ComboBox::from_id_salt("language").width(90.0).selected_text(name);
        let menu = menu.show_ui(ui, |ui| {
            for language in &self.languages {
                ui.selectable_value(
                    &mut self.settings.language,
                    language.code.clone(),
                    &language.name,
                );
            }
            ui.separator();
            if ui.button(t("language_refresh")).clicked() {
                self.status = Ok(t("language_reloaded"));
                self.load_languages(&lang::folder());
            }
            if ui.button(t("language_add")).clicked() {
                self.add_language();
            }
        });
        menu.response.on_hover_text(t("language"));
        if self.settings.language != current {
            self.select_language();
            self.status = Ok(t("language_changed"));
        }
    }

    /// Izveido tulkojuma paraugu un atver tā mapi.
    fn add_language(&mut self) {
        let folder = lang::folder();
        self.status = match lang::create_template(&folder) {
            Ok(file) => {
                let _ = std::process::Command::new("explorer").arg(&folder).spawn();
                Ok(tf!("language_template_ready", file = file.display()))
            }
            Err(error) => {
                Err(tf!("language_folder_error", folder = folder.display(), error = error))
            }
        };
    }

    /// Pogas strādā arī atkārtotās lasīšanas laikā: komandu nosūta starp nolasījumiem.
    fn can_send(&self) -> bool {
        self.connection == Connection::Open
            && self.queued.is_none()
            && self.sequence.is_none()
            && !self.sensors.busy()
            && !self.scan.running()
            && self.pending.as_ref().is_none_or(|p| match p.source {
                Source::Panel => self.polling,
                Source::Monitor(_) => self.sensors.running,
                _ => false,
            })
    }

    fn send(&mut self, frame: Vec<u8>, source: Source) {
        self.send_with(frame, source, self.settings.timeout);
    }

    /// `timeout` ir sekundes; katram sensoram tas var būt savs.
    fn send_with(&mut self, frame: Vec<u8>, source: Source, timeout: f64) {
        let ascii = self.settings.ascii;
        if source == Source::Scan {
            // Simtiem klusu ID izspiestu no saraksta visu pārējo.
        } else if ascii {
            self.trace("TX", source, &modbus::to_ascii(&frame), ascii);
        } else {
            self.trace("TX", source, &frame, ascii);
        }
        self.pending = Some(Pending {
            frame: frame.clone(),
            ascii,
            source,
            first_register: self.settings.first_register,
            count: self.settings.count,
        });
        self.last_send = Some(Instant::now());
        let careful = matches!(source, Source::Monitor(key) if self.sensors.missed(key));
        let _ = self.commands.send(Command::Send {
            frame,
            ascii,
            timeout: Duration::from_secs_f64(timeout),
            remove_echo: self.settings.remove_echo,
            careful,
        });
    }

    fn remember(&mut self, reading: Reading) {
        self.history.push_back(reading.clone());
        if self.history.len() > MAX_HISTORY {
            self.history.pop_front();
        }
        self.reading = Some(reading);
    }

    /// Viena rinda līnijas datos: laiks, no kurienes komanda sūtīta, virziens un baiti.
    fn trace(&mut self, direction: &str, source: Source, bytes: &[u8], ascii: bool) {
        let names = [t("tab_read_write"), t("tab_builder"), t("sensors"), t("script")];
        let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
        let from = &names[match source {
            Source::Panel => 0,
            Source::Builder | Source::Sequence => 1,
            Source::Monitor(_) | Source::Address | Source::Output(_) | Source::Scan => 2,
            Source::Script => 3,
        }];
        let time = chrono::Local::now().format("%H:%M:%S%.3f");
        let text = match bytes {
            [] => t("nothing"),
            _ if ascii => modbus::ascii_text(bytes),
            _ => modbus::hex(bytes),
        };
        self.traffic.push_back(format!("{time}  {from:<width$}  {direction}  {text}"));
        if self.traffic.len() > MAX_TRAFFIC_LINES {
            self.traffic.pop_front();
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Opened => {
                self.connection = Connection::Open;
                self.status = Ok(tf!("status_opened", port = port_label(&self.settings.port.name)));
            }
            Event::Closed => self.status = Ok(t("status_closed")),
            Event::PortError(error) => {
                self.connection = Connection::Closed;
                self.pending = None;
                self.queued = None;
                self.sequence = None;
                self.polling = false;
                self.sensors.stop();
                self.scan.stop();
                self.status = Err(match error {
                    PortError::Open(error) => {
                        let port = port_label(&self.settings.port.name);
                        tf!("error_port_open", port = port, error = error)
                    }
                    PortError::NotOpen => t("error_port_not_open"),
                    PortError::Lost(error) => tf!("error_port_lost", error = error),
                });
            }
            Event::Reply { response, elapsed } => {
                let Some(request) = self.pending.take() else { return };
                let ascii = request.ascii;
                if request.source != Source::Scan {
                    self.trace("RX", request.source, &response, ascii);
                } else if !response.is_empty() {
                    let sent = if ascii { modbus::to_ascii(&request.frame) } else { request.frame.clone() };
                    self.trace("TX", request.source, &sent, ascii);
                    self.trace("RX", request.source, &response, ascii);
                }
                let function = request.frame[1];
                let silent = response.is_empty();
                let response = if ascii && !response.is_empty() {
                    modbus::from_ascii(&response)
                } else {
                    Ok(response)
                };
                let result =
                    response.as_ref().map_err(Clone::clone).and_then(|r| modbus::check_response(&request.frame, r));
                let response = response.unwrap_or_default();
                if request.source == Source::Scan {
                    self.scan_reply(&response, silent, result.is_ok());
                    return;
                }
                if matches!(request.source, Source::Monitor(_) | Source::Address | Source::Output(_) | Source::Script) {
                    match &result {
                        Ok(_) => self.stats.add(elapsed.as_secs_f64() * 1000.0),
                        // Adreses pārbaudē klusums var būt tieši tas, ko gaida.
                        Err(_) if request.source == Source::Address => {}
                        Err(_) => self.stats.failed += 1,
                    }
                    self.sensor_reply(request.source, &response, silent, result);
                    return;
                }
                if request.source != Source::Panel {
                    match &result {
                        Ok(data) => {
                            // Uz ID 0 neviens neatbild, tāpēc datu var nebūt.
                            if modbus::is_standard(&request.frame) && function <= 4 && !data.is_empty() {
                                let word = |i| u16::from_be_bytes([request.frame[i], request.frame[i + 1]]);
                                let s = &mut self.settings;
                                let first_register = word(2) as u32 + s.offset;
                                let key = (function, first_register);
                                let from_panel = key == (s.function, s.first_register);
                                if !from_panel && s.other_rows_for != key {
                                    s.other_rows_for = key;
                                    s.other_rows.clear();
                                }
                                self.remember(Reading {
                                    time: now_text(),
                                    id: request.frame[0],
                                    from_panel,
                                    function,
                                    first_register,
                                    count: word(4),
                                    data: data.clone(),
                                });
                            }
                            self.stats.add(elapsed.as_secs_f64() * 1000.0);
                            self.status = Ok(t("status_done"));
                        }
                        Err(error) => {
                            self.stats.failed += 1;
                            self.status = Err(error.clone());
                        }
                    }
                    let result = result.map(|_| ());
                    self.builder_reply(request.source, request.frame, response, result);
                    return;
                }
                match result {
                    Ok(data) => {
                        let ms = elapsed.as_secs_f64() * 1000.0;
                        self.stats.add(ms);
                        if function > 4 {
                            self.status = Ok(t("status_written"));
                            return;
                        }
                        self.status = Ok(tf!("status_read", ms = format!("{ms:.0}")));
                        self.remember(Reading {
                            time: now_text(),
                            id: request.frame[0],
                            from_panel: true,
                            function,
                            first_register: request.first_register,
                            count: request.count,
                            data,
                        });
                        if self.logging && let Err(e) = self.append_log() {
                            self.logging = false;
                            self.status = Err(tf!("error_csv", error = e));
                        }
                    }
                    Err(error) => {
                        self.stats.failed += 1;
                        self.status = Err(error);
                    }
                }
            }
        }
    }

    /// Vērtība tabulas rindā; `None`, ja to jau aizņem iepriekšējās rindas 32 bitu skaitlis.
    fn value(&self, reading: &Reading, index: usize) -> Option<String> {
        if modbus::is_bits(reading.function) {
            return Some((reading.data[index / 8] >> (index % 8) & 1).to_string());
        }
        let mut start = 0;
        while start < index {
            start += self.row_format(reading, start).width();
        }
        if start != index {
            return None;
        }
        let row = self.settings.rows(reading).get(index).cloned().unwrap_or_default();
        let s = &self.settings;
        let text = row.text(&reading.data[index * 2..], s.high_byte_first, s.high_word_first);
        Some(text.unwrap_or_else(|| t("needs_two_registers")))
    }

    /// Vēstures rindas, jaunākā pirmā: tie paši reģistri, kas pēdējā nolasījumā.
    fn history_entries(&self) -> Vec<&Reading> {
        let Some(newest) = &self.reading else { return Vec::new() };
        self.history.iter().rev().filter(|r| r.same_source(newest)).collect()
    }

    /// Vēstures kolonnas: tabulas rindas numurs un virsraksts.
    fn history_columns(&self, reading: &Reading) -> Vec<(usize, String)> {
        let title = |i: usize| {
            let row = self.settings.rows(reading).get(i).filter(|_| !modbus::is_bits(reading.function));
            let name = match row.map(|r| r.note.trim()) {
                Some(note) if !note.is_empty() => note.to_string(),
                _ => (reading.first_register + i as u32).to_string(),
            };
            match row.filter(|r| !r.unit.is_empty()) {
                Some(row) => format!("{name}, {}", row.unit),
                None => name,
            }
        };
        let used = (0..reading.count as usize).filter(|&i| self.value(reading, i).is_some());
        used.map(|i| (i, title(i))).collect()
    }

    /// Visa vēsture kā teksts; pirmajā rindā virsraksti.
    fn history_cells(&self) -> Vec<Vec<String>> {
        let entries = self.history_entries();
        let Some(newest) = entries.first() else { return Vec::new() };
        let columns = self.history_columns(newest);
        let mut lines = vec![vec![t("time")]];
        lines[0].extend(columns.iter().map(|(_, title)| title.clone()));
        for entry in entries {
            let mut line = vec![entry.time.clone()];
            line.extend(columns.iter().map(|(i, _)| self.value(entry, *i).unwrap_or_default()));
            lines.push(line);
        }
        lines
    }

    /// Ielīmēšanai Excel: kolonnas atdala tabulators, un skaitļiem ir komats tāpat kā CSV failā,
    /// jo `23.2` latviešu Excel pārvērstu datumā.
    fn history_for_excel(&self) -> String {
        let mut lines = self.history_cells();
        for line in lines.iter_mut().skip(1) {
            for value in &mut line[1..] {
                *value = value.replace('.', ",");
            }
        }
        lines.iter().map(|line| line.join("\t") + "\r\n").collect()
    }

    fn history_for_file(&self) -> String {
        aligned_text(&self.history_cells())
    }

    fn row_format(&self, reading: &Reading, index: usize) -> Format {
        self.settings.rows(reading).get(index).map_or(Format::I16, |r| r.format)
    }

    /// Pieliek rindas CSV failam. Semikols un decimālais komats, lai to pareizi atver latviešu Excel.
    fn append_log(&self) -> std::io::Result<()> {
        let Some(reading) = &self.reading else { return Ok(()) };
        let mut file =
            OpenOptions::new().create(true).append(true).open(&self.settings.log_path)?;
        let mut text = String::new();
        if file.metadata()?.len() == 0 {
            text.push_str(&format!("\u{FEFF}{}\r\n", t("csv_header")));
        }
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        for i in 0..reading.count as usize {
            let Some(value) = self.value(reading, i) else { continue };
            let note = self.settings.rows.get(i).map_or("", |r| r.note.as_str());
            text.push_str(&format!(
                "{time};{};{};{};\"{}\"\r\n",
                reading.id,
                reading.first_register + i as u32,
                value.replace('.', ","),
                note.replace('"', "\"\"")
            ));
        }
        file.write_all(text.as_bytes())
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }

    // Strādā arī tad, kad logs ir minimizēts, lai atkārtotā lasīšana neapstātos.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl App {
    fn tick(&mut self, ctx: &egui::Context) {
        self.check_dialog();
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        if self.connection != Connection::Open || self.pending.is_some() {
            return;
        }
        if let Some((frame, source)) = self.queued.take() {
            self.send(frame, source);
        } else if self.sequence.is_some() {
            self.advance_sequence(ctx);
        } else if self.sensors_tick(ctx) {
            // sensoru cilne kaut ko nosūtīja
        } else if self.polling {
            let interval = Duration::from_secs_f64(self.settings.interval);
            let waited = self.last_send.map_or(interval, |t| t.elapsed());
            if waited < interval {
                ctx.request_repaint_after(interval - waited);
            } else {
                match self.settings.read_frame() {
                    Ok(frame) => self.send(frame, Source::Panel),
                    Err(error) => {
                        self.polling = false;
                        self.status = Err(error);
                    }
                }
            }
        }
    }
}

/// TXT failam: kolonnas izlīdzina ar atstarpēm, lai to var lasīt Notepad.
fn aligned_text(lines: &[Vec<String>]) -> String {
    let columns = lines.first().map_or(0, Vec::len);
    let widths: Vec<usize> = (0..columns)
        .map(|c| lines.iter().map(|line| line[c].chars().count()).max().unwrap_or(0))
        .collect();
    let mut text = String::from("\u{FEFF}");
    for line in lines {
        let cells = line.iter().zip(&widths).map(|(cell, &width)| format!("{cell:<width$}"));
        text.push_str(cells.collect::<Vec<_>>().join("   ").trim_end());
        text.push_str("\r\n");
    }
    text
}

fn now_text() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn port_label(name: &str) -> String {
    if name == SIMULATOR { t("simulator") } else { name.to_string() }
}

/// (porta nosaukums, apraksts sarakstā); simulatora aprakstu pieliek logs
fn list_ports() -> Vec<(String, String)> {
    let mut ports: Vec<_> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let label = match p.port_type {
                serialport::SerialPortType::UsbPort(usb) => match usb.product {
                    Some(product) => format!("{} – {product}", p.port_name),
                    None => p.port_name.clone(),
                },
                _ => p.port_name.clone(),
            };
            (p.port_name, label)
        })
        .collect();
    ports.push((SIMULATOR.into(), String::new()));
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    use egui_kittest::{Harness, kittest::NodeT, kittest::Queryable};

    /// Īsts programmas logs bez ekrāna, savienots ar simulatoru.
    fn window(settings: Settings) -> Harness<'static, App> {
        let mut settings = settings;
        settings.port.name = SIMULATOR.into();
        let app = App::with_settings(settings, &egui::Context::default());
        let mut window = Harness::builder().with_size([1100.0, 900.0]).with_accessibility_check(false).build_ui_state(
            |ui, app: &mut App| {
                app.tick(ui.ctx());
                app.show(ui);
            },
            app,
        );
        click(&mut window, "Savienot");
        wait(&mut window, |app| app.connection == Connection::Open);
        window
    }

    fn click(window: &mut Harness<'static, App>, label: &str) {
        window.get_by_label(label).click();
        window.step();
        window.step();
    }

    /// Nospiež arī pogu, kas ir zem ritināmās daļas malas.
    fn press(window: &mut Harness<'static, App>, label: &str) {
        window.get_by_label(label).click_accesskit();
        window.step();
        window.step();
    }

    fn wait(window: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
        let started = Instant::now();
        while !done(window.state()) {
            assert!(started.elapsed() < Duration::from_secs(5), "{:?}", window.state().status);
            std::thread::sleep(Duration::from_millis(5));
            window.step();
        }
        window.step();
    }

    fn saved(codes: &[&str]) -> Vec<SavedCommand> {
        let command = |code: &&str| SavedCommand {
            name: code.to_string(),
            frame: modbus::raw_request(code).unwrap(),
        };
        codes.iter().map(command).collect()
    }

    fn builder(codes: &[&str]) -> Settings {
        Settings { tab: Tab::Builder, saved: saved(codes), pause_ms: 30, ..Default::default() }
    }

    #[test]
    fn read_button_fills_the_table() {
        let mut w = window(Settings::default());
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.reading.is_some());
        // Kartītē, tabulā blakus līnijas datiem un vēsturē.
        assert_eq!(w.get_all_by_label("223").count(), 3);
        assert_eq!(w.get_all_by_label("561").count(), 3);
    }

    #[test]
    fn arrows_change_the_data_type_of_a_builder_reading() {
        let mut w = window(builder(&[]));
        click(&mut w, "Sūtīt");
        wait(&mut w, |app| app.reading.is_some());
        assert_eq!(w.get_all_by_label("40002").count(), 2);
        assert_eq!(w.get_all_by_label("223").count(), 2);
        assert_eq!(w.get_all_by_label("561").count(), 2);
        // Visai tabulai jābūt redzamai bez ritināšanas: piezīmju virsraksts ir tās pēdējā kolonnā.
        let rect = w.get_by_label("Piezīme").rect();
        assert!(rect.left() > 380.0 && rect.right() < 800.0, "{rect:?}");
        let arrow = |w: &mut Harness<'static, App>, label: &str| {
            w.get_all_by_label(label).next().unwrap().click();
            w.step();
            w.step();
        };
        arrow(&mut w, "Nākamais datu tips");
        arrow(&mut w, "Nākamais datu tips");
        w.get_by_label("INT32");
        assert_eq!(w.get_all_by_label("14615089").count(), 2); // 0x00DF0231
        assert!(w.query_by_label("561").is_none());
        for _ in 0..3 {
            arrow(&mut w, "Iepriekšējais datu tips");
        }
        w.get_by_label("BIN");
        w.state_mut().settings.rows[0].note = "Sūknis".into();
        click(&mut w, "Notīrīt piezīmes");
        assert!(w.state().settings.rows[0].note.is_empty());
    }

    #[test]
    fn bits_from_the_builder_are_shown_too() {
        let mut w = window(builder(&["02 01 00 00 00 0A"]));
        click(&mut w, "Sūtīt visas pēc kārtas");
        wait(&mut w, |app| app.reading.is_some());
        assert_eq!(w.get_all_by_label("40009").count(), 2);
    }

    /// Telefona platumā nekas nedrīkst iziet pāri malai, un galvenajām pogām jāstrādā.
    #[test]
    fn phone_layout_fits_and_works() {
        for language in ["lv", "en", "de"] {
            for tab in [Tab::ReadWrite, Tab::Builder, Tab::Profiles, Tab::Sensors, Tab::About] {
                let mut settings = Settings { language: language.into(), tab, ..Default::default() };
                settings.port.name = SIMULATOR.into();
                settings.draft.function = 16;
                settings.saved = saved(&["02 10 00 02 00 02 04 00 01 00 02"]);
                let app = App::with_settings(settings, &egui::Context::default());
                let mut w = Harness::builder()
                    .with_size([360.0, 2400.0])
                    .with_accessibility_check(false)
                    .build_ui_state(
                        |ui, app: &mut App| {
                            app.tick(ui.ctx());
                            app.show(ui);
                        },
                        app,
                    );
                let fits = |w: &Harness<'static, App>| {
                    for node in w.get_all_by(|_| true) {
                        let node = node.accesskit_node();
                        if node.role() == egui::accesskit::Role::TextRun {
                            continue; // garš teksts laukā ritinās, bet pats lauks der
                        }
                        let Some(rect) = node.bounding_box() else { continue };
                        let label = (node.role(), node.label(), node.value());
                        assert!(rect.x1 <= 360.5, "{language}: {label:?} {rect:?}");
                    }
                };
                w.step();
                fits(&w);
                click(&mut w, &t("connect"));
                wait(&mut w, |app| app.connection == Connection::Open);
                fits(&w);
                if tab == Tab::ReadWrite {
                    click(&mut w, &t("read_button"));
                    wait(&mut w, |app| app.reading.is_some());
                    w.get_by_label("223");
                    click(&mut w, &t("history")); // telefonā vēsture ir sakļauta
                    for _ in 0..20 {
                        w.step();
                    }
                    assert_eq!(w.get_all_by_label("223").count(), 2);
                } else if tab == Tab::Sensors {
                    let profile = w.state().settings.profiles[0].clone();
                    w.state_mut().add_sensor(&profile);
                    let step = sensors::Step::If { sensor: 1, value: 0, above: true, limit: 30.0 };
                    let script = sensors::Script { steps: vec![step], ..Default::default() };
                    w.state_mut().settings.scripts.push(script);
                    w.state_mut().start_monitor();
                    wait(&mut w, |app| app.sensors.log_len() > 0);
                    w.state_mut().sensors.running = false;
                    press(&mut w, &t("address_change"));
                    w.get_by_label(&t("address_title"));
                } else if tab == Tab::About {
                    w.get_by_label(&t("terms_warranty"));
                } else if tab == Tab::Profiles {
                    click(&mut w, &t("edit"));
                    w.get_by_label(&t("profile_commands_hint"));
                } else {
                    click(&mut w, &t("save_to_list"));
                    assert_eq!(w.state().settings.saved.len(), 2);
                }
                fits(&w);
            }
        }
    }

    fn profile_window() -> Harness<'static, App> {
        window(Settings { tab: Tab::Profiles, ..Default::default() })
    }

    #[test]
    fn profile_is_applied_and_read() {
        let mut w = profile_window();
        click(&mut w, "Lietot");
        assert!(w.state().settings.tab == Tab::Sensors);
        assert_eq!(w.state().settings.sensors.len(), 1);
        click(&mut w, "Lasīt / rakstīt");
        assert_eq!(w.state().settings.id, 1);
        assert_eq!(w.state().settings.saved.len(), 3);
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.reading.is_some());
        w.get_by_label("22.3 °C");
        w.get_by_label("56.1 %");

        // Ierīces adrese nav temperatūra: tai ir savas rindas.
        click(&mut w, "Konstruktors");
        w.get_all_by_label("Sūtīt").nth(2).unwrap().click();
        wait(&mut w, |app| app.reading.as_ref().is_some_and(|r| r.first_register == 40000));
        assert!(w.query_by_label("(× 0.1)").is_none());
        assert_eq!(w.state().settings.rows[0].note, "Temperatūra");
    }

    #[test]
    fn profile_is_edited_saved_and_deleted() {
        let mut w = profile_window();
        click(&mut w, "Labot");
        w.get_all_by_value("THM-V6").next().unwrap().focus();
        w.step();
        w.get_all_by_value("THM-V6").next().unwrap().type_text(" pagrabs");
        w.step();
        w.step();
        click(&mut w, "Atcelt");
        assert_eq!(w.state().settings.profiles[0].name, "THM-V6");

        click(&mut w, "Labot");
        w.state_mut().editing.as_mut().unwrap().set_name("Pagrabs");
        w.step();
        click(&mut w, "Saglabāt");
        assert_eq!(w.state().settings.profiles[0].name, "Pagrabs");
        assert_eq!(w.state().settings.profiles.len(), 1);

        click(&mut w, "Jauns profils");
        click(&mut w, "Saglabāt");
        assert_eq!(w.state().settings.profiles.len(), 2);

        w.get_all_by_label("Dzēst").next().unwrap().click();
        w.step();
        w.step();
        assert_eq!(w.state().settings.profiles.len(), 2); // vispirms jautā
        click(&mut w, "Jā, dzēst");
        assert_eq!(w.state().settings.profiles.len(), 1);
        assert_eq!(w.state().settings.profiles[0].name, "Jauns profils");
        // Izdzēsts sākuma profils nākamreiz neatgriežas.
        w.state_mut().add_first_profile();
        assert_eq!(w.state().settings.profiles.len(), 1);
    }

    #[test]
    fn profile_goes_through_a_file_without_replacing() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let folder = std::env::temp_dir().join(format!("cuk-cuk-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (good, bad) = (folder.join("a.json"), folder.join("b.json"));
        let profile = app.settings.profiles[0].clone();
        app.export_profile(&profile, &good);
        assert!(app.status.is_ok());
        std::fs::write(&bad, "nav profils").unwrap();
        app.import_profiles(&[good.clone()]);
        assert!(app.status.is_ok());
        app.import_profiles(&[good, bad]);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(app.status.as_ref().unwrap_err().contains("b.json"));
        let names: Vec<_> = app.settings.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["THM-V6", "THM-V6 (2)", "THM-V6 (3)"]);
        assert_eq!(app.settings.profiles[1].rows, profile.rows);
    }

    #[test]
    fn numbers_change_with_arrows_list_and_keyboard() {
        let mut w = window(builder(&[]));
        let press = |w: &mut Harness<'static, App>, label: &str, n: usize| {
            w.get_all_by_label(label).nth(n).unwrap().click();
            w.step();
            w.step();
        };
        // Lauku secība: ID, reģistrs, skaits, pauze.
        press(&mut w, "Palielināt", 0);
        assert_eq!(w.state().settings.draft.id, 3);
        press(&mut w, "Samazināt", 1);
        assert_eq!(w.state().settings.draft.register, 40001);
        press(&mut w, "Izvēlēties no saraksta", 1);
        w.step();
        click(&mut w, "40005");
        assert_eq!(w.state().settings.draft.register, 40005);
        assert!(w.query_by_label("40006").is_none()); // saraksts aizveras

        w.get_all_by_value("40005").next().unwrap().click();
        w.step();
        w.step();
        w.get_all_by_value("40005").next().unwrap().type_text("40123");
        w.step();
        w.key_press(egui::Key::Enter);
        w.step();
        w.step();
        assert_eq!(w.state().settings.draft.register, 40123);
        press(&mut w, "Palielināt", 1);
        assert_eq!(w.state().settings.draft.register, 40124);
        // Zem mazākās vērtības neiet.
        press(&mut w, "Samazināt", 2);
        press(&mut w, "Samazināt", 2);
        assert_eq!(w.state().settings.draft.count, 1);
    }

    /// Iestatījumi no iepriekšējās versijas: jauno lauku tajos nav, un nekas nedrīkst pazust.
    #[test]
    fn settings_of_older_versions_still_load() {
        let mut old = serde_json::to_value(builder(&["02 03 00 02 00 02"])).unwrap();
        old["rows"] = serde_json::json!([{ "format": "U16", "scale": 0.1, "note": "Sūknis" }]);
        for key in ["ascii", "sensors", "sensor_interval", "scripts", "other_rows", "other_rows_for", "profiles", "profiles_ready", "zoom", "layout", "tile_zoom", "custom", "colors"] {
            old.as_object_mut().unwrap().remove(key).unwrap();
        }
        let settings: Settings = serde_json::from_value(old).unwrap();
        assert_eq!((settings.saved.len(), settings.rows[0].note.as_str()), (1, "Sūknis"));
        let app = App::with_settings(settings, &egui::Context::default());
        assert_eq!(app.settings.profiles[0].name, "THM-V6");
    }

    #[test]
    fn data_type_is_chosen_in_the_reading_panel() {
        let mut w = window(Settings::default());
        w.get_by_value("INT16").click();
        w.step();
        w.step();
        click(&mut w, "INT32");
        assert!(w.state().settings.rows.iter().all(|r| r.format == Format::I32));
        assert_eq!(w.state().settings.write_size(), WriteSize::Bits16);
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.reading.is_some());
        assert_eq!(w.get_all_by_label("14615089").count(), 3); // 0x00DF0231

        // Vairāk reģistru: jaunie ir tāda paša tipa.
        w.state_mut().settings.count = 4;
        w.step();
        assert!(w.state().settings.rows.len() == 4 && w.state().settings.rows[3].format == Format::I32);
        w.state_mut().settings.rows[2].format = Format::F32;
        w.step();
        w.get_by_value("Dažādi");
    }

    #[test]
    fn writing_has_three_sizes() {
        let mut w = window(Settings::default());
        let pick = |w: &mut Harness<'static, App>, from: &str, to: &str| {
            w.get_by_value(from).click();
            w.step();
            w.step();
            click(w, to);
        };
        pick(&mut w, "16 bitu reģistri", "32 bitu reģistri");
        assert_eq!(w.state().settings.write_function, 16);
        w.state_mut().settings.write_values = "12.5".into();
        w.step();
        w.get_by_label("Rakstīs kā FLOAT32");
        click(&mut w, "Rakstīt ierīcē");
        wait(&mut w, |app| app.stats.ok == 1);
        assert!(w.state().traffic[0].contains("02 10 00 02 00 02 04 41 48 00 00"));

        pick(&mut w, "32 bitu reģistri", "1 bita izejas");
        assert_eq!(w.state().settings.write_function, 5);
        w.state_mut().settings.write_values = "1 0".into();
        w.step();
        w.get_all_by_value("1 0").next().unwrap().focus();
        w.step();
        w.get_all_by_value("1 0").next().unwrap().type_text(" 1");
        w.step();
        w.step();
        assert_eq!(w.state().settings.write_function, 15);
        click(&mut w, "Rakstīt ierīcē");
        wait(&mut w, |app| app.stats.ok == 2);
        let sent = w.state().traffic.iter().any(|l| l.contains("02 0F 00 02 00 03 01 "));
        assert!(sent, "{:?}", w.state().traffic);
        w.state_mut().settings.write_values = "0".into();
        pick(&mut w, "1 bita izejas", "16 bitu reģistri");
        assert_eq!(w.state().settings.write_function, 6);
        w.get_by_label("Rakstīs kā UINT16");
    }

    #[test]
    fn saved_command_can_be_edited() {
        let codes = ["02 06 00 02 00 07", "02 03 00 02 00 02"];
        let mut settings = builder(&codes);
        // Vecā kļūda: pilnam kadram CRC pielikts otrreiz.
        settings.saved[0].frame = modbus::with_crc(settings.saved[1].frame.clone());
        settings.draft.register = 40009;
        let mut w = window(settings);
        let edit = |w: &mut Harness<'static, App>, n: usize| {
            w.get_all_by_label("Labot").nth(n).unwrap().click();
            w.step();
            w.step();
        };
        let hex = |w: &Harness<'static, App>, n: usize| {
            modbus::hex(&w.state().settings.saved[n].frame)
        };
        edit(&mut w, 0);
        w.get_by_label("Labo 1. komandu");
        assert_eq!(w.state().settings.draft.function, 3);
        click(&mut w, "Saglabāt izmaiņas");
        assert_eq!(hex(&w, 0), "02 03 00 02 00 02 65 F8");
        assert_eq!(w.state().settings.draft.register, 40009); // konstruktors kā iepriekš

        edit(&mut w, 1);
        w.state_mut().settings.draft.id = 5;
        w.step();
        click(&mut w, "Atcelt");
        assert_eq!(hex(&w, 1), "02 03 00 02 00 02 65 F8");
        edit(&mut w, 1);
        w.state_mut().settings.draft.id = 5;
        w.state_mut().settings.draft.name = "Pagrabs".into();
        w.step();
        click(&mut w, "Saglabāt izmaiņas");
        assert!(hex(&w, 1).starts_with("05 03 00 02 00 02"));
        assert_eq!(w.state().settings.saved[1].name, "Pagrabs");
        assert_eq!(w.state().settings.saved.len(), 2);
    }

    /// Atvērt un saglabāt bez izmaiņām nedrīkst mainīt nevienu baitu.
    #[test]
    fn editing_without_changes_keeps_the_bytes() {
        for high_byte_first in [true, false] {
            let codes = [
                "02 01 00 00 00 0A", "00 03 00 00 00 01", "02 05 00 01 FF 00", "02 05 00 01 00 00",
                "02 06 00 02 FF FB", "00 10 00 00 00 01 02 00 02", "02 10 00 02 00 02 04 41 48 00 00",
                "02 41 01", "FF 03 00 02 00 01",
            ];
            let settings = Settings { high_byte_first, ..builder(&codes) };
            let mut app = App::with_settings(settings, &egui::Context::default());
            for command in app.settings.saved.clone() {
                app.settings.draft = app.settings.draft_from(&command);
                assert_eq!(app.settings.draft_frame(), Ok(command.frame), "{}", command.name);
            }
        }
    }

    #[test]
    fn ascii_mode_is_chosen_and_works() {
        let settings = Settings { ascii: true, ..Default::default() };
        let mut w = window(settings);
        w.get_by_label(":020300020002F7");
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.reading.is_some());
        assert_eq!(w.get_all_by_label("561").count(), 3);
        assert!(w.state().traffic[0].ends_with("TX  :020300020002F7 CR LF"));
        assert!(w.state().traffic[1].ends_with("RX  :02030400DF0231E5 CR LF"));
        click(&mut w, "Konstruktors");
        click(&mut w, "Sūtīt");
        wait(&mut w, |app| app.exchange.is_some());
        w.get_by_label("Atbilde ir pareiza.");
        assert_eq!(w.get_all_by_label("LRC").count(), 3); // sastādītā, nosūtītā, atbilde

        click(&mut w, "Atvienot");
        w.get_by_value("ASCII").click();
        w.step();
        w.step();
        click(&mut w, "RTU");
        assert!(!w.state().settings.ascii);
        assert_eq!(w.get_all_by_label("CRC").count(), 3);
    }

    #[test]
    fn damaged_ascii_reply_is_an_error() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.settings.ascii = true;
        for (line, text) in [(&b":02030400DF0231E6\r\n"[..], "LRC"), (b":0203", "nepilnīga")] {
            app.send(modbus::read_request(2, 3, 2, 2), Source::Panel);
            app.handle(Event::Reply { response: line.to_vec(), elapsed: Duration::ZERO });
            assert!(app.status.as_ref().unwrap_err().contains(text));
            assert!(app.reading.is_none());
        }
    }

    #[test]
    fn byte_order_is_changed_next_to_the_results() {
        let mut w = window(builder(&[]));
        click(&mut w, "Sūtīt");
        wait(&mut w, |app| app.reading.is_some());
        click(&mut w, "Augstākais baits pirmais");
        assert_eq!(w.get_all_by_label("-8448").count(), 2); // 00 DF kļūst par DF 00
        click(&mut w, "Augstākais baits pirmais");
        assert_eq!(w.get_all_by_label("223").count(), 2);
        w.state_mut().settings.rows[0].format = Format::I32;
        click(&mut w, "Augstākais vārds pirmais (32 bitu)");
        assert_eq!(w.get_all_by_label("36765919").count(), 2); // 02 31 00 DF
        assert_eq!(w.state().traffic.len(), 2); // ierīci no jauna nelasa
    }

    #[test]
    fn history_lists_readings_with_values() {
        let mut settings = Settings { interval: 0.1, ..Default::default() };
        let row = |note: &str, unit: &str| Row {
            scale: 0.1,
            note: note.into(),
            unit: unit.into(),
            ..Default::default()
        };
        settings.rows = vec![row("Temperatūra", "°C"), row("Mitrums", "%")];
        let mut w = window(settings);
        w.state_mut().polling = true;
        wait(&mut w, |app| app.history.len() == 3);
        w.state_mut().polling = false;
        wait(&mut w, |app| app.pending.is_none());
        let count = w.state().history.len();
        w.get_by_label("Temperatūra, °C");
        w.get_by_label("Mitrums, %");
        // Vēsturē ir tikai skaitlis; tabulā blakus vēl viens.
        assert_eq!(w.get_all_by_label("22.3").count(), count + 1);
        // Cita reizinātāja dēļ pārrēķinās arī vecie nolasījumi.
        w.state_mut().settings.rows[0].scale = 1.0;
        w.step();
        assert_eq!(w.get_all_by_label("223").count(), count + 1);

        // Citas komandas atbilde šo vēsturi nejauc un neizdzēš.
        w.state_mut().queued = Some((modbus::read_request(2, 3, 0, 1), Source::Builder));
        wait(&mut w, |app| app.history.len() == count + 1);
        assert!(w.query_by_label("Temperatūra, °C").is_none());
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.history.len() == count + 2);
        assert_eq!(w.get_all_by_label("223").count(), count + 2);
        assert!(w.query_by_label("Saglabāt TXT").is_some());
        w.get_all_by_label("Kopēt").next().unwrap().click();
        w.step();
        w.step();
        assert_eq!(w.state().status, Ok(format!("Vēsture nokopēta, rindas: {}.", count + 1)));
        w.get_all_by_label("Notīrīt").next().unwrap().click();
        w.step();
        w.step();
        assert!(w.state().history.is_empty() && !w.state().traffic.is_empty());
    }

    fn sensor_window() -> Harness<'static, App> {
        let mut w = window(Settings { tab: Tab::Sensors, sensor_interval: 0.5, ..Default::default() });
        for _ in 0..2 {
            click(&mut w, "Pievienot sensoru");
            click(&mut w, "THM-V6");
        }
        w
    }

    /// Izejas modulim kartītē ir poga "Ierakstīt"; sensoriem tās nav.
    #[test]
    fn output_is_written_from_its_card() {
        let mut w = window(Settings { tab: Tab::Sensors, sensor_interval: 0.3, ..Default::default() });
        w.state_mut().add_sensor(&Profile { id: 2, ..Profile::thm_v6() });
        (0..3).for_each(|_| w.step());
        assert_eq!(w.query_all_by_label("Ierakstīt").count(), 0);
        w.state_mut().import_profiles(&["profiles/N4DAC02.json".into()]);
        let module = w.state().settings.profiles.last().unwrap().clone();
        let key = w.state_mut().add_sensor(&Profile { id: 6, ..module });
        (0..3).for_each(|_| w.step());
        assert_eq!(w.get_all_by_label("Ierakstīt").count(), 2);
        let written = |w: &Harness<'static, App>| -> Vec<String> {
            let lines = w.state().traffic.iter().filter(|l| l.contains("TX  06 06"));
            lines.map(|l| l.split("TX  ").nth(1).unwrap()[..17].to_string()).collect()
        };
        // Vērtības izvēle vien ierīcē neko nemaina.
        w.state_mut().sensors.outputs.insert((key, 1), 7.5);
        (0..5).for_each(|_| w.step());
        assert!(written(&w).is_empty());
        w.get_all_by_label("Ierakstīt").nth(1).unwrap().click();
        w.step();
        // Pēc ieraksta ierīci nolasa pašu no sevis, arī ja nolasīšana nav ieslēgta.
        wait(&mut w, |app| app.sensors.log_len() == 1);
        assert_eq!(written(&w), ["06 06 00 01 02 EE"]);
        w.get_by_label("7.5 V");
        w.get_by_label("Ierīce apstiprināja ierakstīšanu.");
        // Strādā arī tad, kad sensorus lasa visu laiku.
        click(&mut w, "Sākt visus");
        wait(&mut w, |app| app.sensors.log_len() >= 3);
        w.state_mut().sensors.outputs.insert((key, 0), 3.3);
        wait(&mut w, |app| app.can_send());
        w.get_all_by_label("Ierakstīt").next().unwrap().click();
        w.step();
        wait(&mut w, |app| app.traffic.iter().any(|l| l.contains("TX  06 06 00 00 01 4A")));
        let before = w.state().sensors.log_len();
        wait(&mut w, |app| app.sensors.log_len() >= before + 3);
        w.get_by_label("3.3 V");
        // Robežas un vērtība pārdzīvo programmas aizvēršanu.
        let back = eframe_round_trip(&w.state().settings);
        assert_eq!(back.sensors[1].profile.rows[1].write, Some((0.1, 10.0)));
    }

    #[test]
    fn several_sensors_are_read_in_turn() {
        let mut w = sensor_window();
        let ids: Vec<u8> = w.state().settings.sensors.iter().map(|s| s.profile.id).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(w.state().settings.sensors[1].profile.name, "THM-V6 (2)");
        click(&mut w, "Sākt visus");
        wait(&mut w, |app| app.sensors.log_len() == 4);
        assert_eq!(w.get_all_by_label("22.3 °C").count(), 2);
        let sent = |w: &Harness<'static, App>| -> Vec<String> {
            let lines = w.state().traffic.iter().filter(|l| l.contains("  TX  "));
            lines.map(|l| l.split("  TX  ").nth(1).unwrap()[..2].to_string()).collect()
        };
        assert_eq!(sent(&w)[..4], ["01", "02", "01", "02"]);
        // Izslēgtu sensoru izlaiž, un ieslēgta pirmās cilnes lasīšana aptur šo.
        w.get_all_by_label("Apturēt").next().unwrap().click();
        w.step();
        w.step();
        assert!(!w.state().settings.sensors[0].active && w.state().sensors.running);
        wait(&mut w, |app| app.sensors.log_len() == 6);
        assert_eq!(sent(&w).last().unwrap(), "02");
        w.state_mut().polling = true;
        wait(&mut w, |app| !app.sensors.running);
        w.state_mut().polling = false;
        let saved = eframe_round_trip(&w.state().settings);
        assert_eq!(saved.sensors.len(), 2);
    }

    #[test]
    fn one_sensor_is_started_and_stopped() {
        let mut w = sensor_window();
        w.get_all_by_label("Sākt").nth(1).unwrap().click();
        w.step();
        w.step();
        wait(&mut w, |app| app.sensors.log_len() == 2);
        // Otru sensoru tas neieslēdz.
        assert!(w.state().traffic.iter().filter(|l| l.contains("  TX  ")).all(|l| l.contains("TX  02 ")));
        click(&mut w, "Apturēt");
        assert!(!w.state().sensors.running); // neviena vairs nav
        click(&mut w, "Sākt visus");
        assert!(w.state().settings.sensors.iter().all(|s| s.active));
        assert_eq!(w.get_all_by_label("Apturēt").count(), 2);
    }

    #[test]
    fn silent_sensor_does_not_hold_up_the_others() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.connection = Connection::Open;
        app.settings.sensor_interval = 0.01;
        app.add_sensor(&Profile::thm_v6());
        app.add_sensor(&Profile::thm_v6());
        app.start_monitor();
        let run = |app: &mut App, count: usize, alive: &[u8]| -> Vec<u8> {
            let mut asked = Vec::new();
            let end = Instant::now() + Duration::from_secs(5);
            while asked.len() < count {
                assert!(Instant::now() < end, "{asked:?}");
                app.sensors_tick(&egui::Context::default());
                let Some(id) = app.pending.as_ref().map(|p| p.frame[0]) else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                asked.push(id);
                let good = modbus::raw_request(&format!("{id:02X} 03 04 00 DF 02 31")).unwrap();
                let response = if alive.contains(&id) { good } else { vec![] };
                app.handle(Event::Reply { response, elapsed: Duration::ZERO });
            }
            asked
        };
        // Trīs reizes mēģina, pēc tam lasa tikai to, kas atbild.
        assert_eq!(run(&mut app, 10, &[2]), [1, 2, 1, 2, 1, 2, 2, 2, 2, 2]);
        // "Sākt" kartītē mēģina uzreiz, un pēc atbildes viss ir kā iepriekš.
        app.switch_sensor(1, true);
        assert_eq!(run(&mut app, 4, &[1, 2]), [1, 2, 1, 2]);
        // Vienīgo sensoru mēģina vienmēr: tas nevienu neaizkavē.
        app.switch_sensor(2, false);
        assert_eq!(run(&mut app, 6, &[]), [1; 6]);
    }

    /// Zīmē tikai tad, kad programma pati to ir palūgusi, kā īstā logā bez peles kustībām.
    #[test]
    fn monitoring_goes_on_without_touching_the_window() {
        let mut w = sensor_window();
        w.get_all_by_label("Nolasīt").next().unwrap().click();
        w.step();
        wait(&mut w, |app| app.sensors.log_len() == 1);
        for _ in 0..10 {
            w.step(); // beidzas pogu animācijas
        }
        w.get_by_label(r#"Nolasīšana ir izslēgta: vērtības, līnijas dati un vēsture mainās tikai tad, kad nospied "Nolasīt"."#);
        click(&mut w, "Sākt visus");
        let started = Instant::now();
        while w.state().sensors.log_len() < 7 {
            assert!(started.elapsed() < Duration::from_secs(6), "{}", w.state().sensors.log_len());
            if w.state().pending.is_some() {
                std::thread::sleep(Duration::from_millis(40)); // atbilde logu pamodina pati
            } else {
                let output = &w.output().viewport_output[&egui::ViewportId::ROOT];
                assert!(output.repaint_delay < Duration::from_secs(1), "{:?}", output.repaint_delay);
                std::thread::sleep(output.repaint_delay);
            }
            w.step();
        }
        assert!(w.state().sensors.running);
        assert_eq!(w.state().traffic.len(), 14);
        w.get_by_label("Nolasīšana ir ieslēgta, vērtības atjaunojas pašas.");
    }

    /// Tas pats, kas notiek, aizverot un atverot programmu.
    fn eframe_round_trip(settings: &Settings) -> Settings {
        #[derive(Default)]
        struct Memory(std::collections::HashMap<String, String>);
        impl eframe::Storage for Memory {
            fn get_string(&self, key: &str) -> Option<String> {
                self.0.get(key).cloned()
            }
            fn set_string(&mut self, key: &str, value: String) {
                self.0.insert(key.into(), value);
            }
            fn remove_string(&mut self, key: &str) {
                self.0.remove(key);
            }
            fn flush(&mut self) {}
        }
        let mut memory = Memory::default();
        eframe::set_value(&mut memory, "x", settings);
        eframe::get_value(&memory, "x").unwrap()
    }

    #[test]
    fn sensor_address_is_changed_and_verified() {
        let mut w = sensor_window();
        w.get_all_by_label("Mainīt adresi...").next().unwrap().click();
        w.step();
        w.step();
        let form = w.state().sensors.form.clone().unwrap();
        // Reģistru un funkciju zina no THM-V6 profila.
        assert_eq!((form.new_id, form.register, form.function, form.alone), (3, 40000, 16, false));
        // THM-V6 adresi maina tikai ar kopējo ID 0: vispirms jāapstiprina, ka citu sensoru nav.
        click(&mut w, "Ierakstīt sensorā");
        assert!(!w.state().sensors.changing() && w.state().sensors.form.is_some());
        w.get_by_label_contains("tikai ar kopējo ID 0");
        click(&mut w, "Pieslēgts tikai šis sensors");
        click(&mut w, "Ierakstīt sensorā");
        wait(&mut w, |app| !app.sensors.changing());
        assert_eq!(w.state().status, Ok("Adrese nomainīta: 1 -> 3. Sensors atbild ar jauno adresi.".into()));
        assert_eq!(w.state().settings.sensors[0].profile.id, 3);
        let sent: Vec<_> = w.state().traffic.iter().filter(|l| l.contains("  TX  ")).cloned().collect();
        assert!(sent[0].contains("TX  01 03 00 02 00 02"));
        assert!(sent[1].contains("TX  00 10 00 00 00 01 02 00 03"));
        assert!(sent[2].contains("TX  03 03 00 02 00 02"));
    }

    /// Poga kartītē, nevis tieša funkcija: saraksta zīmēšanas laikā sensoru saraksts ir izņemts.
    #[test]
    fn write_button_knows_the_other_sensors() {
        let mut w = sensor_window();
        w.get_all_by_label("Mainīt adresi...").next().unwrap().click();
        w.step();
        w.step();
        click(&mut w, "Pieslēgts tikai šis sensors");
        w.state_mut().settings.port.name = "COM7".into(); // ar simulatoru šo pārbaudi izlaiž
        w.get_by_label("Ierakstīt sensorā").click();
        w.step();
        assert_eq!(w.state().sensors.others_to_check(), Some(1));
    }

    /// Līnija, kurā atbildes dod tests; portam nosaukums nav simulators.
    fn address_app(alone: bool) -> App {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.connection = Connection::Open;
        let key = app.add_sensor(&Profile::thm_v6());
        app.start_change(sensors::AddressForm { key, new_id: 7, register: 40000, function: 16, alone, show: false });
        app
    }

    fn answer(app: &mut App, code: &str) {
        // Pašu portu neaiztiek: `tick` ieliek komandu, un tests atbild tā vietā.
        let end = Instant::now() + Duration::from_secs(2);
        while app.pending.is_none() && Instant::now() < end {
            app.sensors_tick(&egui::Context::default());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.pending.is_some());
        let response = if code.is_empty() { vec![] } else { modbus::raw_request(code).unwrap() };
        app.handle(Event::Reply { response, elapsed: Duration::ZERO });
    }

    #[test]
    fn address_change_stops_when_it_is_not_safe() {
        const DATA: &str = "03 04 00 DF 02 31";
        // Uz jauno adresi kāds jau atbild: neko neraksta.
        let mut app = address_app(false);
        answer(&mut app, &format!("07 {DATA}"));
        assert!(!app.sensors.changing() && app.status.as_ref().unwrap_err().contains('7'));
        assert!(!app.traffic.iter().any(|l| l.contains(" 10 00 00 00 01 ")));

        // Sensors ar pašreizējo adresi neatbild: neko neraksta.
        let mut app = address_app(false);
        answer(&mut app, "");
        answer(&mut app, "");
        assert!(!app.sensors.changing() && app.status.is_err());
        assert!(!app.traffic.iter().any(|l| l.contains(" 10 00 00 00 01 ")));

        // Sensors atteicās rakstīt.
        let mut app = address_app(false);
        answer(&mut app, "");
        answer(&mut app, &format!("01 {DATA}"));
        answer(&mut app, "01 90 02");
        assert!(!app.sensors.changing() && app.status.is_err());

        // Pēc rakstīšanas neatbild: sarakstā paliek vecā adrese.
        let mut app = address_app(false);
        answer(&mut app, "");
        answer(&mut app, &format!("01 {DATA}"));
        for _ in 0..4 {
            answer(&mut app, "");
        }
        assert!(!app.sensors.changing() && app.status.is_err());
        assert_eq!(app.settings.sensors[0].profile.id, 1);

        // Kopējo ID 0 lieto tikai tad, ja lietotājs to atzīmēja.
        let mut app = address_app(true);
        for _ in 0..3 {
            answer(&mut app, ""); // jaunais ID brīvs, pašreizējais nav zināms, rakstīšana
        }
        assert!(app.traffic.iter().any(|l| l.contains("TX  00 10 00 00 00 01 02 00 07")));
        answer(&mut app, &format!("07 {DATA}"));
        assert!(app.status.is_ok());
        assert_eq!(app.settings.sensors[0].profile.id, 7);

        // Cits saraksta sensors vēl ir pieslēgts, vai divi ar vienu ID runā reizē: neko neraksta.
        for other_answers in [true, false] {
            let mut app = App::with_settings(Settings::default(), &egui::Context::default());
            app.connection = Connection::Open;
            let key = app.add_sensor(&Profile::thm_v6());
            app.add_sensor(&Profile::thm_v6());
            let form = sensors::AddressForm {
                key, new_id: 7, register: 40000, function: 16, alone: true, show: false,
            };
            app.start_change(form);
            answer(&mut app, "");
            if other_answers {
                answer(&mut app, &format!("02 {DATA}"));
                assert!(app.status.as_ref().unwrap_err().contains("(ID 2)"), "{:?}", app.status);
            } else {
                answer(&mut app, "");
                while app.pending.is_none() {
                    app.sensors_tick(&egui::Context::default());
                }
                let response = vec![1, 3, 4, 0, 0xFF, 2, 0x31, 0, 0];
                app.handle(Event::Reply { response, elapsed: Duration::ZERO });
                assert!(app.status.as_ref().unwrap_err().contains("vairāki"), "{:?}", app.status);
            }
            assert!(!app.sensors.changing());
            assert!(!app.traffic.iter().any(|l| l.contains(" 10 00 00 00 01 ")));
        }
    }

    #[test]
    fn scan_finds_and_names_the_devices() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.connection = Connection::Open;
        app.import_profiles(&["profiles/M701.json".into()]);
        let m701 = app.settings.profiles.iter().find(|p| p.name == "M701").unwrap().clone();
        let thm = Profile { id: 4, ..Profile::thm_v6() };
        app.settings.profiles = vec![thm.clone(), m701];
        app.settings.sensors.clear();
        app.add_sensor(&thm);
        app.scan.range = Some((1, 12));
        let scan = |app: &mut App| {
            app.start_scan();
            app.sensors_tick(&egui::Context::default());
            while app.scan.running() {
                let frame = app.pending.as_ref().unwrap().frame.clone();
                let (id, count) = (frame[0], frame[5]);
                let values = |id: u8| modbus::with_crc([vec![id, 3, count * 2], vec![1; count as usize * 2]].concat());
                let refuse = modbus::with_crc(vec![id, 0x83, 2]);
                let response = match (id, count) {
                    (1, 7) | (4, 2) => values(id),
                    (1 | 4, _) => refuse,
                    (6, _) => refuse,                      // sveša ierīce
                    (8, _) => vec![8, 3, 4, 1, 1, 1, 9],   // divas reizē
                    (10, _) => frame[..5].to_vec(),        // adapteris atkārto pieprasījumu
                    (12, 7) => values(11),                 // 11 atbild par vēlu
                    _ => vec![],
                };
                app.handle(Event::Reply { response, elapsed: Duration::ZERO });
                app.sensors_tick(&egui::Context::default());
            }
        };
        scan(&mut app);
        let found: Vec<_> = app.scan.found.iter()
            .map(|f| (f.id, f.profile.as_ref().map_or("", |p| p.name.as_str()), f.damaged)).collect();
        assert_eq!(found, [(1, "M701", false), (4, "THM-V6", false), (6, "", false), (8, "", true), (11, "", false)]);
        assert!(!app.traffic.iter().any(|l| l.contains("TX  02 ")), "klusos ID nerāda");
        assert_eq!(app.stats.failed, 0);
        // Tikai lasa: neviena rakstīšanas komanda un nekas uz kopējo ID 0.
        assert!(app.traffic.iter().filter(|l| l.contains("  TX  ")).all(|l| !l.contains("TX  00") && l.contains(" 03 ")));
    }

    /// Trīs augšējās daļas: blakus platā logā, cita zem citas šaurā; katrai savs izmērs.
    #[test]
    fn sensor_tab_top_has_three_zoomed_parts() {
        for (width, beside) in [(1600.0, true), (950.0, true), (800.0, false)] {
            let settings = Settings { tab: Tab::Sensors, ..Default::default() };
            let mut app = App::with_settings(settings, &egui::Context::default());
            app.scan.shown = true;
            let builder = Harness::builder().with_size([width, 900.0]).with_accessibility_check(false);
            let mut w = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
            for _ in 0..4 {
                w.step();
            }
            let top = |w: &Harness<'static, App>, label: &str| w.get_all_by_label(label).last().unwrap().rect().top();
            let (scan, found) = (top(&w, "Kas ir pieslēgts?"), top(&w, "Atrastie ID"));
            assert_eq!((scan - found).abs() < 2.0, beside, "{width}");
            // Augšējās daļas zīmē pirms sensoru kartītēm; to pogas atrod pēc augstuma.
            let mut plus: Vec<_> = w.get_all_by_label("+").map(|n| n.rect()).collect();
            plus.sort_by(|a, b| (a.top().round(), a.left()).partial_cmp(&(b.top().round(), b.left())).unwrap());
            assert_eq!(plus.len(), 7, "{width}"); // pirmā ir kopējā, cilņu rindā
            let middle = plus[2].center();
            w.get_all_by_label("+").find(|n| n.rect().contains(middle)).unwrap().click();
            w.step();
            w.step();
            assert_eq!(w.state().settings.zoom, Zoom { scan: 110, ..Default::default() }, "{width}");
            // Arī palielinātas daļas ir vienādā augstumā un nepārklājas.
            w.state_mut().settings.zoom.scan = 150;
            for _ in 0..4 {
                w.step();
            }
            let rects = w.state().sensors.top_rects.clone();
            assert_eq!(rects.len(), 3);
            for pair in rects.windows(2) {
                assert!(!pair[0].shrink(1.0).intersects(pair[1].shrink(1.0)), "{width}: {rects:?}");
                assert!(!beside || (pair[0].height() - pair[1].height()).abs() < 1.0, "{width}: {rects:?}");
            }
        }
    }

    #[test]
    fn found_sensor_is_added_from_the_scan() {
        let mut w = sensor_window(); // ID 1 un 2 jau ir sarakstā
        w.state_mut().scan.range = Some((1, 3));
        assert_eq!(w.query_all_by_label("Atrastie ID").count(), 0);
        assert_eq!(w.state().sensors.top_rects.len(), 2);
        press(&mut w, "Meklēt ID");
        w.step();
        w.get_by_label("Atrastie ID");
        assert!(w.state().scan.running() && !w.state().can_send());
        // Meklēšana netraucē mainīt ID vai dzēst, un kartītē ir rakstīts, kāpēc nevar nolasīt.
        let reason = "Notiek ID meklēšana. Nolasīt varēs, kad tā beigsies vai to apturēsi.";
        assert!(w.query_all_by_label(reason).count() > 0);
        assert!(w.get_all_by_label("Dzēst").all(|n| !n.accesskit_node().is_disabled()));
        assert!(w.get_all_by_label("Nolasīt").all(|n| n.accesskit_node().is_disabled()));
        wait(&mut w, |app| !app.scan.running());
        w.step();
        assert_eq!(w.query_all_by_label(reason).count(), 0);
        assert_eq!(w.state().scan.found.len(), 3);
        w.step();
        assert_eq!(w.get_all_by_label("ir sarakstā").count(), 2);
        click(&mut w, "Pielikt");
        w.step();
        assert_eq!(w.state().settings.sensors[2].profile.id, 3);
        assert_eq!(w.get_all_by_label("ir sarakstā").count(), 3);
    }

    /// FLM dod tikai 8 vērtības reizē, tāpēc tam ir 11 profili, bet lietotājam tas ir viens sensors.
    #[test]
    fn device_with_many_profiles_is_one_sensor() {
        let settings = Settings { tab: Tab::Sensors, ..Default::default() };
        let mut w = window(settings);
        w.state_mut().import_profiles(&["profiles/FLM.json".into()]);
        let flm = |w: &Harness<'static, App>| w.state().settings.profiles.iter().find(|p| p.device == "FLM").unwrap().clone();
        click(&mut w, "Pievienot sensoru");
        w.step();
        assert_eq!(w.state().settings.profiles.len(), 2); // THM-V6 un viens FLM
        click(&mut w, "FLM");
        w.step();
        assert_eq!(w.state().settings.sensors.len(), 11);
        assert_eq!(w.get_all_by_label("Nolasīt").count(), 1);
        assert_eq!(w.query_all_by_label("Šādu ID sarakstā lieto arī cits sensors.").count(), 0);
        // Viena poga nolasa visas daļas, un vēsturē tā ir viena rinda.
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.stats.ok == 11);
        assert_eq!(w.state().sensors.log_len(), 1);
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.stats.ok == 22);
        assert_eq!(w.state().sensors.log_len(), 2);
        // "Lietot" vienai daļai neko nedubultē; otrreiz pievienots ir otrs sūknis.
        let profile = flm(&w);
        w.state_mut().show_sensor(&profile);
        assert_eq!(w.state().settings.sensors.len(), 11);
        w.state_mut().add_device(&profile);
        let second = w.state().settings.sensors[11].profile.clone();
        assert_eq!((second.id, second.device.as_str(), second.name.as_str()), (2, "FLM (2)", "FLM (2) Temperatures"));
        w.step();
        assert_eq!(w.get_all_by_label("Nolasīt").count(), 2);
        // Dzēš visu ierīci, ne tikai pirmo daļu.
        w.get_all_by_label("Dzēst").next().unwrap().click();
        w.step();
        w.step();
        click(&mut w, "Jā, dzēst");
        w.step();
        assert_eq!(w.state().settings.sensors.len(), 11);
        assert!(w.state().settings.sensors.iter().all(|s| s.profile.id == 2));
    }

    #[test]
    fn click_on_a_value_opens_its_chart() {
        use egui::accesskit::Role;
        let mut w = window(Settings { tab: Tab::Sensors, ..Default::default() });
        w.state_mut().import_profiles(&["profiles/M701.json".into()]);
        let m701 = w.state().settings.profiles.iter().find(|p| p.name == "M701").unwrap().clone();
        w.state_mut().add_sensor(&m701);
        w.step();
        let click_value = |w: &mut Harness<'static, App>| {
            w.get_by_role_and_label(Role::Button, "CO2").click();
            w.step();
            w.step();
        };
        press(&mut w, "Nolasīt");
        wait(&mut w, |app| app.stats.ok == 1);
        w.step();
        click_value(&mut w);
        w.get_by_label("Grafiks būs pēc nākamā nolasījuma.");
        press(&mut w, "Nolasīt");
        wait(&mut w, |app| app.stats.ok == 2);
        w.step();
        w.step();
        assert_eq!(w.query_all_by_label_contains("min ").count(), 1); // tikai šai vērtībai
        click_value(&mut w);
        assert_eq!(w.query_all_by_label_contains("min ").count(), 0);
    }

    fn drag(w: &mut Harness<'static, App>, from: egui::Pos2, by: egui::Vec2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let events = [egui::Event::PointerMoved(from), button(from, true), egui::Event::PointerMoved(from + by * 0.5),
            egui::Event::PointerMoved(from + by), button(from + by, false)];
        for event in events {
            w.event(event);
            w.step();
        }
        w.step();
    }

    #[test]
    fn sensor_windows_are_moved_resized_and_remembered() {
        let mut settings = Settings { tab: Tab::Sensors, ..Default::default() };
        let mut app = App::with_settings(settings, &egui::Context::default());
        for id in 1..=2 {
            app.add_sensor(&Profile { id, ..Profile::thm_v6() });
        }
        let open = |app| {
            let builder = Harness::builder().with_size([1600.0, 900.0]).with_accessibility_check(false);
            let mut w: Harness<'static, App> = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
            (0..4).for_each(|_| w.step());
            w
        };
        let mut w = open(app);
        let keys: Vec<String> = w.state().settings.sensors.iter().map(|s| format!("sensor {}", s.key)).collect();
        let tile = |w: &Harness<'static, App>, key: &str| w.state().tiles.screen_rect(key).unwrap();
        let (first, second) = (tile(&w, &keys[0]), tile(&w, &keys[1]));
        assert!(w.state().settings.layout.is_empty());
        // Pārvelk aiz tukšas vietas kartītes malā; otra paliek, kur bija.
        drag(&mut w, first.left_top() + egui::vec2(5.0, 60.0), egui::vec2(900.0, 40.0));
        let moved = tile(&w, &keys[0]);
        assert!((moved.min - first.min - egui::vec2(900.0, 40.0)).length() < 15.0, "{first} {moved}");
        assert!((moved.size() - first.size()).length() < 2.0, "{first} {moved}");
        assert!((tile(&w, &keys[1]).min - second.min).length() < 2.0);
        // Stūris maina izmēru.
        drag(&mut w, moved.right_bottom() - egui::vec2(5.0, 5.0), egui::vec2(130.0, 60.0));
        let grown = tile(&w, &keys[0]);
        assert!((grown.size() - moved.size() - egui::vec2(130.0, 60.0)).length() < 15.0, "{moved} {grown}");
        // Pogas kartītēs strādā kā iepriekš.
        assert_eq!(w.get_all_by_label("Nolasīt").count(), 2);
        // Pēc programmas aizvēršanas un atvēršanas viss ir savās vietās.
        let saved = serde_json::to_string(&w.state().settings).unwrap();
        settings = serde_json::from_str(&saved).unwrap();
        let mut w = open(App::with_settings(settings, &egui::Context::default()));
        assert!((tile(&w, &keys[0]).min - grown.min).length() < 1.0);
        assert!((tile(&w, &keys[0]).size() - grown.size()).length() < 1.0);
        // Jauna kartīte nenosedz pārējās.
        w.state_mut().add_sensor(&Profile { id: 3, ..Profile::thm_v6() });
        (0..4).for_each(|_| w.step());
        let new = format!("sensor {}", w.state().settings.sensors[2].key);
        for key in &keys {
            assert!(!tile(&w, key).shrink(1.0).intersects(tile(&w, &new)));
        }
        let name = keys[0].clone();
        w.state_mut().set_percent(&name, 80);
        click(&mut w, "Sakārtot logus");
        assert_eq!(w.state().percent(&name), 100);
        (0..4).for_each(|_| w.step());
        assert!(w.state().settings.layout.is_empty());
        assert!((tile(&w, &keys[0]).min - first.min).length() < 25.0);
    }

    #[test]
    fn profiles_are_dragged_up_and_down() {
        let mut w = profile_window();
        w.state_mut().import_profiles(&["profiles/M701.json".into(), "profiles/FLM.json".into()]);
        (0..3).for_each(|_| w.step());
        let names = |w: &Harness<'static, App>| -> Vec<String> {
            w.state().settings.profiles.iter().take(3).map(|p| p.name.clone()).collect()
        };
        assert_eq!(names(&w), ["THM-V6", "M701", "FLM"]);
        let rects = w.state().profile_rects.clone();
        // Sānis vilkšana neko nemaina; uz leju pāri diviem profiliem maina secību.
        let from = rects[0].left_center() + egui::vec2(5.0, 0.0);
        drag(&mut w, from, egui::vec2(300.0, 0.0));
        assert_eq!(names(&w), ["THM-V6", "M701", "FLM"]);
        drag(&mut w, from, egui::vec2(200.0, rects[2].center().y + 5.0 - from.y));
        assert_eq!(names(&w), ["M701", "FLM", "THM-V6"]);
        assert_eq!(w.state().profile_rects[0].left(), rects[0].left());
        let rects = w.state().profile_rects.clone();
        let from = rects[2].left_center() + egui::vec2(5.0, 0.0);
        drag(&mut w, from, egui::vec2(0.0, rects[1].center().y - 5.0 - from.y));
        assert_eq!(names(&w), ["M701", "THM-V6", "FLM"]);
        assert!(w.state().profile_drag.is_none());
    }

    #[test]
    fn all_sensor_windows_are_zoomed_together() {
        for moved in [false, true] {
            let mut app = App::with_settings(Settings { tab: Tab::Sensors, ..Default::default() }, &egui::Context::default());
            for id in 1..=3 {
                app.add_sensor(&Profile { id, ..Profile::thm_v6() });
            }
            let builder = Harness::builder().with_size([1600.0, 1000.0]).with_accessibility_check(false);
            let mut w: Harness<'static, App> = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
            (0..4).for_each(|_| w.step());
            let mut keys: Vec<String> = w.state().settings.sensors.iter().map(|s| format!("sensor {}", s.key)).collect();
            keys.extend(["sensors", "scan_title", "scripts"].map(String::from));
            let tiles = |w: &Harness<'static, App>| -> Vec<egui::Rect> {
                keys.iter().map(|key| w.state().tiles.screen_rect(key).unwrap()).collect()
            };
            if moved {
                let from = tiles(&w)[0].left_top() + egui::vec2(5.0, 60.0);
                drag(&mut w, from, egui::vec2(60.0, 90.0));
                (0..4).for_each(|_| w.step());
            }
            let before = tiles(&w);
            // Kopējās pogas ir cilņu rindā, tātad augstāk par visām citām.
            let press = |w: &mut Harness<'static, App>, label: &str, times: usize| {
                for _ in 0..times {
                    let all = w.get_all_by_label(label);
                    all.min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap().click();
                    (0..5).for_each(|_| w.step());
                }
            };
            press(&mut w, "−", 2);
            assert!(keys.iter().all(|key| w.state().percent(key) == 80));
            assert_eq!((w.state().settings.zoom.traffic, w.state().settings.zoom.history), (80, 80));
            let small = tiles(&w);
            for i in 0..3 {
                assert!(small[i].width() < before[i].width() * 0.9, "{moved} {} {}", small[i], before[i]);
                assert!(small[i].height() < before[i].height() * 0.95, "{moved} {} {}", small[i], before[i]);
            }
            press(&mut w, "+", 5);
            assert!(keys.iter().all(|key| w.state().percent(key) == 130));
            let large = tiles(&w);
            for rects in [&small, &large] {
                for (i, a) in rects.iter().enumerate() {
                    assert!(rects[i + 1..].iter().all(|b| !a.shrink(1.0).intersects(b.shrink(1.0))), "{moved} {rects:?}");
                }
            }
            press(&mut w, "−", 3);
            for (a, b) in tiles(&w).iter().zip(&before) {
                assert!((a.min - b.min).length() < 3.0 && (a.size() - b.size()).length() < 3.0, "{moved} {a} {b}");
            }
        }
    }

    /// Logi nekad nepārklājas, un teksts nepazūd, lai ko lietotājs ar tiem darītu.
    #[test]
    fn sensor_windows_push_each_other_and_keep_their_text() {
        let mut app = App::with_settings(Settings { tab: Tab::Sensors, ..Default::default() }, &egui::Context::default());
        app.import_profiles(&["profiles/M701.json".into()]);
        let m701 = app.settings.profiles.iter().find(|p| p.name == "M701").unwrap().clone();
        app.add_sensor(&Profile { id: 2, ..Profile::thm_v6() });
        app.add_sensor(&m701);
        app.add_sensor(&Profile { id: 3, ..Profile::thm_v6() });
        let builder = Harness::builder().with_size([1600.0, 1000.0]).with_accessibility_check(false);
        let mut w: Harness<'static, App> = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
        (0..4).for_each(|_| w.step());
        let mut keys = vec!["sensors".to_string(), "scan_title".into(), "scripts".into()];
        keys.extend(w.state().settings.sensors.iter().map(|s| format!("sensor {}", s.key)));
        let tile = |w: &Harness<'static, App>, key: &str| w.state().tiles.screen_rect(key).unwrap();
        let check = |w: &Harness<'static, App>, keys: &[String]| {
            for (i, a) in keys.iter().enumerate() {
                for b in &keys[i + 1..] {
                    let (r, q) = (tile(w, a), tile(w, b));
                    assert!(!r.shrink(1.0).intersects(q.shrink(1.0)), "{a} {r} / {b} {q}");
                }
            }
        };
        check(&w, &keys);
        // Uzvelk vienu kartīti otrai virsū: otra pabīdās.
        let (first, second) = (tile(&w, &keys[3]), tile(&w, &keys[4]));
        drag(&mut w, first.left_top() + egui::vec2(5.0, 60.0), second.min - first.min + egui::vec2(40.0, 20.0));
        (0..4).for_each(|_| w.step());
        check(&w, &keys);
        assert!((tile(&w, &keys[3]).min - second.min).length() < 60.0);
        // Ļoti mazā logā burti sarūk līdz 80 %, un pogas joprojām ir logā.
        let small = tile(&w, &keys[3]);
        drag(&mut w, small.right_bottom() - egui::vec2(5.0, 5.0), egui::vec2(-300.0, -300.0));
        (0..8).for_each(|_| w.step());
        check(&w, &keys);
        let small = tile(&w, &keys[3]);
        assert_eq!(w.state().percent(&keys[3]), 80);
        let inside = |w: &Harness<'static, App>, label: &str| {
            let found = w.get_all_by_label(label).filter(|n| small.expand(1.0).contains_rect(n.rect())).count();
            assert_eq!(found, 1, "{label} {small}");
        };
        ["Nolasīt", "Mainīt adresi...", "Dzēst", "80 %"].iter().for_each(|label| inside(&w, label));
        // Lietotājs palielina burtus: izaug logs, nevis pazūd teksts.
        w.state_mut().set_percent(&keys[3].clone(), 150);
        (0..8).for_each(|_| w.step());
        check(&w, &keys);
        assert!(tile(&w, &keys[3]).height() > small.height());
        assert_eq!(w.state().percent(&keys[3]), 150);
        // Izstiepjot sarukušu logu, burti atkal ir 100 %.
        w.state_mut().set_percent(&keys[3].clone(), 80);
        (0..4).for_each(|_| w.step());
        let small = tile(&w, &keys[3]);
        drag(&mut w, small.right_bottom() - egui::vec2(5.0, 5.0), egui::vec2(200.0, 300.0));
        (0..8).for_each(|_| w.step());
        assert_eq!(w.state().percent(&keys[3]), 100);
        check(&w, &keys);
        // "Atrastie ID" atveras blakus meklēšanai, arī ja iepriekš tie bija lapas apakšā.
        w.state_mut().scan.shown = true;
        (0..6).for_each(|_| w.step());
        keys.push("scan_found".into());
        check(&w, &keys);
        let (scan, found) = (tile(&w, "scan_title"), tile(&w, "scan_found"));
        assert!((scan.top() - found.top()).abs() < 2.0, "{scan} {found}");
        assert!(found.left() - scan.right() < 12.0, "{scan} {found}");
    }

    #[test]
    fn silent_device_is_asked_once_per_round() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.connection = Connection::Open;
        app.settings.sensor_interval = 0.01;
        app.import_profiles(&["profiles/FLM.json".into()]);
        let flm = app.settings.profiles.iter().find(|p| p.device == "FLM").unwrap().clone();
        app.add_device(&flm);
        app.add_sensor(&Profile { id: 2, ..Profile::thm_v6() });
        app.start_monitor();
        let mut asked = Vec::new();
        while asked.len() < 9 {
            app.sensors_tick(&egui::Context::default());
            let Some(id) = app.pending.as_ref().map(|p| p.frame[0]) else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            asked.push(id);
            let good = modbus::raw_request("02 03 04 00 DF 02 31").unwrap();
            let response = if id == 2 { good } else { vec![] };
            app.handle(Event::Reply { response, elapsed: Duration::ZERO });
        }
        assert_eq!(asked, [1, 2, 1, 2, 1, 2, 2, 2, 2]);
    }

    /// Kopējo ID 0 dzird visi: kamēr atbild kaut viens cits saraksta sensors, adresi neraksta.
    #[test]
    fn address_is_not_broadcast_while_others_answer() {
        for (connected, writes) in
            [(&[1, 2, 3][..], false), (&[2, 3], false), (&[1, 2], false), (&[2], true)]
        {
            let mut app = App::with_settings(Settings::default(), &egui::Context::default());
            app.connection = Connection::Open;
            let keys: Vec<u32> = (0..3).map(|_| app.add_sensor(&Profile::thm_v6())).collect();
            app.start_monitor(); // nolasīšana paliek ieslēgta, kā lietotājam
            app.start_change(sensors::AddressForm {
                key: keys[1], new_id: 4, register: 40000, function: 16, alone: true, show: false,
            });
            let mut now = connected.to_vec();
            while app.sensors.changing() {
                app.sensors_tick(&egui::Context::default());
                let Some(frame) = app.pending.as_ref().map(|p| p.frame.clone()) else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                if frame[0] == 0 {
                    now = vec![4; now.len()];
                }
                let known = now.contains(&frame[0]);
                let reply = modbus::with_crc(vec![frame[0], 3, 4, 0, 0xDF, 2, 0x31]);
                let response = if known { reply } else { vec![] };
                app.handle(Event::Reply { response, elapsed: Duration::ZERO });
            }
            let wrote = app.traffic.iter().any(|l| l.contains("TX  00 10 "));
            assert_eq!((wrote, app.status.is_ok()), (writes, writes), "{connected:?} {:?}", app.status);
        }
    }

    /// R4DCB08 adreses maiņa, kamēr citus nolasījumus turpina; rezultāts paliek kartītē.
    #[test]
    fn r4dcb08_address_changes_while_monitoring() {
        // Ar ķeksi "pieslēgts tikai šis" arī jāizdodas, lai gan uz kopējo ID 0 modulis neatbild.
        let cases = [(true, false, "Adrese nomainīta: 1 -> 4."), (true, true, "Adrese nomainīta: 1 -> 4."), (false, false, "Komanda nosūtīta, bet")];
        for (works, alone, result) in cases {
            let mut app = App::with_settings(Settings { tab: Tab::Sensors, ..Default::default() }, &egui::Context::default());
            app.settings.port.name = "COM7".into();
            app.settings.sensor_interval = 0.1;
            app.import_profiles(&["profiles/R4DCB08.json".into()]);
            let profile = app.settings.profiles.last().unwrap().clone();
            let key = app.add_sensor(&profile);
            app.connection = Connection::Open;
            app.start_monitor();
            app.start_change(sensors::AddressForm { key, new_id: 4, register: 254, function: 6, alone, show: false });
            let (ctx, mut id, mut read_after) = (egui::Context::default(), 1, 0);
            let end = Instant::now() + Duration::from_secs(10);
            while read_after < 3 {
                assert!(Instant::now() < end, "{:?}", app.status);
                app.sensors_tick(&ctx);
                let Some(request) = &app.pending else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let (f, monitor) = (request.frame.clone(), matches!(request.source, Source::Monitor(_)));
                read_after += u32::from(monitor && !app.sensors.changing());
                let mut response = vec![];
                if f[0] == id && f[1] == 3 {
                    response = modbus::with_crc([vec![id, 3, 16], [1, 4].repeat(8)].concat());
                } else if f[0] == id {
                    assert_eq!(modbus::hex(&f), "01 06 00 FE 00 04 E9 F9");
                    response = f;
                    id = if works { 4 } else { 1 };
                }
                app.handle(Event::Reply { response, elapsed: Duration::ZERO });
            }
            assert_eq!(app.settings.sensors[0].profile.id, id);
            let builder = Harness::builder().with_size([1300.0, 1000.0]).with_accessibility_check(false);
            app.connection = Connection::Closed;
            let mut w: Harness<'static, App> = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
            w.step();
            assert!(w.query_all_by_label_contains(result).count() == 1, "{result}");
        }
    }

    #[test]
    fn script_reads_decides_and_sends() {
        use sensors::{Script, Step};
        let mut w = sensor_window();
        let is = |limit: f64| Step::If { sensor: 1, value: 0, above: true, limit };
        let say = |text: &str| Step::Message { text: text.into() };
        let frame = modbus::raw_request("02 06 00 09 00 05").unwrap();
        let steps = vec![
            Step::Read { sensor: 2 },
            is(20.0),
            say("silti"),
            is(30.0),
            say("karsti"),
            Step::Wait { seconds: 0.1 },
            Step::Send { name: "Relejs".into(), frame },
            say("beigas"),
        ];
        w.state_mut().settings.scripts = vec![Script { name: "Tests".into(), repeat: false, steps }];
        w.step();
        let saved = eframe_round_trip(&w.state().settings);
        assert_eq!(saved.scripts[0].steps, w.state().settings.scripts[0].steps);
        press(&mut w, "Palaist");
        assert!(!w.state().sensors.scripting()); // komanda var mainīt ierīci, tāpēc vispirms prasa
        press(&mut w, "Jā, palaist");
        assert!(w.state().sensors.scripting() && !w.state().can_send());
        wait(&mut w, |app| !app.sensors.scripting());
        let log = w.state().sensors.script_text();
        assert!(log.contains("THM-V6 (2): 22.3 °C   56.1 %"), "{log}");
        assert!(log.contains("silti") && log.contains("beigas") && log.contains("Relejs"), "{log}");
        assert!(!log.contains("karsti"), "{log}");
        assert!(w.state().traffic.iter().any(|l| l.contains("TX  02 06 00 09 00 05")));
    }

    #[test]
    fn script_without_an_answer_does_not_act() {
        use sensors::{Script, Step};
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        app.connection = Connection::Open;
        let sensor = app.add_sensor(&Profile::thm_v6());
        let frame = modbus::raw_request("02 06 00 09 00 05").unwrap();
        let steps = vec![
            Step::If { sensor, value: 0, above: false, limit: 30.0 },
            Step::Send { name: "Sildītājs".into(), frame: frame.clone() },
            Step::Send { name: "Otrs".into(), frame },
            Step::Message { text: "nedrīkst".into() },
        ];
        app.start_script(Script { name: "x".into(), repeat: true, steps });
        answer(&mut app, ""); // sensors klusē: nosacījums nav izpildīts
        answer(&mut app, ""); // neizdevusies komanda aptur scenāriju
        assert!(!app.sensors.scripting() && app.status.is_err());
        let log = app.sensors.script_text();
        assert!(!log.contains("Sildītājs") && !log.contains("nedrīkst"), "{log}");
        assert_eq!(app.traffic.iter().filter(|l| l.contains("TX  02 06")).count(), 1);
    }

    #[test]
    fn line_data_shows_where_the_command_came_from() {
        let mut w = sensor_window();
        w.get_all_by_label("Nolasīt").next().unwrap().click();
        w.step();
        wait(&mut w, |app| app.sensors.log_len() == 1);
        let steps = vec![sensors::Step::Read { sensor: 1 }];
        w.state_mut().start_script(sensors::Script { steps, ..Default::default() });
        wait(&mut w, |app| !app.sensors.scripting());
        for source in [Source::Panel, Source::Builder] {
            let count = w.state().traffic.len() + 2;
            w.state_mut().queued = Some((modbus::read_request(2, 3, 2, 2), source));
            wait(&mut w, |app| app.traffic.len() == count);
        }
        let lines: Vec<String> = w.state().traffic.iter().map(|l| l.chars().skip(14).take(21).collect()).collect();
        let expected = ["Sensori        ", "Scenārijs      ", "Lasīt / rakstīt", "Konstruktors   "];
        for (pair, name) in lines.chunks(2).zip(expected) {
            assert_eq!(pair, [format!("{name}  TX  "), format!("{name}  RX  ")]);
        }
    }

    #[test]
    fn about_shows_the_developer_and_terms() {
        let mut w = window(Settings::default());
        click(&mut w, "Par programmu");
        w.get_by_label("Auzzii");
        w.get_by_label(about::EMAIL);
        w.get_by_label("Lietošanas nosacījumi");
        assert!(w.state().logo.is_some());
        click(&mut w, "Kopēt");
        assert!(w.state().status.as_ref().is_ok_and(|s| s.contains(about::EMAIL)));
    }

    #[test]
    fn lower_windows_are_zoomed_separately() {
        let mut w = window(Settings::default());
        click(&mut w, "Nolasīt");
        wait(&mut w, |app| app.reading.is_some());
        let height = |w: &Harness<'static, App>| {
            let line = w.state().traffic[0].clone();
            w.get_by_label(&line).rect().height()
        };
        let before = height(&w);
        // No kreisās: līnijas dati, rezultāti, vēsture.
        let order = |w: &Harness<'static, App>, label: &str| {
            let mut x: Vec<f32> = w.get_all_by_label(label).map(|n| n.rect().left()).collect();
            x.sort_by(f32::total_cmp);
            x
        };
        let tap = |w: &mut Harness<'static, App>, label: &str, n: usize| {
            let x = order(w, label)[n];
            w.get_all_by_label(label).find(|node| node.rect().left() == x).unwrap().click();
            w.step();
            w.step();
        };
        assert_eq!(order(&w, "100 %").len(), 3);
        for _ in 0..7 {
            tap(&mut w, "−", 0);
        }
        tap(&mut w, "+", 1);
        tap(&mut w, "−", 2);
        assert_eq!(w.state().settings.zoom, Zoom { traffic: 50, results: 110, history: 90, ..Default::default() });
        assert!(height(&w) < before * 0.7, "{} {before}", height(&w));
        w.step();
        // Dubultklikšķis uz procentiem atgriež 100 %; viens klikšķis neko nemaina.
        tap(&mut w, "50 %", 0);
        assert_eq!(w.state().settings.zoom.traffic, 50);
        let pos = w.get_by_label("50 %").rect().center();
        w.input_mut().events.push(egui::Event::PointerMoved(pos));
        for pressed in [true, false, true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
            w.input_mut().events.push(egui::Event::PointerButton { pos, button, pressed, modifiers });
        }
        for _ in 0..3 {
            w.step();
        }
        assert_eq!(w.state().settings.zoom, Zoom { traffic: 100, results: 110, history: 90, ..Default::default() });
        assert_eq!(height(&w), before);
    }

    #[test]
    fn address_button_needs_a_way_to_change_it() {
        let mut settings = Settings { tab: Tab::Sensors, ..Default::default() };
        // Iepriekšējās versijas sensori: vienam ir adreses komanda, otram nav.
        let mut thm = Profile { address_register: None, address_function: 0, ..Profile::thm_v6() };
        for key in 1..=2 {
            settings.sensors.push(sensors::Sensor { key, active: true, profile: thm.clone() });
            thm.commands.clear();
            thm.id = 2;
        }
        let mut w = window(eframe_round_trip(&settings));
        assert_eq!(w.get_all_by_label("Mainīt adresi...").count(), 1);
        // Pēc labošanas profilā un "Lietot" poga parādās arī esošam sensoram.
        thm.address_register = Some(40000);
        thm.address_function = 6;
        w.state_mut().show_sensor(&thm);
        w.step();
        assert_eq!(w.state().settings.sensors.len(), 2);
        assert_eq!(w.get_all_by_label("Mainīt adresi...").count(), 2);
    }

    /// Vidēja platuma logā līnijas datu daļa ir šaura; virsraksts un pogas nedrīkst pārklāties.
    #[test]
    fn lower_window_headers_do_not_overlap() {
        for width in [720.0, 800.0, 900.0, 1040.0] {
            let app = App::with_settings(Settings::default(), &egui::Context::default());
            let builder = Harness::builder().with_size([width, 720.0]).with_accessibility_check(false);
            let mut w = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
            for _ in 0..4 {
                w.step();
            }
            let mut parts = Vec::new();
            for label in ["Līnijas dati", "Vēsture", "Notīrīt", "Kopēt", "−", "100 %", "+"] {
                parts.extend(w.get_all_by_label(label).map(|n| (label, n.rect().shrink(1.0))));
            }
            for (i, (a, rect)) in parts.iter().enumerate() {
                for (b, other) in &parts[i + 1..] {
                    assert!(!rect.intersects(*other), "{width}: {a} {rect:?} / {b} {other:?}");
                }
            }
        }
    }

    #[test]
    fn several_coils_are_switched_in_the_builder() {
        let mut settings = builder(&["02 0F 00 05 00 03 01 05", "02 0F 00 05 00 03 01 FD"]);
        settings.draft = settings.draft_from(&settings.saved[0]);
        let draft = &settings.draft;
        assert_eq!((draft.function, draft.register, draft.values.as_str()), (15, 40005, "1 0 1"));
        // Liekie biti baita galā: lai nemainītu komandu, tā paliek HEX kodā.
        assert_eq!(settings.draft_from(&settings.saved[1]).function, 0);
        let mut w = window(settings);
        click(&mut w, "40006");
        assert_eq!(w.state().settings.draft.values, "1 1 1");
        click(&mut w, "Izslēgt visas");
        assert_eq!(w.state().settings.draft.values, "0 0 0");
        click(&mut w, "Ieslēgt visas");
        click(&mut w, "40007");
        w.get_all_by_label("Sūtīt").next().unwrap().click();
        wait(&mut w, |app| app.exchange.is_some());
        assert!(w.state().traffic[0].contains("02 0F 00 05 00 03 01 03"));
        assert_eq!(w.state().stats.ok, 1);
        // Skaita maiņa patur jau izvēlēto; no citas funkcijas nederīgs teksts nepaliek.
        w.state_mut().settings.draft.resize_coils(5);
        assert_eq!(w.state().settings.draft.values, "1 1 0 0 0");
        w.state_mut().settings.draft.values = "223 -5".into();
        w.step();
        w.step();
        assert_eq!(w.state().settings.draft.values, "0");
    }

    #[test]
    fn window_icon_is_readable() {
        let icon = icon();
        assert_eq!((icon.width, icon.height, icon.rgba.len()), (256, 256, 256 * 256 * 4));
    }

    #[test]
    fn frame_blocks_open_a_small_editor() {
        let mut w = window(builder(&[]));
        // Mazais logs parādās kadru vēlāk, tāpēc zīmē vairāk nekā `click`.
        let tap = |w: &mut Harness<'static, App>, label: &str| {
            click(w, label);
            for _ in 0..4 {
                w.step();
            }
        };
        // Funkciju maina mazajā logā; ārpus tā nospiežot, logs aizveras.
        tap(&mut w, "Funkcija 03");
        assert!(w.state().block_edit.is_some());
        tap(&mut w, "06 Rakstīt reģistru");
        assert_eq!(w.state().settings.draft.function, 6);
        w.get_by_label("Funkcija 06");
        w.get_by_label("Koda konstruktors").click();
        for _ in 0..3 {
            w.step();
        }
        assert!(w.state().block_edit.is_none());

        tap(&mut w, "Vērtība 00 00");
        tap(&mut w, "Aizvērt");
        assert!(w.state().block_edit.is_none());
        tap(&mut w, "Funkcija 06");
        tap(&mut w, "03 Lasīt holding reģistrus");
        tap(&mut w, "Aizvērt");

        // Saraksts mazajā logā to neaizver, un izvēlētais skaitlis nonāk komandā.
        tap(&mut w, "Ierīce 02");
        w.get_all_by_label("Izvēlēties no saraksta").last().unwrap().click();
        for _ in 0..3 {
            w.step();
        }
        assert!(w.state().block_edit.is_some());
        tap(&mut w, "3");
        assert_eq!(w.state().settings.draft.id, 3);
        assert!(w.state().block_edit.is_some());
        w.get_all_by_label("Sūtīt").last().unwrap().click();
        wait(&mut w, |app| app.exchange.is_some());
        assert!(w.state().traffic[0].contains("TX  03 03 00 02 00 02"));

        // Nosūtītās komandas klucītis to ieliek atpakaļ konstruktorā.
        tap(&mut w, "Aizvērt");
        w.state_mut().settings.draft.id = 9;
        w.step();
        tap(&mut w, "Ierīce 03");
        assert_eq!(w.state().settings.draft.id, 3);
        assert!(w.state().block_edit.is_some());
        // Kontrolsummu labot nevar.
        assert!(w.query_by_label_contains("CRC ").is_none());
        w.state_mut().settings.tab = Tab::Profiles;
        w.step();
        assert!(w.state().block_edit.is_none());
    }

    #[test]
    fn history_is_copied_and_saved() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        let row = |note: &str, unit: &str| Row {
            scale: 0.1,
            note: note.into(),
            unit: unit.into(),
            ..Default::default()
        };
        app.settings.rows = vec![row("Temperatūra", "°C"), row("Mitrums", "%")];
        assert!(app.history_for_excel().is_empty());
        for (time, low) in [("2026-12-25 18:05:18", 0xFF), ("2026-12-25 18:05:19", 0x06)] {
            app.remember(Reading {
                time: time.into(),
                id: 2,
                function: 3,
                first_register: 40002,
                count: 2,
                data: vec![(low == 6) as u8, low, 3, 0x19],
                from_panel: true,
            });
        }
        let excel = "Laiks\tTemperatūra, °C\tMitrums, %\r\n\
            2026-12-25 18:05:19\t26,2\t79,3\r\n2026-12-25 18:05:18\t25,5\t79,3\r\n";
        assert_eq!(app.history_for_excel(), excel);

        let path = std::env::temp_dir().join(format!("cuk-cuk-history-{}.txt", std::process::id()));
        app.save_text(&app.history_for_file(), &path);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let lines = "\u{FEFF}Laiks                 Temperatūra, °C   Mitrums, %\r\n\
            2026-12-25 18:05:19   26.2              79.3\r\n\
            2026-12-25 18:05:18   25.5              79.3\r\n";
        assert_eq!(text, lines);
        assert!(app.status.as_ref().unwrap().contains("cuk-cuk-history"));
        app.save_text("x", &std::env::temp_dir().join("no-such-folder-cuk/x.txt"));
        assert!(app.status.is_err());
    }

    #[test]
    fn history_does_not_grow_forever() {
        let mut app = App::with_settings(Settings::default(), &egui::Context::default());
        for n in 0..MAX_HISTORY as u32 + 5 {
            app.remember(Reading {
                time: String::new(),
                id: 1,
                function: 3,
                first_register: n,
                count: 1,
                data: vec![0, 0],
                from_panel: true,
            });
        }
        assert_eq!(app.history.len(), MAX_HISTORY);
        assert_eq!(app.history[0].first_register, 5); // izmet vecākos
    }

    #[test]
    fn new_user_starts_in_english_and_dark() {
        let app = App::with_settings(Settings::first_run(), &egui::Context::default());
        let builder = Harness::builder().with_size([1100.0, 900.0]).with_accessibility_check(false);
        let mut w: Harness<'static, App> = builder.build_ui_state(|ui, app: &mut App| app.show(ui), app);
        w.step();
        assert!(w.ctx.global_style().visuals.dark_mode);
        w.get_by_label("Read / write");
        assert_eq!(w.state().settings.profiles[0].rows[0].note, "Temperature");
    }

    #[test]
    fn theme_button_switches_the_colours() {
        let mut w = window(Settings::default());
        let pick = |w: &mut Harness<'static, App>, from: &str, to: &str| {
            w.get_by_value(from).click();
            w.step();
            w.step();
            click(w, to);
        };
        pick(&mut w, "Gaišs", "Tumšs");
        w.step();
        assert!(w.state().settings.dark && w.ctx.global_style().visuals.dark_mode);
        pick(&mut w, "Tumšs", "Gaišs");
        w.step();
        assert!(!w.state().settings.dark && !w.ctx.global_style().visuals.dark_mode);

        // Savs izskats sākas no pašreizējā, atver krāsu logu un saglabājas.
        pick(&mut w, "Gaišs", "Savs...");
        w.step(); // pirmajā kadrā logs vēl tikai mēra savu izmēru
        w.get_by_label("Savas krāsas");
        assert!(w.state().settings.custom && !w.ctx.global_style().visuals.dark_mode);
        let mut colors = w.state().settings.colors.unwrap();
        (colors.text, colors.window) = ([255, 230, 0], [10, 40, 160]);
        w.state_mut().settings.colors = Some(colors);
        w.step();
        w.step();
        let visuals = &w.ctx.global_style().visuals;
        assert!(visuals.dark_mode && visuals.window_fill == egui::Color32::from_rgb(10, 40, 160));
        let text = serde_json::to_string(&w.state().settings).unwrap();
        let loaded: Settings = serde_json::from_str(&text).unwrap();
        assert!(loaded.custom && loaded.colors == Some(colors));
    }

    #[test]
    fn language_can_be_changed_in_the_window() {
        let mut w = window(Settings::default());
        w.get_by_value("Latviešu").click();
        w.step();
        w.step();
        click(&mut w, "Deutsch");
        assert_eq!(w.state().settings.language, "de");
        assert_eq!(w.state().status, Ok("Sprache geändert.".into()));
        click(&mut w, "Auslesen");
        wait(&mut w, |app| app.reading.is_some());
        assert_eq!(w.get_all_by_label("223").count(), 3);
        assert!(w.state().status.as_ref().unwrap().ends_with("ms gelesen."));
        click(&mut w, "Baukasten");
        w.get_by_label("Gerät 2: Holding-Register lesen: 2, ab Adresse 2.");
    }

    #[test]
    fn missing_language_file_falls_back_to_english() {
        let settings = Settings { language: "xx".into(), ..Default::default() };
        let app = App::with_settings(settings, &egui::Context::default());
        assert_eq!(app.status, Ok("Choose a port and press \"Connect\".".into()));
        assert_eq!(app.settings.language, "xx"); // fails var atgriezties
    }

    #[test]
    fn builder_sends_and_saves() {
        let mut w = window(Settings::default());
        click(&mut w, "Konstruktors");
        click(&mut w, "Saglabāt sarakstā");
        let command = &w.state().settings.saved[0];
        assert_eq!(command.name, "Komanda 1");
        assert_eq!(modbus::hex(&command.frame), "02 03 00 02 00 02 65 F8");
        click(&mut w, "Dzēst");
        assert!(w.state().settings.saved.is_empty());
        click(&mut w, "Sūtīt");
        wait(&mut w, |app| app.exchange.is_some());
        w.get_by_label("00 DF 02 31");
        w.get_by_label("Atbilde ir pareiza.");
    }

    #[test]
    fn list_with_writes_asks_first_and_runs_in_order() {
        let codes = ["02 06 00 02 00 07", "02 06 00 02 00 08", "02 03 00 02 00 01"];
        let mut w = window(builder(&codes));
        click(&mut w, "Sūtīt visas pēc kārtas");
        assert!(w.state().sequence.is_none() && w.state().traffic.is_empty());
        click(&mut w, "Atcelt");
        assert!(w.state().sequence.is_none() && w.state().traffic.is_empty());

        click(&mut w, "Sūtīt visas pēc kārtas");
        click(&mut w, "Jā, sūtīt");
        wait(&mut w, |app| app.sequence.is_none());
        assert_eq!(w.state().status, Ok("Saraksts izpildīts, komandas: 3.".into()));
        // Pēdējā lasīšana redz otrās rakstīšanas vērtību.
        assert!(w.state().traffic.back().unwrap().contains("02 03 02 00 08"));
        assert_eq!(w.state().traffic.len(), 6);
    }

    #[test]
    fn list_stops_at_the_first_error() {
        let codes = ["02 03 00 02 00 01", "02 03 FF FF 00 02", "02 03 00 02 00 01"];
        let mut w = window(builder(&codes));
        click(&mut w, "Sūtīt visas pēc kārtas"); // tikai lasīšana, tāpēc nejautā
        wait(&mut w, |app| app.stats.failed == 1);
        assert!(w.state().sequence.is_none());
        assert!(w.state().status.as_ref().unwrap_err().contains("pie 2. komandas"));
        assert_eq!(w.state().traffic.len(), 4);
    }

    #[test]
    fn list_can_be_stopped() {
        let settings = Settings { pause_ms: 60000, ..builder(&["02 03 00 02 00 01"; 2]) };
        let mut w = window(settings);
        click(&mut w, "Sūtīt visas pēc kārtas");
        wait(&mut w, |app| app.stats.ok == 1);
        click(&mut w, "Apturēt");
        assert!(w.state().sequence.is_none());
        assert_eq!(w.state().traffic.len(), 2);
    }

    #[test]
    fn list_takes_priority_over_polling() {
        let mut w = window(Settings { interval: 0.1, ..builder(&["02 04 00 02 00 01"; 3]) });
        w.state_mut().polling = true;
        wait(&mut w, |app| app.stats.ok >= 2);
        wait(&mut w, |app| app.can_send());
        click(&mut w, "Sūtīt visas pēc kārtas");
        wait(&mut w, |app| app.sequence.is_none());
        assert_eq!(w.state().status, Ok("Saraksts izpildīts, komandas: 3.".into()));
        let after = w.state().stats.ok;
        wait(&mut w, |app| app.stats.ok > after); // atkārtotā lasīšana turpinās
    }

    #[test]
    fn default_settings_give_the_simply_modbus_request() {
        let frame = Settings::default().read_frame().unwrap();
        assert_eq!(modbus::hex(&frame), "02 03 00 02 00 02 65 F8");
    }

    #[test]
    fn invalid_settings_are_refused() {
        let below = Settings { first_register: 39999, ..Default::default() };
        assert!(below.read_frame().is_err());
        let past_end = Settings { first_register: 65535, offset: 0, ..Default::default() };
        assert!(past_end.read_frame().is_err());
        let many = Settings { count: 126, ..Default::default() };
        assert!(many.read_frame().is_err());
        let coil = Settings { write_function: 5, write_values: "2".into(), ..Default::default() };
        assert!(coil.write_frame().is_err());
    }

    #[test]
    fn write_frames_follow_the_settings() {
        // Īsts kadrs no Simply Modbus Master Write ekrānattēla.
        let mut s = Settings::default();
        assert_eq!(modbus::hex(&s.write_frame().unwrap()), "02 06 00 02 00 00 28 39");

        // 16 biti: der viss no -32768 līdz 65535, bet ne daļskaitlis.
        let words = |s: &Settings| modbus::hex(&s.write_frame().unwrap()[4..]);
        for (value, bytes) in [("-5", "FF FB"), ("65535", "FF FF"), ("0x00DF", "00 DF")] {
            s.write_values = value.into();
            assert!(words(&s).starts_with(bytes), "{value}");
        }
        for value in ["65536", "-32769", "12.5"] {
            s.write_values = value.into();
            assert!(s.write_frame().is_err(), "{value}");
        }

        s.write_values = "12.5".into();
        s.set_write_size(WriteSize::Bits32);
        assert_eq!(s.write_frame().unwrap()[..11], [2, 16, 0, 2, 0, 2, 4, 0x41, 0x48, 0, 0]);
        for (value, bytes) in [
            ("12", "00 02 04 00 00 00 0C"),
            ("12.0", "00 02 04 41 40 00 00"),
            ("12,0", "00 02 04 41 40 00 00"),
            ("-5", "00 02 04 FF FF FF FB"),
            ("4294967295", "00 02 04 FF FF FF FF"),
            ("1.5 -2", "00 04 08 3F C0 00 00 C0 00 00 00"),
        ] {
            s.write_values = value.into();
            assert!(words(&s).starts_with(bytes), "{value}");
        }
        s.set_write_size(WriteSize::Coil);
        assert_eq!(s.write_frame().unwrap()[..6], [2, 5, 0, 2, 0, 0]);
        // Vairākas izejas: funkcija 15; pārejot uz reģistriem, vairākām vērtībām vajag 16.
        for text in ["1 0 1 1", "1011"] {
            s.write_values = text.into();
            s.fit_coil_function();
            assert_eq!(s.write_frame().unwrap()[..8], [2, 15, 0, 2, 0, 4, 1, 0b1101]);
        }
        for text in ["1 2", "", "1 0 -1"] {
            s.write_values = text.into();
            assert!(s.write_frame().is_err(), "{text}");
        }
        s.write_values = "1".into();
        s.fit_coil_function();
        assert_eq!(s.write_frame().unwrap()[..8], [2, 15, 0, 2, 0, 1, 1, 1]);
        s.write_values = "1".repeat(1969);
        assert!(s.write_frame().is_err());
        s.write_values = "1 0".into();
        s.set_write_size(WriteSize::Bits16);
        assert_eq!(s.write_function, 16);
        s.set_write_size(WriteSize::Coil);
        assert_eq!(s.write_function, 15);
        s.write_values = "0".into();
        s.set_write_size(WriteSize::Coil);
        s.set_write_size(WriteSize::Bits16);
        assert_eq!(s.write_function, 6);
        s.write_values = "  ".into();
        assert!(s.write_frame().is_err());
    }
}
