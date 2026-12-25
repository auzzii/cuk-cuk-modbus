//! Cilne "Konstruktors": saliek kadru no blokiem, glabā komandas un sūta tās pēc kārtas.

use crate::controls::{amount, number};
use crate::lang::t;
use crate::modbus::{self, Block, Format};
use crate::theme::{self, card, field, palette};
use crate::window::choice;
use crate::{App, Connection, Settings, Source, coil_values, tf, write_request};
use eframe::egui::{self, Button, FontId, Frame, RichText};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Funkcijas numura vietā, kad lietotājs pats raksta baitus.
const RAW: u8 = 0;

/// Tik izejām rāda slēdžus; ja to ir vairāk, vērtības raksta laukā.
const MAX_SWITCHES: usize = 64;

const FUNCTIONS: [(u8, &str); 9] = [
    (3, "build_3"),
    (4, "build_4"),
    (1, "build_1"),
    (2, "build_2"),
    (5, "build_5"),
    (15, "build_15"),
    (6, "build_6"),
    (16, "build_16"),
    (RAW, "build_raw"),
];

/// Tas, kas pašlaik ir ievadīts konstruktorā.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub function: u8,
    pub id: u8,
    pub register: u32,
    pub count: u16,
    pub format: Format,
    pub values: String,
    pub raw: String,
    pub name: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            function: 3,
            id: 2,
            register: 40002,
            count: 2,
            format: Format::I16,
            values: "0".into(),
            raw: "02 03 00 02 00 02".into(),
            name: String::new(),
        }
    }
}

impl Draft {
    fn set_coils(&mut self, coils: &[bool]) {
        self.values = coils.iter().map(|&on| if on { "1" } else { "0" }).collect::<Vec<_>>().join(" ");
    }

    /// Jaunās izejas ir izslēgtas; nederīga teksta vietā arī ir viena izslēgta.
    pub fn resize_coils(&mut self, count: usize) {
        let mut coils = coil_values(&self.values).unwrap_or_default();
        coils.resize(count, false);
        self.set_coils(&coils);
    }
}

/// Saglabā gatavus baitus, tāpēc komandu nemaina vēlāki iestatījumi, piemēram, nobīde.
#[derive(Clone, Serialize, Deserialize)]
pub struct SavedCommand {
    pub name: String,
    pub frame: Vec<u8>,
}

/// Saraksta komanda, ko pašlaik labo konstruktorā.
pub struct CommandEdit {
    index: usize,
    /// Kas konstruktorā bija pirms labošanas; pēc tās to ieliek atpakaļ.
    before: Draft,
    /// Tikko nospiesta poga "Labot": konstruktoram jābūt redzamam.
    show: bool,
}

/// Mazais logs, kas atveras, nospiežot kadra klucīti.
pub struct BlockEdit {
    /// Klucīša nosaukuma atslēga, piemēram, `block_address`.
    block: &'static str,
    pos: egui::Pos2,
}

/// Saraksta sūtīšana, kas pašlaik notiek. Komandas ir nokopētas sākumā.
pub struct Sequence {
    commands: Vec<SavedCommand>,
    next: usize,
    due: Instant,
}

/// Pēdējā konstruktora sūtītā komanda un ierīces atbilde.
pub struct Exchange {
    request: Vec<u8>,
    response: Vec<u8>,
    result: Result<(), String>,
}

