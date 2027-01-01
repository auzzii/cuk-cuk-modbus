//! Cilne "Profili": sensoru iestatījumi, ko var izveidot, labot, saglabāt un nodot failā.

use crate::controls::{amount, format_arrows, number, scale};
use crate::lang::t;
use crate::modbus::{self, Format};
use crate::scan::request;
use crate::theme::{self, card, field, palette};
use crate::window::{BAUDS, MODES, choice, parities};
use crate::{App, Connection, Row, SavedCommand, Settings, Tab, tf};
use eframe::egui::{self, Button, Grid, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Pēc šī teksta failā pazīst, ka tas ir profils.
const FILE_TYPE: &str = "cuk-cuk-modbus-profile";
const MAX_FILE: u64 = 1_000_000;

/// Viss, kas jāzina par vienu sensoru. COM porta nosaukuma te nav: tas katram datoram ir cits.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// Ja ierīcei ir vairāki profili (dažas dod tikai dažus reģistrus reizē), tiem te ir
    /// viens nosaukums, un tie lieto vienu ID. Parasti tukšs.
    pub device: String,
    pub notes: String,
    pub ascii: bool,
    pub baud: u32,
    pub data_bits: u8,
    pub parity: char,
    pub stop_bits: u8,
    pub id: u8,
    pub function: u8,
    pub first_register: u32,
    pub offset: u32,
    pub count: u16,
    pub timeout: f64,
    pub interval: f64,
    pub high_byte_first: bool,
    pub high_word_first: bool,
    pub rows: Vec<Row>,
    pub commands: Vec<ProfileCommand>,
    /// Reģistrs, kurā sensors glabā savu ID. `None`: ar komandu ID nomainīt nevar.
    #[serde(default)]
    pub address_register: Option<u32>,
    /// Ar ko to raksta: 6 vai 16. 0 ir tikai vecos failos, kur tas nav norādīts.
    #[serde(default)]
    pub address_function: u8,
    /// Reģistru grupas ierīcei, kas visu nedod vienā reizē. Ja tās ir, tad `function`,
    /// `first_register`, `count` un `rows` augstāk ir tādi paši kā pirmajai grupai.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
}

/// Viena reģistru grupa, ko nolasa ar vienu pieprasījumu.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub name: String,
    pub function: u8,
    pub first_register: u32,
    pub count: u16,
    pub rows: Vec<Row>,
}

impl Default for Part {
    fn default() -> Self {
        Self { name: String::new(), function: 3, first_register: 0, count: 1, rows: Vec::new() }
    }
}