impl Settings {
    /// Gatavu komandu saliek atpakaļ konstruktora laukos. Ko laukos ielikt nevar, paliek HEX kodā.
    pub fn draft_from(&self, command: &SavedCommand) -> Draft {
        let body = modbus::hex(&command.frame[..command.frame.len().saturating_sub(2)]);
        // Vecās komandās CRC mēdz būt divreiz; `raw_request` lieko nepieliek.
        let frame = modbus::raw_request(&body).unwrap_or_else(|_| command.frame.clone());
        let mut draft = Draft {
            function: RAW,
            raw: body,
            name: command.name.clone(),
            format: Format::U16,
            ..Default::default()
        };
        if !modbus::is_standard(&frame) || frame[0] == 255 {
            return draft;
        }
        let word = |i: usize| u16::from_be_bytes([frame[i], frame[i + 1]]);
        if frame[1] == 15 {
            let coils = modbus::written_coils(&frame);
            if modbus::write_coils(frame[0], word(2), &coils) != frame {
                return draft; // neizmantotie biti nav nulles; laukos tos parādīt nevar
            }
            draft.set_coils(&coils);
        }
        let value = |i: usize| if self.high_byte_first { word(i) } else { word(i).swap_bytes() };
        draft.id = frame[0];
        draft.function = frame[1];
        draft.register = word(2) as u32 + self.offset;
        match frame[1] {
            1..=4 => draft.count = word(4),
            5 => draft.values = if word(4) == 0 { "0" } else { "1" }.into(),
            6 => draft.values = value(4).to_string(),
            15 => {}
            _ => {
                let values = (7..frame.len() - 2).step_by(2).map(|i| value(i).to_string());
                draft.values = values.collect::<Vec<_>>().join(" ");
            }
        }
        draft
    }

    pub fn draft_frame(&self) -> Result<Vec<u8>, String> {
        let d = &self.draft;
        if d.function == RAW {
            return modbus::raw_request(&d.raw);
        }
        let address = self.address(d.register)?;
        if d.function > 4 {
            let order = (self.high_byte_first, self.high_word_first);
            return write_request(d.id, d.function, address, d.format, &d.values, order);
        }
        if address as u32 + d.count as u32 > 65536 {
            return Err(t("error_last_address"));
        }
        let max = modbus::max_count(d.function);
        if !(1..=max).contains(&d.count) {
            return Err(tf!("error_count", max = max));
        }
        Ok(modbus::read_request(d.id, d.function, address, d.count))
    }
}

impl App {
    /// Saņemta atbilde uz konstruktora vai saraksta komandu.
    pub fn builder_reply(
        &mut self,
        source: Source,
        request: Vec<u8>,
        response: Vec<u8>,
        result: Result<(), String>,
    ) {
        if source == Source::Sequence
            && let Some(sequence) = &mut self.sequence
        {
            let number = sequence.next + 1;
            let total = sequence.commands.len();
            match &result {
                Err(error) => {
                    self.status = Err(tf!("list_failed", number = number, error = error));
                    self.sequence = None;
                }
                Ok(()) if number == total => {
                    self.status = Ok(tf!("list_done", total = total));
                    self.sequence = None;
                }
                Ok(()) => {
                    sequence.next += 1;
                    sequence.due = Instant::now() + Duration::from_millis(self.settings.pause_ms);
                }
            }
        }
        self.exchange = Some(Exchange { request, response, result });
    }

    pub fn start_sequence(&mut self) {
        self.confirm_sequence = false;
        self.sequence = Some(Sequence {
            commands: self.settings.saved.clone(),
            next: 0,
            due: Instant::now(),
        });
    }

    /// Nosūta nākamo saraksta komandu, ja tai ir pienācis laiks.
    pub fn advance_sequence(&mut self, ctx: &egui::Context) {
        let Some(sequence) = &self.sequence else { return };
        let wait = sequence.due.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
        } else if let Some(command) = sequence.commands.get(sequence.next) {
            let frame = command.frame.clone();
            self.send(frame, Source::Sequence);
        } else {
            self.sequence = None;
        }
    }

    pub fn builder_panel(&mut self, ui: &mut egui::Ui) {
        self.block_window(ui.ctx());
        card(ui, |ui| self.draft_view(ui));
        if self.exchange.is_some() {
            card(ui, |ui| self.exchange_view(ui));
        }
        card(ui, |ui| self.saved_view(ui));
    }

    fn edit_command(&mut self, index: usize) {
        let draft = self.settings.draft_from(&self.settings.saved[index]);
        let before = std::mem::replace(&mut self.settings.draft, draft);
        self.block_edit = None;
        self.command_edit = Some(CommandEdit { index, before, show: true });
    }

    /// Beidz labošanu un atdod konstruktoram to, kas tajā bija iepriekš.
    pub fn end_command_edit(&mut self) {
        if let Some(edit) = self.command_edit.take() {
            self.block_edit = None;
            self.settings.draft = edit.before;
        }
    }

    fn draft_view(&mut self, ui: &mut egui::Ui) {
        let title = match &self.command_edit {
            Some(edit) => tf!("editing_command", number = edit.index + 1),
            None => t("builder"),
        };
        let heading = ui.heading(title);
        if let Some(edit) = &mut self.command_edit
            && std::mem::take(&mut edit.show)
        {
            heading.scroll_to_me(Some(egui::Align::TOP));
        }
        self.draft_fields(ui);
        if self.settings.draft.function == 15 {
            coil_switches(ui, &mut self.settings.draft);
        }
        let frame = self.settings.draft_frame();
        ui.add_space(4.0);
        let writes = frame.as_ref().is_ok_and(|f| modbus::may_write(f));
        match &frame {
            Ok(frame) => {
                if let Some(edit) = show_blocks(ui, modbus::request_blocks(frame), self.settings.ascii, Some("draft")) {
                    self.block_edit = Some(edit);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(modbus::describe(frame));
                    if writes {
                        ui.colored_label(palette(ui).orange, t("may_change"));
                    }
                });
            }
            Err(error) => {
                ui.colored_label(palette(ui).red, error);
            }
        }
        ui.horizontal_wrapped(|ui| {
            let send = if writes { theme::warning } else { theme::primary };
            let send = send(ui, t("send"));
            if ui.add_enabled(self.can_send() && frame.is_ok(), send).clicked()
                && let Ok(frame) = &frame
            {
                self.queued = Some((frame.clone(), Source::Builder));
            }
            if ui.add_enabled(frame.is_ok(), Button::new(t("copy_hex"))).clicked()
                && let Ok(frame) = &frame
            {
                ui.ctx().copy_text(modbus::frame_text(frame, self.settings.ascii));
            }
        });
        if self.connection != Connection::Open {
            ui.weak(t("connect_first"));
        }
        ui.horizontal_wrapped(|ui| {
            let name = &mut self.settings.draft.name;
            ui.add(field(name).hint_text(t("name_hint")).desired_width(250.0));
            if let Some(index) = self.command_edit.as_ref().map(|e| e.index) {
                let save = ui.add_enabled(frame.is_ok(), Button::new(t("save_changes"))).clicked();
                if save && let Ok(frame) = frame {
                    let command = &mut self.settings.saved[index];
                    command.frame = frame;
                    let name = self.settings.draft.name.trim();
                    if !name.is_empty() {
                        command.name = name.to_string();
                    }
                    self.confirm_sequence = false; // var būt mainījies, vai komanda raksta
                    self.end_command_edit();
                } else if ui.button(t("cancel")).clicked() {
                    self.end_command_edit();
                }
                return;
            }
            if ui.add_enabled(frame.is_ok(), Button::new(t("save_to_list"))).clicked()
                && let Ok(frame) = frame
            {
                let name = std::mem::take(&mut self.settings.draft.name);
                let name = match name.trim() {
                    "" => tf!("command_n", number = self.settings.saved.len() + 1),
                    name => name.to_string(),
                };
                self.settings.saved.push(SavedCommand { name, frame });
            }
        });
    }

    /// Mazais logs ar vienu konstruktora lauku. Tas nav `Popup`, jo tajā pašā ir saraksti,
    /// un vienlaikus atvērts var būt tikai viens `Popup`.
    fn block_window(&mut self, ctx: &egui::Context) {
        let Some(edit) = self.block_edit.take() else { return };
        let title = if self.settings.draft.function == RAW { t("raw_bytes") } else { t(edit.block) };
        let window = egui::Window::new(title).id(egui::Id::unique("block_edit")).fixed_pos(edit.pos);
        let shown = window.collapsible(false).resizable(false).show(ctx, |ui| self.block_editor(ui, edit.block));
        let Some(shown) = shown else { return };
        let list_open = egui::Popup::is_any_open(ctx);
        let outside = ctx.input(|i| {
            let away = i.pointer.interact_pos().is_some_and(|p| !shown.response.rect.contains(p));
            i.pointer.any_pressed() && away || i.key_pressed(egui::Key::Escape)
        });
        if shown.inner != Some(true) && (list_open || !outside) {
            self.block_edit = Some(edit);
        }
    }

    /// Atgriež `true`, kad logs jāaizver.
    fn block_editor(&mut self, ui: &mut egui::Ui, block: &str) -> bool {
        let address = self.settings.address(self.settings.draft.register);
        let d = &mut self.settings.draft;
        match block {
            _ if d.function == RAW => {
                ui.add(field(&mut d.raw).font(egui::TextStyle::Monospace).desired_width(240.0));
            }
            "block_device" => number(ui, "block_id", &mut d.id, 0..=254),
            "block_function" => {
                for (function, key) in FUNCTIONS {
                    ui.selectable_value(&mut d.function, function, t(key));
                }
            }
            "block_address" => {
                ui.horizontal(|ui| {
                    ui.weak(t("register"));
                    number(ui, "block_register", &mut d.register, 0..=465535);
                    if let Ok(address) = address {
                        ui.weak(tf!("equals_address", address = address));
                    }
                });
            }
            // Funkcijai 15 un 16 skaitu un baitu skaitu nosaka vērtības.
            _ => {
                egui::Grid::new("block_values").num_columns(2).show(ui, |ui| value_inputs(ui, d, true));
                if d.function == 15 {
                    ui.set_max_width(300.0);
                    coil_switches(ui, d);
                }
            }
        }
        ui.separator();
        let frame = self.settings.draft_frame();
        let writes = frame.as_ref().is_ok_and(|f| modbus::may_write(f));
        match &frame {
            Ok(frame) => ui.add(bytes_label(frame, self.settings.ascii)),
            Err(error) => ui.colored_label(palette(ui).red, error),
        };
        let mut close = false;
        ui.horizontal(|ui| {
            let send = if writes { theme::warning } else { theme::primary };
            let send = send(ui, t("send"));
            if ui.add_enabled(self.can_send() && frame.is_ok(), send).clicked()
                && let Ok(frame) = &frame
            {
                self.queued = Some((frame.clone(), Source::Builder));
            }
            close = ui.button(t("close")).clicked();
        });
        close
    }

    /// Nospiests nosūtītās komandas klucītis: komandu ieliek konstruktorā un tur to labo.
    fn edit_sent(&mut self, edit: BlockEdit) {
        let Some(exchange) = &self.exchange else { return };
        let frame = exchange.request.clone();
        // Ja konstruktorā ir tā pati komanda, saglabā tās datu tipu un nosaukumu.
        if self.settings.draft_frame().as_ref() != Ok(&frame) {
            let name = std::mem::take(&mut self.settings.draft.name);
            self.settings.draft = self.settings.draft_from(&SavedCommand { name, frame });
        }
        self.block_edit = Some(edit);
    }

    /// Platā logā lauki ir blakus, telefonā katrs savā rindā.
    fn draft_fields(&mut self, ui: &mut egui::Ui) {
        if self.narrow {
            egui::Grid::new("draft").num_columns(2).show(ui, |ui| self.draft_inputs(ui, true));
        } else {
            ui.horizontal_wrapped(|ui| self.draft_inputs(ui, false));
        }
    }

    fn draft_inputs(&mut self, ui: &mut egui::Ui, rows: bool) {
        let next = |ui: &mut egui::Ui| {
            if rows {
                ui.end_row();
            }
        };
        let address = self.settings.address(self.settings.draft.register);
        let d = &mut self.settings.draft;
        ui.weak(t("action"));
        choice(ui, "draft_function", &mut d.function, &FUNCTIONS.map(|(f, key)| (f, t(key))));
        next(ui);
        if d.function == RAW {
            ui.weak(t("raw_bytes"));
            let width = if rows { 190.0 } else { 300.0 };
            ui.add(field(&mut d.raw).font(egui::TextStyle::Monospace).desired_width(width));
            return;
        }
        ui.weak(t("device_id"));
        number(ui, "draft_id", &mut d.id, 0..=254);
        next(ui);
        ui.weak(t("register"));
        ui.horizontal(|ui| {
            number(ui, "draft_register", &mut d.register, 0..=465535);
            if let Ok(address) = address {
                ui.weak(tf!("equals_address", address = address));
            }
        });
        next(ui);
        value_inputs(ui, d, rows);
    }

    fn exchange_view(&mut self, ui: &mut egui::Ui) {
        let Some(exchange) = &self.exchange else { return };
        ui.strong(t("last_sent"));
        let ascii = self.settings.ascii;
        // Kamēr labo saraksta komandu, konstruktora laukus nedrīkst nomainīt.
        let salt = self.command_edit.is_none().then_some("sent");
        let picked = show_blocks(ui, modbus::request_blocks(&exchange.request), ascii, salt);
        ui.strong(t("device_reply"));
        show_blocks(ui, modbus::response_blocks(&exchange.request, &exchange.response), ascii, None);
        match &exchange.result {
            Ok(()) if exchange.response.is_empty() => ui.label(t("sent_to_all")),
            Ok(()) => ui.colored_label(palette(ui).green, t("reply_ok")),
            Err(error) => ui.colored_label(palette(ui).red, error),
        };
        if let Some(edit) = picked {
            self.edit_sent(edit);
        }
    }

    fn saved_view(&mut self, ui: &mut egui::Ui) {
        ui.heading(t("saved_commands"));
        if self.settings.saved.is_empty() {
            ui.weak(t("list_empty"));
            return;
        }
        let running = self.sequence.as_ref().map(|s| s.next);
        let can_send = self.can_send();
        let last = self.settings.saved.len() - 1;
        let (mut remove, mut swap, mut edit) = (None, None, None);
        // Kamēr labo, sarakstu nepārkārto, lai izmaiņas nenonāktu citā komandā.
        let edited = self.command_edit.as_ref().map(|e| e.index);
        let free = edited.is_none();
        let ascii = self.settings.ascii;
        for (i, command) in self.settings.saved.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                if i > 0 {
                    ui.separator();
                }
                ui.horizontal_wrapped(|ui| {
                    let number = RichText::new(format!("{}.", i + 1));
                    ui.label(if running == Some(i) {
                        number.strong().color(palette(ui).green)
                    } else if edited == Some(i) {
                        number.strong().color(palette(ui).accent)
                    } else {
                        number
                    });
                    ui.add_enabled(edited != Some(i), field(&mut command.name).desired_width(170.0));
                    if ui.add_enabled(can_send, Button::new(t("send"))).clicked() {
                        self.queued = Some((command.frame.clone(), Source::Builder));
                    }
                    if ui.add_enabled(free, Button::new(t("edit"))).clicked() {
                        edit = Some(i);
                    }
                    if ui.add_enabled(free && i > 0, Button::new(t("move_up"))).clicked() {
                        swap = Some((i, i - 1));
                    }
                    if ui.add_enabled(free && i < last, Button::new(t("move_down"))).clicked() {
                        swap = Some((i, i + 1));
                    }
                    if ui.add_enabled(free, Button::new(t("delete"))).clicked() {
                        remove = Some(i);
                    }
                    if !self.narrow {
                        ui.add(bytes_label(&command.frame, ascii));
                    }
                });
                ui.weak(modbus::describe(&command.frame));
                if self.narrow {
                    ui.add(bytes_label(&command.frame, ascii));
                }
            });
        }
        if let Some((a, b)) = swap {
            self.settings.saved.swap(a, b);
        }
        if let Some(i) = remove {
            self.settings.saved.remove(i);
        }
        if let Some(i) = edit {
            self.edit_command(i);
            ui.ctx().request_repaint();
        }
        if swap.is_some() || remove.is_some() {
            self.confirm_sequence = false;
        }
        ui.add_space(6.0);
        self.sequence_controls(ui);
    }

    /// Saraksta sūtīšanas gaita un poga "Apturēt" loga apakšējā joslā.
    pub fn sequence_status(&mut self, ui: &mut egui::Ui) {
        let Some(sequence) = &self.sequence else { return };
        let (now, total) = (sequence.next + 1, sequence.commands.len());
        ui.horizontal(|ui| {
            if ui.add(theme::primary(ui, t("stop"))).clicked() {
                self.sequence = None;
                self.status = Ok(tf!("list_stopped", number = now, total = total));
            }
            ui.label(tf!("list_sending", number = now, total = total));
        });
    }

    fn sequence_controls(&mut self, ui: &mut egui::Ui) {
        let writes = self.settings.saved.iter().filter(|c| modbus::may_write(&c.frame)).count();
        ui.horizontal_wrapped(|ui| {
            if self.sequence.is_some() {
                return; // "Apturēt" ir loga apakšā, kur tā nepārvietojas
            }
            if self.confirm_sequence {
                ui.colored_label(palette(ui).orange, tf!("list_confirm", count = writes));
                if ui.add_enabled(self.can_send(), theme::warning(ui, t("yes_send"))).clicked() {
                    self.start_sequence();
                    ui.ctx().request_repaint();
                }
                if ui.button(t("cancel")).clicked() {
                    self.confirm_sequence = false;
                }
                return;
            }
            let ready = self.can_send() && !self.settings.saved.is_empty();
            if ui.add_enabled(ready, Button::new(t("send_all"))).clicked() {
                if writes > 0 {
                    self.confirm_sequence = true;
                } else {
                    self.start_sequence();
                    ui.ctx().request_repaint();
                }
            }
            ui.label(t("pause_between"));
            amount(ui, "pause", &mut self.settings.pause_ms, 0..=60000, 50.0, " ms");
        });
    }
}