/// Vienas ierīces profilus apvieno vienā, lai lietotājam ierīce ir viens ieraksts.
pub fn merge(profiles: Vec<Profile>) -> Vec<Profile> {
    let mut merged: Vec<Profile> = Vec::new();
    for profile in profiles {
        match merged.iter_mut().find(|m| m.id == profile.id && m.same_device(&profile)) {
            Some(device) => device.absorb(profile),
            None => merged.push(profile),
        }
    }
    merged
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileCommand {
    pub name: String,
    /// Kā raksta lietotājs, piemēram, `01 03 00 02 00 02`; CRC nav obligāts.
    pub hex: String,
}

#[derive(Serialize, Deserialize)]
struct ProfileFile {
    #[serde(rename = "type")]
    kind: String,
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<Profile>,
    /// Failā var būt arī vairāki profili.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    profiles: Vec<Profile>,
}

impl Default for Profile {
    fn default() -> Self {
        Self::from_settings(&Settings::default(), String::new())
    }
}

impl Profile {
    /// Paņem to, kas pašlaik ievadīts lasīšanas cilnē. Komandu sarakstu neņem,
    /// jo tajā var būt arī citu ierīču komandas.
    pub fn from_settings(s: &Settings, name: String) -> Self {
        let mut rows = s.rows.clone();
        rows.resize_with(s.count as usize, Row::default);
        Self {
            name,
            device: String::new(),
            notes: String::new(),
            ascii: s.ascii,
            baud: s.port.baud,
            data_bits: s.port.data_bits,
            parity: s.port.parity,
            stop_bits: s.port.stop_bits,
            id: s.id,
            function: s.function,
            first_register: s.first_register,
            offset: s.offset,
            count: s.count,
            timeout: s.timeout,
            interval: s.interval,
            high_byte_first: s.high_byte_first,
            high_word_first: s.high_word_first,
            rows,
            commands: Vec::new(),
            address_register: None,
            address_function: 6,
            parts: Vec::new(),
        }
    }

    /// Temperatūras un mitruma sensors pēc ražotāja apraksta "THM-V6 Ver2.5".
    pub fn thm_v6() -> Self {
        let row = |note: String, unit: &str| Row {
            format: Format::I16,
            scale: 0.1,
            note,
            unit: unit.into(),
            ..Default::default()
        };
        let command = |name: String, hex: &str| ProfileCommand { name, hex: hex.into() };
        Self {
            name: "THM-V6".into(),
            notes: t("thm_notes"),
            id: 1,
            rows: vec![row(t("temperature"), "°C"), row(t("humidity"), "%")],
            commands: vec![
                command(t("thm_read"), "01 03 00 02 00 02"),
                command(t("thm_read_address"), "00 03 00 00 00 01"),
                command(t("thm_set_address"), "00 10 00 00 00 01 02 00 02"),
            ],
            address_register: Some(40000),
            address_function: 16,
            ..Default::default()
        }
    }

    /// Papildina profilu, kas saglabāts ar vecāku programmu.
    pub fn update_old(&mut self) {
        self.find_address_register();
        // R4DCB08 pirmajā profilā nebija norādīts, ka 0x8000 nozīmē "nav sensora".
        let asks_id = self.commands.iter().any(|c| c.hex.trim() == "FF 03 00 FE 00 01");
        if asks_id && self.address_register == Some(254) && (self.function, self.first_register) == (3, 0) {
            let plain = self.rows.iter_mut().filter(|r| r.format == Format::I16 && r.no_sensor.is_none());
            plain.for_each(|r| r.no_sensor = Some(0x8000));
        }
    }

    /// Vecākos profilos adreses maiņa nav norādīta; to uzzina no komandas uz kopējo ID 0.
    fn find_address_register(&mut self) {
        if self.address_function != 0 {
            return;
        }
        self.address_function = 6;
        let known = self.broadcast_writes().next();
        if self.address_register.is_none()
            && let Some((function, register)) = known
        {
            self.address_register = Some(register);
            self.address_function = function;
        }
    }

    /// Profila komandas, kas raksta uz kopējo ID 0: funkcija un reģistrs.
    fn broadcast_writes(&self) -> impl Iterator<Item = (u8, u32)> {
        self.commands.iter().filter_map(|c| {
            let frame = modbus::raw_request(&c.hex).ok()?;
            let write = matches!(frame[1], 6 | 16) && frame[0] == 0 && frame.len() >= 8;
            write.then(|| (frame[1], self.offset + u16::from_be_bytes([frame[2], frame[3]]) as u32))
        })
    }

    /// Vai jauno adresi sensors pieņem tikai ar kopējo ID 0 (kā THM-V6). Tad uz līnijas
    /// drīkst būt tikai tas, jo adresi ieraksta visi, kas to dzird.
    pub fn address_by_broadcast(&self) -> bool {
        self.broadcast_writes().any(|(_, register)| Some(register) == self.address_register)
    }

    /// Ieliek profilu iestatījumos. Atgriež, cik komandu pielikts sarakstam.
    pub fn apply(&self, s: &mut Settings) -> usize {
        s.ascii = self.ascii;
        s.port.baud = self.baud;
        s.port.data_bits = self.data_bits;
        s.port.parity = self.parity;
        s.port.stop_bits = self.stop_bits;
        s.id = self.id;
        s.function = self.function;
        s.first_register = self.first_register;
        s.offset = self.offset;
        s.count = self.count;
        s.timeout = self.timeout;
        s.interval = self.interval;
        s.high_byte_first = self.high_byte_first;
        s.high_word_first = self.high_word_first;
        s.rows = self.rows.clone();
        s.draft.id = self.id;
        s.draft.function = self.function;
        s.draft.register = self.first_register;
        s.draft.count = self.count;
        let before = s.saved.len();
        for command in &self.commands {
            if let Ok(frame) = modbus::raw_request(&command.hex)
                && !s.saved.iter().any(|c| c.frame == frame)
            {
                s.saved.push(SavedCommand { name: command.name.clone(), frame });
            }
        }
        s.saved.len() - before
    }

    /// Pārbauda visu, ko varētu sabojāt rakstot vai ar roku labojot failu.
    fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(t("error_profile_name"));
        }
        let valid = (1..=254).contains(&self.id)
            && (1..=4).contains(&self.function)
            && (300..=4_000_000).contains(&self.baud)
            && matches!(self.data_bits, 7 | 8)
            && matches!(self.stop_bits, 1 | 2)
            && matches!(self.parity, 'N' | 'E' | 'O')
            && (0.05..=30.0).contains(&self.timeout)
            && (0.1..=3600.0).contains(&self.interval)
            && matches!(self.address_function, 6 | 16)
            && self.address_register.is_none_or(|r| (self.offset..=self.offset + 65535).contains(&r))
            && self.rows.iter().all(|r| r.scale.is_finite() && r.min.unwrap_or(f64::MIN) < r.max.unwrap_or(f64::MAX))
            && self.rows.iter().all(|r| r.write.is_none() || self.writable(r));
        if !valid {
            return Err(t("error_profile_values"));
        }
        if !self.parts.is_empty() {
            self.expand().iter().try_for_each(Profile::check)?;
        }
        let mut settings = Settings::default();
        self.apply(&mut settings);
        settings.read_frame()?;
        for command in &self.commands {
            modbus::raw_request(&command.hex)
                .map_err(|e| format!("{}: {e}", command.name))?;
        }
        Ok(())
    }

    /// Vai rindas ieraksta robežas ir derīgas. Ierakstīt var tikai 03 reģistros un tikai skaitli.
    fn writable(&self, row: &Row) -> bool {
        let number = !matches!(row.format, Format::Hex | Format::Bin) && row.scale != 0.0;
        number && self.function == 3 && row.write.is_some_and(|(low, high)| low < high && (high - low).is_finite())
    }

    /// Rindas, kuru vērtību var mainīt no kartītes: rinda, vērtības kārtas numurs, nosaukums un robežas.
    pub fn outputs(&self) -> Vec<(usize, usize, String, (f64, f64))> {
        let (mut found, mut i, mut number) = (Vec::new(), 0, 0);
        while let Some(row) = self.rows.get(i).filter(|_| i < self.count as usize) {
            if let Some(limits) = row.write.filter(|_| self.writable(row)) {
                let name = row.note.trim();
                let name = if name.is_empty() { (self.first_register + i as u32).to_string() } else { name.into() };
                found.push((i, number, name, limits));
            }
            i += row.format.width();
            number += 1;
        }
        found
    }

    /// Komanda, kas rindā `i` ieraksta `value` (mērvienībās). Ārpus robežām neko neraksta.
    pub fn write_frame(&self, i: usize, value: f64) -> Result<Vec<u8>, String> {
        let row = self.rows.get(i).filter(|r| self.writable(r)).ok_or_else(|| t("error_profile_values"))?;
        let (low, high) = row.write.unwrap_or_default();
        if !(low..=high).contains(&value) {
            return Err(tf!("output_limits", min = low, max = high));
        }
        let number = value / row.scale;
        let text = if row.format == Format::F32 { number.to_string() } else { format!("{:.0}", number.round()) };
        let words = modbus::encode(&text, row.format, self.high_byte_first, self.high_word_first)?;
        let address = (self.first_register.saturating_sub(self.offset) + i as u32).min(65535) as u16;
        // Ierīce, kas adresi pieņem tikai ar 16, parasti arī pārējo pieņem tikai ar 16.
        Ok(match words[..] {
            [word] if self.address_function != 16 => modbus::write_register(self.id, address, word),
            _ => modbus::write_registers(self.id, address, &words),
        })
    }

    /// Vai abi ir vienas ierīces profili un tāpēc drīkst lietot vienu ID.
    pub fn same_device(&self, other: &Profile) -> bool {
        !self.device.is_empty() && self.device == other.device
    }

    /// Atsevišķs profils katrai reģistru grupai; bez grupām tas ir pats profils.
    pub fn expand(&self) -> Vec<Profile> {
        if self.parts.is_empty() {
            return vec![self.clone()];
        }
        let device = self.device_name();
        let one = |part: &Part| Profile {
            name: format!("{device} {}", part.name),
            device: device.to_string(),
            function: part.function,
            first_register: part.first_register,
            count: part.count,
            rows: part.rows.clone(),
            parts: Vec::new(),
            ..self.clone()
        };
        self.parts.iter().map(one).collect()
    }

    /// Sakārto grupas pēc ielādes vai labošanas.
    fn normalize(&mut self) {
        for part in &mut self.parts {
            part.rows.resize_with(part.count as usize, Row::default);
        }
        let Some(first) = self.parts.first() else { return };
        (self.function, self.first_register, self.count) = (first.function, first.first_register, first.count);
        self.rows = first.rows.clone();
        if self.device.is_empty() {
            self.device = self.name.clone();
        }
    }

    /// Pieliek otra tās pašas ierīces profila grupas, kuru šeit vēl nav.
    fn absorb(&mut self, other: Profile) {
        let part = |p: &Profile| Part {
            name: p.part_name().to_string(),
            function: p.function,
            first_register: p.first_register,
            count: p.count,
            rows: p.rows.clone(),
        };
        let mut all = self.expand();
        for one in other.expand() {
            if !all.iter().any(|p| request(p) == request(&one)) {
                all.push(one);
            }
        }
        for command in other.commands {
            if !self.commands.contains(&command) {
                self.commands.push(command);
            }
        }
        self.parts = all.iter().map(part).collect();
        self.name = self.device.clone();
        self.normalize();
    }

    /// Ko lietotājs sauc par sensoru: visa ierīce, nevis viena tās profila daļa.
    pub fn device_name(&self) -> &str {
        if self.device.is_empty() { &self.name } else { &self.device }
    }

    /// Pārdēvē ierīci, arī profila nosaukumā, ja tas ar to sākas.
    pub fn rename_device(&mut self, device: &str) {
        if let Some(rest) = self.name.strip_prefix(&self.device) {
            self.name = format!("{device}{rest}");
        }
        self.device = device.into();
    }

    /// Profila daļas nosaukums bez ierīces nosaukuma.
    pub fn part_name(&self) -> &str {
        match self.name.strip_prefix(&self.device).map(str::trim) {
            Some(rest) if !rest.is_empty() => rest,
            _ => &self.name,
        }
    }

    /// Pieprasījums, kas nolasa šo sensoru.
    pub fn frame(&self) -> Result<Vec<u8>, String> {
        let mut settings = Settings::default();
        self.apply(&mut settings);
        settings.read_frame()
    }

    fn to_file(&self) -> String {
        let file = ProfileFile { kind: FILE_TYPE.into(), version: 1, profile: Some(self.clone()), profiles: vec![] };
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    #[cfg(test)]
    fn from_file(text: &str) -> Result<Self, String> {
        Self::all_from_file(text).map(|mut all| all.remove(0))
    }

    fn all_from_file(text: &str) -> Result<Vec<Self>, String> {
        let file: ProfileFile = serde_json::from_str(text.trim_start_matches('\u{FEFF}'))
            .map_err(|_| t("error_not_profile"))?;
        if file.kind != FILE_TYPE || file.version != 1 {
            return Err(t("error_not_profile"));
        }
        let mut all: Vec<Self> = file.profile.into_iter().chain(file.profiles).collect();
        for profile in &mut all {
            profile.update_old();
            profile.check().map_err(|e| format!("{}: {e}", profile.name))?;
            profile.rows.resize_with(profile.count as usize, Row::default);
        }
        all.iter_mut().for_each(Profile::normalize);
        if all.is_empty() { Err(t("error_not_profile")) } else { Ok(all) }
    }

    fn summary(&self) -> String {
        let kind = if self.ascii { "ASCII" } else { "RTU" };
        let mode = format!("{}{}{} {kind}", self.data_bits, self.parity, self.stop_bits);
        let first = self.first_register;
        let count = if self.parts.is_empty() { self.count } else { self.parts.iter().map(|p| p.count).sum() };
        let (id, baud) = (self.id, self.baud);
        tf!("profile_summary", id = id, baud = baud, mode = mode, first = first, count = count)
    }
}

/// Profils, ko pašlaik labo. Sarakstā tas nonāk tikai pēc "Saglabāt".
pub struct Editing {
    /// Kuru saraksta profilu aizstāt; `None` ir jauns.
    index: Option<usize>,
    profile: Profile,
}

#[cfg(test)]
impl Editing {
    pub fn set_name(&mut self, name: &str) {
        self.profile.name = name.into();
    }
}

/// Ko lietotājs izvēlējās Windows faila logā.
pub enum Picked {
    Export(Box<Profile>, PathBuf),
    Import(Vec<PathBuf>),
    Text(String, PathBuf),
}

impl App {
    /// THM-V6 pieliek vienreiz; ja lietotājs to izdzēš, tas vairs neatgriežas.
    pub fn add_first_profile(&mut self) {
        if !self.settings.profiles_ready {
            self.settings.profiles_ready = true;
            self.settings.profiles.push(Profile::thm_v6());
        }
    }

    pub fn profiles_panel(&mut self, ui: &mut Ui) {
        if self.editing.is_some() {
            self.profile_editor(ui);
        } else {
            self.profile_list(ui);
        }
    }

    fn profile_list(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.heading(t("profiles"));
            ui.weak(t("profiles_hint"));
            if self.settings.profiles.len() > 1 {
                ui.weak(t("profiles_move"));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("profile_new")).clicked() {
                    let profile = Profile { name: t("profile_new"), ..Default::default() };
                    self.editing = Some(Editing { index: None, profile });
                }
                let current = ui.button(t("profile_from_current"));
                if current.on_hover_text(t("profile_from_current_hint")).clicked() {
                    let profile = Profile::from_settings(&self.settings, t("profile_new"));
                    self.editing = Some(Editing { index: None, profile });
                }
                if ui.add_enabled(self.dialog.is_none(), Button::new(t("import"))).clicked() {
                    self.pick_import(ui.ctx());
                }
            });
        });
        if self.settings.profiles.is_empty() {
            card(ui, |ui| ui.weak(t("profiles_empty")));
        }
        let mut rects = Vec::new();
        for i in 0..self.settings.profiles.len() {
            // Pirms satura, lai pogas būtu virs vilkšanas vietas.
            if let Some(rect) = self.profile_rects.get(i).copied() {
                let grip = ui.interact(rect, egui::Id::unique(("profile_grip", i)), egui::Sense::drag());
                if grip.drag_started() {
                    self.profile_drag = Some(i);
                }
                if grip.drag_stopped() {
                    self.profile_drag = None;
                }
                let held = grip.dragged();
                grip.on_hover_and_drag_cursor(if held { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
            }
            let rect = ui.push_id(i, |ui| card(ui, |ui| self.profile_card(ui, i))).response.rect;
            rects.push(rect);
            if self.profile_drag == Some(i) {
                let stroke = egui::Stroke::new(2.0, palette(ui).accent);
                ui.painter().rect_stroke(rect, 8.0, stroke, egui::StrokeKind::Inside);
            }
        }
        self.profile_rects = rects;
        self.move_profile(ui);
        if let Some(i) = self.delete_now.take() {
            let removed = self.settings.profiles.remove(i);
            self.confirm_delete = None;
            self.status = Ok(tf!("profile_deleted", name = removed.name));
        }
    }

    /// Pārvilktais profils mainās vietām ar kaimiņu, kad pele ir pāri kaimiņa vidum.
    fn move_profile(&mut self, ui: &mut Ui) {
        let Some(i) = self.profile_drag else { return };
        let Some(y) = ui.input(|input| input.pointer.latest_pos().filter(|_| input.pointer.any_down())) else {
            self.profile_drag = None;
            return;
        };
        let center = |i: usize| self.profile_rects.get(i).map(|r| r.center().y);
        let to = if i > 0 && center(i - 1).is_some_and(|c| y.y < c) {
            i - 1
        } else if center(i + 1).is_some_and(|c| y.y > c) {
            i + 1
        } else {
            i
        };
        if to != i {
            self.settings.profiles.swap(i, to);
            self.confirm_delete = None;
            self.profile_drag = Some(to);
            ui.ctx().request_repaint();
        }
        // Garā sarakstā pie malas ritina līdzi.
        let view = ui.clip_rect();
        let step = if y.y < view.top() + 30.0 {
            10.0
        } else if y.y > view.bottom() - 30.0 {
            -10.0
        } else {
            return;
        };
        ui.scroll_with_delta(egui::vec2(0.0, step));
        ui.ctx().request_repaint();
    }

    fn profile_card(&mut self, ui: &mut Ui, i: usize) {
        let profile = self.settings.profiles[i].clone();
        ui.label(RichText::new(&profile.name).size(17.0).strong());
        ui.label(profile.summary());
        if !profile.notes.is_empty() {
            ui.weak(&profile.notes);
        }
        if self.confirm_delete == Some(i) {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(palette(ui).red, tf!("profile_confirm_delete", name = profile.name));
                if ui.button(t("yes_delete")).clicked() {
                    self.delete_now = Some(i);
                }
                if ui.button(t("cancel")).clicked() {
                    self.confirm_delete = None;
                }
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let apply = ui.add(theme::primary(ui, t("profile_apply")));
            if apply.on_hover_text(t("profile_apply_hint")).clicked() {
                self.apply_profile(&profile);
            }
            if ui.button(t("edit")).clicked() {
                self.confirm_delete = None;
                self.editing = Some(Editing { index: Some(i), profile: profile.clone() });
            }
            if ui.add_enabled(self.dialog.is_none(), Button::new(t("export"))).clicked() {
                self.pick_export(ui.ctx(), profile.clone());
            }
            if ui.button(t("delete")).clicked() {
                self.confirm_delete = Some(i);
            }
        });
    }

    fn apply_profile(&mut self, profile: &Profile) {
        self.end_command_edit(); // profils pats nomaina konstruktora laukus
        let port = self.settings.port.clone();
        let added = profile.apply(&mut self.settings);
        // Vecais nolasījums ir no citas ierīces, un jaunie nosaukumi tam neder.
        self.reading = None;
        self.history.clear();
        self.polling = false;
        self.show_sensor(profile);
        self.settings.tab = Tab::Sensors;
        let reconnect = self.connection != Connection::Closed && self.settings.port != port;
        self.status = Ok(if reconnect {
            tf!("profile_applied_reconnect", name = profile.name)
        } else {
            tf!("profile_applied", name = profile.name, count = added)
        });
    }

    fn profile_editor(&mut self, ui: &mut Ui) {
        let Some(mut editing) = self.editing.take() else { return };
        let error = editing.profile.check().err();
        let mut keep = true;
        let width = if self.narrow { 210.0 } else { 460.0 };
        // Pogas ir augšā, jo gara profila apakša nav redzama bez ritināšanas.
        card(ui, |ui| {
            ui.heading(t("profile_edit"));
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(error.is_none(), theme::primary(ui, t("save"))).clicked() {
                    keep = false;
                    self.save_profile(editing.index, editing.profile.clone());
                }
                if ui.button(t("cancel")).clicked() {
                    keep = false;
                }
            });
            if let Some(error) = &error {
                ui.colored_label(palette(ui).red, error);
            }
            let p = &mut editing.profile;
            Grid::new("profile_name").num_columns(2).show(ui, |ui| {
                ui.weak(t("profile_name"));
                ui.add(field(&mut p.name).desired_width(width));
                ui.end_row();
                ui.weak(t("note"));
                ui.add(field(&mut p.notes).desired_width(width));
                ui.end_row();
            });
        });
        let p = &mut editing.profile;
        card(ui, |ui| {
            ui.strong(t("connection"));
            Grid::new("profile_port").num_columns(2).show(ui, |ui| {
                ui.weak(t("mode")).on_hover_text(t("mode_hint"));
                choice(ui, "mode", &mut p.ascii, &MODES);
                ui.end_row();
                ui.weak(t("baud"));
                choice(ui, "baud", &mut p.baud, &BAUDS.map(|b| (b, b.to_string())));
                ui.end_row();
                ui.weak(t("data_bits"));
                choice(ui, "data", &mut p.data_bits, &[(8, "8"), (7, "7")]);
                ui.end_row();
                ui.weak(t("parity"));
                choice(ui, "parity", &mut p.parity, &parities());
                ui.end_row();
                ui.weak(t("stop_bits"));
                choice(ui, "stop", &mut p.stop_bits, &[(1, "1"), (2, "2")]);
                ui.end_row();
            });
        });
        card(ui, |ui| {
            ui.strong(t("read"));
            Grid::new("profile_read").num_columns(2).show(ui, |ui| {
                ui.weak(t("device_id"));
                number(ui, "id", &mut p.id, 1..=254);
                ui.end_row();
                let one = p.parts.is_empty();
                if one {
                    ui.weak(t("function"));
                    choice(ui, "function", &mut p.function, &crate::window::read_functions());
                    ui.end_row();
                    ui.weak(t("first_register"));
                    number(ui, "first", &mut p.first_register, 0..=465535);
                    ui.end_row();
                }
                ui.weak(t("offset"));
                number(ui, "offset", &mut p.offset, 0..=400001);
                ui.end_row();
                if one {
                    ui.weak(t("count"));
                    number(ui, "count", &mut p.count, 1..=modbus::max_count(p.function));
                    ui.end_row();
                }
                ui.weak(t("timeout"));
                amount(ui, "timeout", &mut p.timeout, 0.05..=30.0, 0.1, " s");
                ui.end_row();
                ui.weak(t("repeat_every"));
                amount(ui, "interval", &mut p.interval, 0.1..=3600.0, 0.1, " s");
                ui.end_row();
            });
            ui.checkbox(&mut p.high_byte_first, t("high_byte_first"));
            ui.checkbox(&mut p.high_word_first, t("high_word_first"));
        });
        for (i, part) in p.parts.iter_mut().enumerate() {
            card(ui, |ui| {
                let title = RichText::new(&part.name).strong();
                egui::CollapsingHeader::new(title).id_salt(("part", i)).default_open(i == 0).show(ui, |ui| {
                    Grid::new("part").num_columns(2).show(ui, |ui| {
                        ui.weak(t("first_register"));
                        number(ui, "first", &mut part.first_register, 0..=465535);
                        ui.end_row();
                        ui.weak(t("count"));
                        number(ui, "count", &mut part.count, 1..=modbus::max_count(part.function));
                        ui.end_row();
                    });
                    if !modbus::is_bits(part.function) {
                        profile_values(ui, part.function, part.first_register, part.count, &mut part.rows);
                    }
                });
            });
        }
        if p.parts.is_empty() && !modbus::is_bits(p.function) {
            card(ui, |ui| profile_values(ui, p.function, p.first_register, p.count, &mut p.rows));
        }
        card(ui, |ui| profile_commands(ui, p));
        card(ui, |ui| profile_address(ui, p));

        if keep {
            self.editing = Some(editing);
        }
    }

    fn save_profile(&mut self, index: Option<usize>, mut profile: Profile) {
        profile.name = profile.name.trim().to_string();
        profile.rows.resize_with(profile.count as usize, Row::default);
        if !profile.parts.is_empty() {
            profile.device = profile.name.clone();
        }
        profile.normalize();
        self.status = Ok(tf!("profile_saved", name = profile.name));
        match index.and_then(|i| self.settings.profiles.get_mut(i)) {
            Some(existing) => *existing = profile,
            None => self.settings.profiles.push(profile),
        }
    }

    /// Faila logs ir savā pavedienā, lai pa to laiku neapstājas atkārtotā lasīšana.
    fn pick_export(&mut self, ctx: &egui::Context, profile: Profile) {
        let name = file_name(&profile.name);
        self.open_dialog(ctx, move || {
            let dialog = rfd::FileDialog::new().add_filter("JSON", &["json"]).set_file_name(name);
            let mut path = dialog.save_file()?;
            if path.extension().is_none() {
                path.set_extension("json");
            }
            Some(Picked::Export(Box::new(profile), path))
        });
    }

    fn pick_import(&mut self, ctx: &egui::Context) {
        self.open_dialog(ctx, || {
            let dialog = rfd::FileDialog::new().add_filter("JSON", &["json"]);
            dialog.pick_files().map(Picked::Import)
        });
    }

    /// Saglabā to, kas vēsturē ir pogas nospiešanas brīdī.
    pub fn pick_text_file(&mut self, ctx: &egui::Context, text: String) {
        let name = chrono::Local::now().format("history_%Y-%m-%d_%H-%M-%S.txt").to_string();
        self.open_dialog(ctx, move || {
            let dialog = rfd::FileDialog::new().add_filter("TXT", &["txt"]).set_file_name(name);
            let mut path = dialog.save_file()?;
            if path.extension().is_none() {
                path.set_extension("txt");
            }
            Some(Picked::Text(text, path))
        });
    }

    pub fn save_text(&mut self, text: &str, path: &Path) {
        self.status = match std::fs::write(path, text) {
            Ok(()) => Ok(tf!("history_saved", file = path.display())),
            Err(error) => Err(tf!("error_export", file = path.display(), error = error)),
        };
    }

    fn open_dialog(
        &mut self,
        ctx: &egui::Context,
        ask: impl FnOnce() -> Option<Picked> + Send + 'static,
    ) {
        let (sender, receiver) = channel();
        self.dialog = Some(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(ask());
            ctx.request_repaint();
        });
    }

    pub fn check_dialog(&mut self) {
        let Some(dialog) = &self.dialog else { return };
        match dialog.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Some(Picked::Export(profile, path))) => self.export_profile(&profile, &path),
            Ok(Some(Picked::Import(paths))) => self.import_profiles(&paths),
            Ok(Some(Picked::Text(text, path))) => self.save_text(&text, &path),
            Ok(None) | Err(TryRecvError::Disconnected) => {} // atcelts
        }
        self.dialog = None;
    }

    pub fn export_profile(&mut self, profile: &Profile, path: &Path) {
        self.status = match std::fs::write(path, profile.to_file()) {
            Ok(()) => Ok(tf!("profile_exported", file = path.display())),
            Err(error) => Err(tf!("error_export", file = path.display(), error = error)),
        };
    }

    /// Importētais nekad neaizstāj esošu profilu: vienādam nosaukumam pieliek numuru.
    pub fn import_profiles(&mut self, paths: &[PathBuf]) {
        let (mut names, mut errors) = (Vec::new(), Vec::new());
        for path in paths {
            match read_profiles(path) {
                Ok(all) => {
                    for mut profile in merge(all) {
                        profile.name = self.free_name(profile.name.trim());
                        names.push(profile.name.clone());
                        self.settings.profiles.push(profile);
                    }
                }
                Err(error) => {
                    let file = path.file_name().unwrap_or_default().to_string_lossy();
                    errors.push(tf!("error_import", file = file, error = error));
                }
            }
        }
        self.status = if errors.is_empty() {
            Ok(tf!("profile_imported", names = names.join(", ")))
        } else {
            Err(errors.join("  "))
        };
    }

    fn free_name(&self, name: &str) -> String {
        let taken = |name: &str| self.settings.profiles.iter().any(|p| p.name == name);
        if !taken(name) {
            return name.to_string();
        }
        (2..).map(|n| format!("{name} ({n})")).find(|n| !taken(n)).unwrap_or_default()
    }
}