fn bytes_label(frame: &[u8], ascii: bool) -> egui::Label {
    egui::Label::new(RichText::new(modbus::frame_text(frame, ascii)).monospace()).truncate()
}

/// Kadra klucīši. Ar `salt` (katrai rindai savs) tie ir spiežami, un atgriež nospiesto;
/// kontrolsummu programma aprēķina pati.
fn show_blocks(ui: &mut egui::Ui, blocks: Vec<Block>, ascii: bool, salt: Option<&str>) -> Option<BlockEdit> {
    let mut picked = None;
    let blocks = modbus::blocks_for(blocks, ascii);
    if blocks.is_empty() {
        ui.weak(t("nothing"));
        return None;
    }
    ui.horizontal_wrapped(|ui| {
        for block in &blocks {
            let (fill, text_color) = theme::block_colors(ui, block.kind);
            // Garus datus saīsina; pilnie baiti ir redzami sadaļā "Līnijas dati".
            let limit = if ui.max_rect().width() < 420.0 { 8 } else { 16 };
            let mut bytes = modbus::hex(&block.bytes[..block.bytes.len().min(limit)]);
            if block.bytes.len() > limit {
                bytes.push_str(" ...");
            }
            let label = t(block.label);
            let width = |text: &str, font: FontId| {
                ui.painter().layout_no_wrap(text.to_string(), font, text_color).size().x
            };
            let needed = width(&bytes, FontId::monospace(17.0))
                .max(width(&label, FontId::proportional(12.0)))
                + 22.0;
            if needed > ui.available_size_before_wrap().x {
                ui.end_row(); // bloku nelauž, bet pārceļ uz nākamo rindu
            }
            let name = format!("{label} {bytes}");
            let frame = Frame::new().fill(fill).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 6));
            let shown = frame.show(ui, |ui| {
                ui.vertical(|ui| {
                    let text = |text: RichText| egui::Label::new(text.color(text_color)).selectable(salt.is_none());
                    ui.add(text(RichText::new(bytes).monospace().size(17.0)));
                    ui.add(text(RichText::new(label).size(12.0)));
                });
            });
            let Some(salt) = salt else { continue };
            let rect = shown.response.rect;
            if matches!(block.label, "block_crc" | "block_lrc") {
                shown.response.on_hover_text(t("checksum_hint"));
                continue;
            }
            let id = ui.scope_id().with((salt, block.label));
            let response = ui.interact(rect, id, egui::Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
            if response.hovered() || response.has_focus() {
                let stroke = egui::Stroke::new(1.5, text_color);
                ui.painter().rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Inside);
            }
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.on_hover_text(t("block_hint")).clicked() {
                picked = Some(BlockEdit { block: block.label, pos: rect.left_bottom() + egui::vec2(0.0, 6.0) });
            }
        }
    });
    if picked.is_some() {
        ui.ctx().request_repaint();
    }
    picked
}