pub type Dialog = Receiver<Option<Picked>>;

fn read_profiles(path: &Path) -> Result<Vec<Profile>, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE {
        return Err(t("error_not_profile"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    Profile::all_from_file(&text)
}

/// Faila nosaukums bez zīmēm, ko Windows neatļauj.
fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    format!("{}.json", safe.trim().trim_end_matches('.'))
}

fn profile_values(ui: &mut Ui, function: u8, first: u32, count: u16, rows: &mut Vec<Row>) {
    ui.strong(t("results"));
    ui.weak(t("profile_values_hint"));
    let count = count as usize;
    if rows.len() < count {
        rows.resize_with(count, Row::default);
    }
    let mut i = 0;
    while i < count {
        let row = &mut rows[i];
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.monospace((first + i as u32).to_string());
                ui.add(field(&mut row.note).hint_text(t("value_name")).desired_width(150.0));
                format_arrows(ui, "format", &mut row.format);
                scale(ui, "scale", &mut row.scale);
                ui.add(field(&mut row.unit).hint_text(t("unit")).desired_width(60.0));
                if function != 3 || matches!(row.format, Format::Hex | Format::Bin) {
                    row.write = None; // tādu vērtību no kartītes ierakstīt nevar
                    return;
                }
                let mut output = row.write.is_some();
                if ui.checkbox(&mut output, t("output")).on_hover_text(t("output_hint")).changed() {
                    row.write = output.then_some((0.0, 100.0));
                }
                if let Some((low, high)) = &mut row.write {
                    amount(ui, "low", low, -1e6..=1e6, 1.0, "");
                    ui.weak("...");
                    amount(ui, "high", high, -1e6..=1e6, 1.0, "");
                }
            });
        });
        i += row.format.width();
    }
}