/// Slēdzis katrai izejai ar tās reģistra numuru.
fn coil_switches(ui: &mut egui::Ui, d: &mut Draft) {
    let Ok(mut coils) = coil_values(&d.values) else { return };
    let before = coils.clone();
    ui.horizontal_wrapped(|ui| {
        if ui.button(t("all_on")).clicked() {
            coils.fill(true);
        }
        if ui.button(t("all_off")).clicked() {
            coils.fill(false);
        }
        if coils.len() > MAX_SWITCHES {
            return;
        }
        for (i, on) in coils.iter_mut().enumerate() {
            ui.checkbox(on, (d.register + i as u32).to_string());
        }
    });
    if coils != before {
        d.set_coils(&coils);
    }
}

/// Skaits lasīšanai vai vērtības rakstīšanai.
fn value_inputs(ui: &mut egui::Ui, d: &mut Draft, rows: bool) {
    match d.function {
        1..=4 => {
            ui.weak(t("count"));
            let max = modbus::max_count(d.function);
            number(ui, "draft_count", &mut d.count, 1..=max);
        }
        5 => {
            ui.weak(t("value"));
            let on = d.values.trim() == "1";
            let mut value = on;
            choice(ui, "draft_coil", &mut value, &[(true, t("turn_on")), (false, t("turn_off"))]);
            if value != on || !matches!(d.values.as_str(), "0" | "1") {
                d.values = if value { "1" } else { "0" }.into();
            }
        }
        15 => {
            if coil_values(&d.values).is_err() && d.values.trim().chars().any(|c| !matches!(c, '0' | '1' | ' ')) {
                d.values = "0".into(); // palicis no citas funkcijas
            }
            ui.weak(t("count"));
            let now = coil_values(&d.values).map_or(1, |c| c.len());
            let mut count = now as u16;
            number(ui, "draft_coils", &mut count, 1..=modbus::MAX_WRITE_COILS);
            if count as usize != now {
                d.resize_coils(count as usize);
            }
            if now > MAX_SWITCHES {
                if rows {
                    ui.end_row();
                }
                ui.weak(t("values"));
                ui.add(field(&mut d.values).desired_width(200.0)).on_hover_text(t("coil_values_hint"));
            }
        }
        _ => {
            ui.weak(t("data_type"));
            let formats = [Format::I16, Format::U16, Format::I32, Format::U32, Format::F32];
            choice(ui, "draft_format", &mut d.format, &formats.map(|f| (f, f.name())));
            if rows {
                ui.end_row();
            }
            ui.weak(if d.function == 6 { t("value") } else { t("values") });
            ui.add(field(&mut d.values).desired_width(140.0)).on_hover_text(t("values_hint"));
        }
    }
}