fn profile_commands(ui: &mut Ui, p: &mut Profile) {
    ui.strong(t("saved_commands"));
    ui.weak(t("profile_commands_hint"));
    let mut remove = None;
    for (i, command) in p.commands.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(field(&mut command.name).hint_text(t("profile_name")).desired_width(190.0));
                let hex = field(&mut command.hex).font(egui::TextStyle::Monospace);
                ui.add(hex.hint_text("01 03 00 02 00 02").desired_width(230.0));
                if ui.button(t("delete")).clicked() {
                    remove = Some(i);
                }
            });
            if let Ok(frame) = modbus::raw_request(&command.hex) {
                let writes = modbus::may_write(&frame);
                let text = RichText::new(modbus::describe(&frame));
                ui.label(if writes { text.color(palette(ui).orange) } else { text.weak() });
            }
        });
    }
    if let Some(i) = remove {
        p.commands.remove(i);
    }
    if ui.button(t("command_add")).clicked() {
        p.commands.push(ProfileCommand::default());
    }
}

/// Bez šī sensora kartītē nav pogas "Mainīt adresi".
fn profile_address(ui: &mut Ui, p: &mut Profile) {
    ui.strong(t("address_title"));
    let mut possible = p.address_register.is_some();
    if ui.checkbox(&mut possible, t("address_possible")).changed() {
        p.address_register = possible.then_some(p.offset);
    }
    ui.add(egui::Label::new(RichText::new(t("address_possible_hint")).weak()).wrap());
    let Some(register) = &mut p.address_register else { return };
    Grid::new("profile_address").num_columns(2).show(ui, |ui| {
        ui.weak(t("address_register")).on_hover_text(t("address_register_hint"));
        number(ui, "address_register", register, p.offset..=p.offset + 65535);
        ui.end_row();
        ui.weak(t("function"));
        choice(ui, "address_function", &mut p.address_function, &[(6, "6"), (16, "16")]);
        ui.end_row();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_survives_the_file() {
        let profile = Profile::thm_v6();
        assert_eq!(profile.check(), Ok(()));
        let text = profile.to_file();
        assert_eq!(Profile::from_file(&text), Ok(profile.clone()));
        // Fails no versijas bez ASCII režīma ir RTU.
        let old = text.replace("    \"ascii\": false,\n", "");
        assert_ne!(old, text);
        assert_eq!(Profile::from_file(&old), Ok(profile.clone()));
        assert_eq!(Profile::from_file(&format!("\u{FEFF}{text}")), Ok(profile));
    }

    #[test]
    fn thm_commands_match_the_manufacturer_examples() {
        let mut settings = Settings::default();
        assert_eq!(Profile::thm_v6().apply(&mut settings), 3);
        assert_eq!(Profile::thm_v6().apply(&mut settings), 0); // otrreiz nedublē
        let frames: Vec<_> = settings.saved.iter().map(|c| modbus::hex(&c.frame)).collect();
        assert_eq!(frames, [
            "01 03 00 02 00 02 65 CB",
            "00 03 00 00 00 01 85 DB",
            "00 10 00 00 00 01 02 00 02 2A 01",
        ]);
        assert_eq!(modbus::hex(&settings.read_frame().unwrap()), frames[0]);
    }

    #[test]
    fn address_change_is_known_only_when_given() {
        let strip = |p: &Profile| {
            let mut file: serde_json::Value = serde_json::from_str(&p.to_file()).unwrap();
            let profile = file["profile"].as_object_mut().unwrap();
            profile.remove("address_register").unwrap();
            profile.remove("address_function").unwrap();
            file
        };
        // Vecs fails: reģistru uzzina no komandas uz ID 0; ja tādas nav, adresi mainīt nevar.
        let mut thm = Profile::thm_v6();
        assert_eq!(Profile::from_file(&strip(&thm).to_string()), Ok(thm.clone()));
        thm.commands.pop();
        let old = Profile::from_file(&strip(&thm).to_string()).unwrap();
        assert_eq!((old.address_register, old.address_function), (None, 6));
        // Ar roku rakstītā failā pietiek ar reģistru.
        let mut file = strip(&thm);
        file["profile"]["address_register"] = 40005.into();
        let given = Profile::from_file(&file.to_string()).unwrap();
        assert_eq!((given.address_register, given.address_function), (Some(40005), 6));
        file["profile"]["address_register"] = 5.into();
        assert!(Profile::from_file(&file.to_string()).is_err());
        // Skaidri aizliegtu neatjauno no komandas.
        let mut no = Profile::thm_v6();
        no.address_register = None;
        assert_eq!(Profile::from_file(&no.to_file()), Ok(no));
    }

    #[test]
    fn bad_files_are_refused() {
        let good = Profile::thm_v6().to_file();
        for (from, to) in [
            ("\"count\": 2", "\"count\": 0"),
            ("\"id\": 1", "\"id\": 255"),
            ("\"function\": 3", "\"function\": 6"),
            ("\"parity\": \"N\"", "\"parity\": \"X\""),
            ("\"name\": \"THM-V6\"", "\"name\": \" \""),
            ("01 03 00 02 00 02", "01 0Z"),
            (FILE_TYPE, "cits"),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            assert!(Profile::from_file(&bad).is_err(), "{to}");
        }
        assert!(Profile::from_file("{}").is_err() && Profile::from_file("nav").is_err());
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Sūknis 1/2: \"A\"."), "Sūknis 1_2_ _A_.json");
    }
}
