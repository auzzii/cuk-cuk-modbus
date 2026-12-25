//! Loga izkārtojums. Platā logā iestatījumi ir pa kreisi un rezultāti pa labi;
//! šaurā (telefona platuma) viss ir vienā kolonnā ar lielākām pogām.

use crate::controls::{zoom_header, zoom_of, zoomed, amount, format_arrows, number, scale};
use crate::lang::t;
use crate::link::{Command, SIMULATOR};
use crate::modbus::{self, Format};
use crate::theme::{self, card, field, palette};
use crate::{coil_values, App, Connection, Reading, Row, Settings, Source, Stats, Tab, WriteSize, list_ports, port_label, tf};
use eframe::egui::{
    self, Align, Button, Checkbox, CollapsingHeader, ComboBox, Grid, Label, Layout, RichText,
    ScrollArea, Ui,
};

/// Zem šī platuma izmanto telefona izkārtojumu.
const NARROW: f32 = 700.0;
/// Ja vērtību ir vairāk, kartīšu vietā rāda tabulu.
const MAX_CARDS: usize = 12;
const CARD_WIDTH: f32 = 230.0;
const MAX_HISTORY_COLUMNS: usize = 40;
pub const BAUDS: [u32; 8] = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200];

pub const MODES: [(bool, &str); 2] = [(false, "RTU"), (true, "ASCII")];

pub fn parities() -> [(char, String); 3] {
    [('N', t("parity_none")), ('E', t("parity_even")), ('O', t("parity_odd"))]
}

pub fn read_functions() -> [(u8, String); 4] {
    [(1, t("read_1")), (2, t("read_2")), (3, t("read_3")), (4, t("read_4"))]
}

impl App {
    pub fn show(&mut self, ui: &mut Ui) {
        let colors = self.settings.colors.as_ref().filter(|_| self.settings.custom);
        theme::apply(ui.ctx(), self.settings.dark, colors);
        self.colors_window(ui);
        self.narrow = ui.available_width() < NARROW;
        if self.narrow {
            // Lai pogai var trāpīt ar pirkstu.
            let spacing = ui.spacing_mut();
            spacing.interact_size.y = 38.0;
            spacing.button_padding = egui::vec2(14.0, 9.0);
            spacing.item_spacing = egui::vec2(8.0, 9.0);
        }
        egui::Panel::top("header").frame(theme::panel(ui, palette(ui).bar)).show(ui, |ui| {
            ui.add_space(6.0);
            self.header(ui);
            self.port_bar(ui);
            let row = Layout::left_to_right(Align::Center).with_main_wrap(self.narrow);
            let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, row, |ui| {
                let tab = &mut self.settings.tab;
                ui.selectable_value(tab, Tab::ReadWrite, t("tab_read_write"));
                ui.selectable_value(tab, Tab::Builder, t("tab_builder"));
                ui.selectable_value(tab, Tab::Profiles, t("profiles"));
                ui.selectable_value(tab, Tab::Sensors, t("sensors"));
                ui.selectable_value(tab, Tab::About, t("about"));
                // Šeit, nevis kādā logā, jo logu var aizvilkt prom no skata.
                if self.settings.tab == Tab::Sensors && !self.narrow {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(t("layout_reset")).on_hover_text(t("layout_reset_hint")).clicked() {
                            self.arrange_tiles();
                        }
                        ui.add_space(12.0);
                        let mut percent = self.settings.zoom.all;
                        crate::controls::zoom_buttons(ui, &mut percent, ["+", "%", "−"]);
                        self.zoom_all(percent);
                        ui.weak(t("zoom_all"));
                    });
                }
            });
            ui.add_space(4.0);
        });
        egui::Panel::bottom("status").frame(theme::panel(ui, palette(ui).bar)).show(ui, |ui| {
            ui.add_space(3.0);
            self.sequence_status(ui);
            self.script_status(ui);
            match &self.status {
                Ok(text) => ui.label(text),
                Err(text) => ui.colored_label(palette(ui).red, text),
            };
            ui.add_space(3.0);
        });
        if self.settings.tab != Tab::Builder {
            self.block_edit = None;
        }
        if self.settings.tab == Tab::About {
            egui::CentralPanel::default().show(ui, |ui| {
                ScrollArea::vertical().id_salt("about").auto_shrink(false).show(ui, |ui| self.about_panel(ui));
            });
        } else if self.narrow {
            egui::CentralPanel::default().show(ui, |ui| {
                ScrollArea::vertical().id_salt("page").auto_shrink(false).show(ui, |ui| {
                    if self.settings.tab == Tab::Builder {
                        self.builder_panel(ui);
                        card(ui, |ui| self.result_table(ui));
                    } else if self.settings.tab == Tab::Profiles {
                        self.profiles_panel(ui);
                    } else if self.settings.tab == Tab::Sensors {
                        self.sensors_panel(ui, false);
                    } else {
                        card(ui, |ui| self.read_panel(ui));
                        self.results(ui);
                        card(ui, |ui| self.write_panel(ui));
                        card(ui, |ui| self.stats_panel(ui));
                    }
                    CollapsingHeader::new(t("history")).id_salt("history_header").show(ui, |ui| {
                        if self.settings.tab == Tab::Sensors {
                            self.sensor_log(ui, 220.0);
                        } else {
                            self.history_table(ui, 220.0);
                        }
                    });
                    CollapsingHeader::new(t("line_data")).id_salt("traffic_header").show(ui, |ui| {
                        self.traffic_header(ui);
                        self.traffic_lines(ui, 220.0);
                    });
                });
            });
        } else {
            let lower = palette(ui).lower;
            let traffic = egui::Panel::bottom("traffic").frame(theme::panel(ui, lower));
            traffic.resizable(true).default_size(160.0).show(ui, |ui| {
                ui.visuals_mut().panel_fill = lower;
                let all = ui.available_width();
                if self.settings.tab == Tab::Sensors {
                    let log = egui::Panel::right("sensor_log").resizable(true).default_size(all * 0.5);
                    log.show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add_space(4.0);
                        self.sensor_log(ui, f32::INFINITY);
                    });
                } else {
                    let history = (all * 0.27).max(240.0);
                    egui::Panel::right("history").resizable(true).default_size(history).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add_space(4.0);
                        self.history_table(ui, f32::INFINITY);
                    });
                    let width = (all * 0.36).clamp(450.0, 560.0);
                    egui::Panel::right("last_result").resizable(true).default_size(width).show(ui, |ui| {
                        // Citādi panelis sašaurinās līdz tekstam "nekas nav nolasīts".
                        ui.set_min_width(ui.available_width());
                        ui.add_space(4.0);
                        self.result_table(ui);
                    });
                }
                ui.add_space(4.0);
                self.traffic_header(ui);
                self.traffic_lines(ui, f32::INFINITY);
            });
            if self.settings.tab == Tab::Builder {
                egui::CentralPanel::default().show(ui, |ui| {
                    ScrollArea::vertical().id_salt("builder").auto_shrink(false).show(ui, |ui| {
                        self.builder_panel(ui);
                    });
                });
            } else if self.settings.tab == Tab::Profiles {
                egui::CentralPanel::default().show(ui, |ui| {
                    ScrollArea::vertical().id_salt("profiles").auto_shrink(false).show(ui, |ui| {
                        self.profiles_panel(ui);
                    });
                });
            } else if self.settings.tab == Tab::Sensors {
                egui::CentralPanel::default().show(ui, |ui| {
                    ScrollArea::vertical().id_salt("sensors").auto_shrink(false).show(ui, |ui| {
                        self.sensors_panel(ui, true);
                    });
                });
            } else {
                self.wide_read_write(ui);
            }
        }
        if self.queued.is_some() {
            ui.ctx().request_repaint(); // lai `tick` uzreiz nosūta komandu
        }
    }

    fn wide_read_write(&mut self, ui: &mut Ui) {
        egui::Panel::left("controls").resizable(false).exact_size(330.0).show(ui, |ui| {
            ScrollArea::vertical().id_salt("controls").auto_shrink(false).show(ui, |ui| {
                ui.add_space(6.0);
                card(ui, |ui| self.read_panel(ui));
                card(ui, |ui| self.write_panel(ui));
                card(ui, |ui| self.stats_panel(ui));
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().id_salt("results").auto_shrink(false).show(ui, |ui| {
                self.results(ui);
            });
        });
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("CUK-CUK MODBUS").size(17.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.language_menu(ui);
                self.look_menu(ui);
            });
        });
    }

    /// Atvienotam: porta iestatījumi. Savienotam: tikai īss kopsavilkums.
    fn port_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| match self.connection {
            Connection::Closed => {
                self.port_settings(ui);
                if ui.add(theme::primary(ui, t("connect"))).clicked() {
                    self.connection = Connection::Opening;
                    self.status = Ok(t("status_opening"));
                    let _ = self.commands.send(Command::Open(self.settings.port.clone()));
                }
            }
            Connection::Opening => {
                ui.spinner();
                ui.label(t("status_opening"));
            }
            Connection::Open => {
                let green = palette(ui).green;
                let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, green);
                ui.label(RichText::new(t("connected")).strong().color(green));
                let p = &self.settings.port;
                let details = match p.name.as_str() {
                    SIMULATOR => port_label(&p.name),
                    name => format!("{name}, {}, {}{}{}", p.baud, p.data_bits, p.parity, p.stop_bits),
                };
                ui.weak(details);
                ui.weak(if self.settings.ascii { "ASCII" } else { "RTU" });
                let idle = self.pending.is_none() || self.sensors.running || self.sensors.busy() || self.scan.running();
                if ui.add_enabled(idle, egui::Button::new(t("disconnect"))).clicked() {
                    self.polling = false;
                    self.sensors.stop();
                    self.scan.stop();
                    self.queued = None;
                    self.sequence = None;
                    self.connection = Connection::Closed;
                    let _ = self.commands.send(Command::Close);
                }
            }
        });
    }

    fn port_settings(&mut self, ui: &mut Ui) {
        ui.weak(t("mode"));
        ui.scope(|ui| choice(ui, "mode", &mut self.settings.ascii, &MODES))
            .response
            .on_hover_text(t("mode_hint"));
        let port = &mut self.settings.port;
        ui.weak(t("port"));
        let selected = port_label(&port.name);
        ComboBox::from_id_salt("port").width(110.0).selected_text(selected).show_ui(ui, |ui| {
            for (name, label) in &self.ports {
                let label = if name == SIMULATOR { t("simulator_entry") } else { label.clone() };
                ui.selectable_value(&mut port.name, name.clone(), label);
            }
        });
        if ui.button(t("refresh")).on_hover_text(t("refresh_hint")).clicked() {
            self.ports = list_ports();
        }
        ui.weak(t("baud"));
        choice(ui, "baud", &mut port.baud, &BAUDS.map(|b| (b, b.to_string())));
        ui.weak(t("data_bits"));
        choice(ui, "data", &mut port.data_bits, &[(8, "8"), (7, "7")]);
        ui.weak(t("parity"));
        choice(ui, "parity", &mut port.parity, &parities());
        ui.weak(t("stop_bits"));
        choice(ui, "stop", &mut port.stop_bits, &[(1, "1"), (2, "2")]);
    }

    fn read_panel(&mut self, ui: &mut Ui) {
        ui.heading(t("read"));
        let s = &mut self.settings;
        Grid::new("read").num_columns(2).show(ui, |ui| {
            ui.weak(t("device_id"));
            number(ui, "id", &mut s.id, 1..=254);
            ui.end_row();
            ui.weak(t("function"));
            choice(ui, "function", &mut s.function, &read_functions());
            ui.end_row();
            ui.weak(t("first_register"));
            number(ui, "first_register", &mut s.first_register, 0..=465535);
            ui.end_row();
            ui.weak(t("count"));
            number(ui, "count", &mut s.count, 1..=modbus::max_count(s.function));
            ui.end_row();
            if !modbus::is_bits(s.function) {
                ui.weak(t("data_type"));
                read_format(ui, &mut s.rows, s.count as usize);
                ui.end_row();
            }
        });
        CollapsingHeader::new(t("more_settings")).id_salt("more").show(ui, |ui| {
            Grid::new("read_more").num_columns(2).show(ui, |ui| {
                ui.weak(t("offset")).on_hover_text(t("offset_hint"));
                number(ui, "offset", &mut s.offset, 0..=400001);
                ui.end_row();
                ui.weak(t("timeout"));
                amount(ui, "timeout", &mut s.timeout, 0.05..=30.0, 0.1, " s");
                ui.end_row();
            });
            byte_order(ui, s);
            ui.checkbox(&mut s.remove_echo, t("remove_echo")).on_hover_text(t("remove_echo_hint"));
        });
        let frame = s.read_frame();
        frame_preview(ui, &frame, s.ascii);
        ui.horizontal_wrapped(|ui| {
            let ready = self.can_send() && !self.polling && frame.is_ok();
            if ui.add_enabled(ready, theme::primary(ui, t("read_button"))).clicked()
                && let Ok(frame) = &frame
            {
                self.queued = Some((frame.clone(), Source::Panel));
            }
            let open = self.connection == Connection::Open;
            ui.add_enabled(open, Checkbox::new(&mut self.polling, t("repeat_every")));
            let interval = &mut self.settings.interval;
            amount(ui, "interval", interval, 0.1..=3600.0, 0.1, " s");
        });
    }

    fn write_panel(&mut self, ui: &mut Ui) {
        ui.heading(t("write"));
        let s = &mut self.settings;
        Grid::new("write").num_columns(2).show(ui, |ui| {
            ui.weak(t("data_type"));
            let sizes = [
                (WriteSize::Coil, t("write_coils")),
                (WriteSize::Bits16, t("write_16_bit")),
                (WriteSize::Bits32, t("write_32_bit")),
            ];
            let mut size = s.write_size();
            choice(ui, "write_size", &mut size, &sizes);
            if size != s.write_size() {
                s.set_write_size(size);
            }
            ui.end_row();
            ui.weak(t("function"));
            // Rāda tikai funkcijas, kas izvēlēto izmēru var rakstīt.
            let functions = match size {
                WriteSize::Coil if coil_values(&s.write_values).is_ok_and(|c| c.len() > 1) => {
                    vec![(15, t("write_15"))]
                }
                WriteSize::Coil => vec![(5, t("write_5")), (15, t("write_15"))],
                WriteSize::Bits16 => vec![(6, t("write_6")), (16, t("write_16"))],
                WriteSize::Bits32 => vec![(16, t("write_16"))],
            };
            choice(ui, "write_function", &mut s.write_function, &functions);
            ui.end_row();
            ui.weak(t("register"));
            number(ui, "write_register", &mut s.write_register, 0..=465535);
            ui.end_row();
            ui.weak(t("value"));
            let coils = size == WriteSize::Coil;
            let hint = if coils { t("coil_values_hint") } else { t("values_hint") };
            let values = ui.add(field(&mut s.write_values).desired_width(140.0)).on_hover_text(hint);
            if coils && values.changed() {
                s.fit_coil_function();
            }
            ui.end_row();
        });
        if s.write_size() == WriteSize::Coil {
            ui.weak(t("coil_values_hint"));
        } else {
            ui.label(tf!("write_as", format = s.write_format().name()));
        }
        if s.write_size() == WriteSize::Bits32 {
            ui.weak(t("write_float_hint"));
        }
        let frame = s.write_frame();
        frame_preview(ui, &frame, s.ascii);
        let ready = self.can_send() && frame.is_ok();
        if ui
            .add_enabled(ready, theme::warning(ui, t("write_button")))
            .on_hover_text(t("write_button_hint"))
            .clicked()
            && let Ok(frame) = frame
        {
            self.queued = Some((frame, Source::Panel));
        }
    }

    fn stats_panel(&mut self, ui: &mut Ui) {
        ui.heading(t("statistics"));
        let s = &self.stats;
        ui.label(tf!("statistics_counts", ok = s.ok, failed = s.failed));
        if s.ok > 0 {
            ui.label(tf!(
                "statistics_times",
                last = s.last.round(),
                min = s.min.round(),
                average = (s.sum / s.ok as f64).round(),
                max = s.max.round(),
            ));
        }
        if ui.button(t("statistics_clear")).clicked() {
            self.stats = Stats::default();
        }
    }

    fn results(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading(t("results"));
            ui.checkbox(&mut self.logging, t("write_csv"));
            let path = field(&mut self.settings.log_path).desired_width(200.0);
            ui.add_enabled(!self.logging, path);
        });
        if self.narrow {
            byte_order(ui, &mut self.settings); // platā logā tas ir tabulā blakus līnijas datiem
        }
        let Some(reading) = self.reading.take() else {
            card(ui, |ui| ui.weak(t("no_results")));
            return;
        };
        if modbus::is_bits(reading.function) {
            card(ui, |ui| self.bit_table(ui, &reading));
        } else {
            let values = self.register_values(&reading);
            if values.len() <= MAX_CARDS {
                self.value_cards(ui, &reading, &values);
            } else {
                card(ui, |ui| {
                    ScrollArea::horizontal().id_salt("table_scroll").show(ui, |ui| {
                        self.value_table(ui, &reading, &values);
                    });
                });
            }
        }
        self.reading = Some(reading);
    }

    /// (rindas numurs, vērtība) visām redzamajām rindām.
    fn register_values(&mut self, reading: &Reading) -> Vec<(usize, String)> {
        let count = reading.count as usize;
        let rows = self.settings.rows_mut(reading);
        if rows.len() < count {
            rows.resize_with(count, Row::default);
        }
        (0..count).filter_map(|i| Some((i, self.value(reading, i)?))).collect()
    }

    /// Īsā rezultātu tabula blakus līnijas datiem; datu tipu tajā maina ar bultiņām.
    fn result_table(&mut self, ui: &mut Ui) {
        let reading = self.reading.take();
        let mut zoom = self.settings.zoom.results;
        zoom_header(ui, &mut zoom, |ui| {
            ui.strong(t("results"));
            if reading.as_ref().is_none_or(|r| !modbus::is_bits(r.function)) {
                byte_order(ui, &mut self.settings);
            }
            if let Some(reading) = &reading
                && !modbus::is_bits(reading.function)
                && ui.button(t("clear_notes")).clicked()
            {
                for row in self.settings.rows_mut(reading).iter_mut().take(reading.count as usize) {
                    row.note.clear();
                }
            }
        });
        self.settings.zoom.results = zoom;
        let Some(reading) = reading else {
            ui.weak(t("no_results"));
            return;
        };
        let area = ScrollArea::both().id_salt("result_table").auto_shrink([false, self.narrow]);
        area.show(ui, |ui| {
            zoomed(ui, zoom, |ui| {
                if modbus::is_bits(reading.function) {
                    self.bit_table(ui, &reading);
                } else {
                    let values = self.register_values(&reading);
                    self.compact_table(ui, &reading, &values);
                }
            });
        });
        self.reading = Some(reading);
    }

    /// Iepriekšējie nolasījumi: laiks un gatavas vērtības, jaunākais augšā.
    fn history_table(&mut self, ui: &mut Ui, max_height: f32) {
        let empty = self.history_entries().is_empty();
        let mut zoom = self.settings.zoom.history;
        zoom_header(ui, &mut zoom, |ui| {
            ui.strong(t("history"));
            if ui.add_enabled(!self.history.is_empty(), Button::new(t("clear"))).clicked() {
                self.history.clear();
            }
            let copy = ui.add_enabled(!empty, Button::new(t("copy")));
            if copy.on_hover_text(t("history_copy_hint")).clicked() {
                ui.ctx().copy_text(self.history_for_excel());
                self.status = Ok(tf!("history_copied", count = self.history_entries().len()));
            }
            let can_save = !empty && self.dialog.is_none();
            if ui.add_enabled(can_save, Button::new(t("save_txt"))).clicked() {
                self.pick_text_file(ui.ctx(), self.history_for_file());
            }
        });
        self.settings.zoom.history = zoom;
        zoomed(ui, zoom, |ui| self.history_rows(ui, max_height));
    }

    fn history_rows(&self, ui: &mut Ui, max_height: f32) {
        let zoom = zoom_of(ui);
        let entries = self.history_entries();
        let Some(newest) = entries.first() else {
            ui.weak(t("no_results"));
            return;
        };
        // (rindas numurs, virsraksts, platums)
        let columns: Vec<(usize, String, f32)> = self
            .history_columns(newest)
            .into_iter()
            .take(MAX_HISTORY_COLUMNS)
            .map(|(i, title)| {
                let value = self.value(newest, i).unwrap_or_default();
                let letters = title.chars().count().max(value.chars().count()).min(20);
                (i, title, (letters as f32 * 8.0).max(48.0))
            })
            .collect();
        let height = 20.0 * zoom;
        ScrollArea::horizontal().id_salt("history").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                history_cell(ui, 62.0, RichText::new(t("time")).weak());
                for (_, title, width) in &columns {
                    history_cell(ui, *width, RichText::new(title).weak());
                }
            });
            let rows = ScrollArea::vertical().id_salt("history_rows").max_height(max_height);
            rows.auto_shrink([false, true]).show_rows(ui, height, entries.len(), |ui, range| {
                for n in range {
                    let entry = entries[n];
                    let time = entry.time.get(11..).unwrap_or_default(); // datums ir tikai failā
                    ui.horizontal(|ui| {
                        history_cell(ui, 62.0, RichText::new(time).weak());
                        for (i, _, width) in &columns {
                            let value = self.value(entry, *i).unwrap_or_default();
                            let text = RichText::new(value).size(15.0 * zoom);
                            history_cell(ui, *width, if n == 0 { text.strong() } else { text });
                        }
                    });
                }
            });
        });
    }

    fn compact_table(&mut self, ui: &mut Ui, reading: &Reading, values: &[(usize, String)]) {
        let zoom = zoom_of(ui);
        Grid::new("compact").striped(true).num_columns(5).spacing([14.0 * zoom, 4.0 * zoom]).show(ui, |ui| {
            for title in ["data_type", "register", "bytes", "value", "note"] {
                ui.weak(t(title));
            }
            ui.end_row();
            for (i, value) in values {
                let row = &mut self.settings.rows_mut(reading)[*i];
                // Baitus un nosaukumu ņem pēc tā paša tipa, ar kuru aprēķināta vērtība.
                let format = row.format;
                ui.push_id(i, |ui| format_arrows(ui, "format", &mut row.format));
                ui.label(register_name(reading, *i, format));
                ui.monospace(bytes_of(reading, *i, format));
                ui.horizontal(|ui| {
                    let text = |s: &str| RichText::new(s).size(16.0 * zoom).strong();
                    // FLOAT32 nepareizam tipam mēdz būt desmitiem ciparu; tie izbīdītu piezīmes.
                    match value.char_indices().nth(20) {
                        Some((end, _)) => ui.label(text(&format!("{}...", &value[..end]))).on_hover_text(value),
                        None => ui.label(text(value)),
                    };
                    if !row.unit.is_empty() {
                        ui.label(&row.unit);
                    }
                    if row.scale != 1.0 {
                        ui.weak(format!("(× {})", row.scale)).on_hover_text(t("multiply_by"));
                    }
                });
                ui.add(field(&mut row.note).desired_width(130.0 * zoom));
                ui.end_row();
            }
        });
    }

    fn value_cards(&mut self, ui: &mut Ui, reading: &Reading, values: &[(usize, String)]) {
        let gap = ui.spacing().item_spacing.x;
        let columns = ((ui.available_width() + gap) / (CARD_WIDTH + gap)).max(1.0) as usize;
        for line in values.chunks(columns) {
            ui.columns(columns, |uis| {
                for ((i, value), ui) in line.iter().zip(uis) {
                    ui.push_id(i, |ui| card(ui, |ui| self.value_card(ui, reading, *i, value)));
                }
            });
        }
    }

    fn value_card(&mut self, ui: &mut Ui, reading: &Reading, i: usize, value: &str) {
        let row = &mut self.settings.rows_mut(reading)[i];
        ui.horizontal(|ui| {
            ui.weak(register_name(reading, i, row.format));
            let name = field(&mut row.note).hint_text(t("note"));
            ui.add(name.desired_width(ui.available_width() - 8.0));
        });
        // Gari teksti (BIN, "vajag 2 reģistrus") lielajos burtos kartītē neietilpst.
        let size = if value.chars().count() > 10 { 18.0 } else { 34.0 };
        let text = if row.unit.is_empty() { value.into() } else { format!("{value} {}", row.unit) };
        ui.add_sized(
            [ui.available_width(), 42.0],
            Label::new(RichText::new(text).size(size).strong()).truncate(),
        );
        ui.horizontal_wrapped(|ui| {
            choice(ui, ("format", i), &mut row.format, &Format::ALL.map(|f| (f, f.name())));
            scale(ui, "scale", &mut row.scale);
        });
        ui.label(RichText::new(bytes_of(reading, i, row.format)).monospace().weak());
    }

    fn value_table(&mut self, ui: &mut Ui, reading: &Reading, values: &[(usize, String)]) {
        Grid::new("table").striped(true).num_columns(6).spacing([14.0, 6.0]).show(ui, |ui| {
            for title in ["register", "bytes", "format", "multiply_by", "value", "note"] {
                ui.strong(t(title));
            }
            ui.end_row();
            for (i, value) in values {
                let row = &mut self.settings.rows_mut(reading)[*i];
                ui.label(register_name(reading, *i, row.format));
                ui.monospace(bytes_of(reading, *i, row.format));
                choice(ui, ("format", i), &mut row.format, &Format::ALL.map(|f| (f, f.name())));
                ui.push_id(i, |ui| scale(ui, "scale", &mut row.scale));
                ui.label(RichText::new(value).size(17.0).strong());
                ui.add(field(&mut row.note).desired_width(140.0));
                ui.end_row();
            }
        });
    }

    fn bit_table(&self, ui: &mut Ui, reading: &Reading) {
        let zoom = zoom_of(ui);
        Grid::new("bits").striped(true).num_columns(2).spacing([24.0 * zoom, 6.0 * zoom]).show(ui, |ui| {
            ui.strong(t("register"));
            ui.strong(t("value"));
            ui.end_row();
            for i in 0..reading.count as usize {
                ui.label((reading.first_register + i as u32).to_string());
                let value = self.value(reading, i).unwrap_or_default();
                let text = RichText::new(&value).size(17.0 * zoom).strong();
                ui.label(if value == "1" { text.color(palette(ui).green) } else { text });
                ui.end_row();
            }
        });
    }

    fn traffic_header(&mut self, ui: &mut Ui) {
        let mut zoom = self.settings.zoom.traffic;
        zoom_header(ui, &mut zoom, |ui| {
            if !self.narrow {
                ui.strong(t("line_data")); // telefonā tas jau ir sadaļas nosaukumā
            }
            self.traffic_buttons(ui);
        });
        self.settings.zoom.traffic = zoom;
    }

    fn traffic_buttons(&mut self, ui: &mut Ui) {
        if ui.button(t("clear")).clicked() {
            self.traffic.clear();
        }
        if ui.button(t("copy")).clicked() {
            let text = self.traffic.iter().cloned().collect::<Vec<_>>().join("\r\n");
            ui.ctx().copy_text(text);
        }
    }

    fn traffic_lines(&self, ui: &mut Ui, max_height: f32) {
        let area = ScrollArea::vertical().id_salt("traffic").stick_to_bottom(true);
        area.auto_shrink([false, max_height.is_finite()]).max_height(max_height).show(ui, |ui| {
            let p = palette(ui);
            zoomed(ui, self.settings.zoom.traffic, |ui| {
                for line in &self.traffic {
                    let color = if line.contains("  TX  ") { p.accent } else { p.green };
                    ui.label(RichText::new(line).monospace().color(color));
                }
            });
        });
    }
}

/// Datu tips visām nolasāmajām vērtībām uzreiz; atsevišķai vērtībai to maina pie rezultāta.
fn read_format(ui: &mut Ui, rows: &mut Vec<Row>, count: usize) {
    if rows.len() < count {
        // Jaunas vērtības turpina ar to pašu tipu, kas ir pēdējai.
        let format = rows.last().map_or(Format::I16, |r| r.format);
        rows.resize_with(count, || Row { format, ..Default::default() });
    }
    let rows = &mut rows[..count];
    let same = rows.iter().all(|r| r.format == rows[0].format);
    let before = same.then_some(rows[0].format);
    let mut format = before;
    let name = before.map_or_else(|| t("mixed_types"), |f| f.name().into());
    ComboBox::from_id_salt("read_format").width(60.0).selected_text(name).show_ui(ui, |ui| {
        for option in Format::ALL {
            ui.selectable_value(&mut format, Some(option), option.name());
        }
    });
    if format != before
        && let Some(format) = format
    {
        rows.iter_mut().for_each(|r| r.format = format);
    }
}

/// Šūna 20 punktu augstumā ar nemainīgu platumu (abi mainās līdz ar loga izmēru procentos), lai kolonnas ir taisnas arī tad, kad redzama tikai daļa rindu.
pub fn history_cell(ui: &mut Ui, width: f32, text: RichText) {
    let (width, height) = (width * zoom_of(ui), 20.0 * zoom_of(ui));
    let layout = Layout::left_to_right(Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(width, height), layout, |ui| {
        ui.set_min_width(width);
        ui.add(Label::new(text).truncate());
    });
}

/// `40002` vai 32 bitu vērtībai `40002–40003`.
fn register_name(reading: &Reading, i: usize, format: Format) -> String {
    let first = reading.first_register + i as u32;
    if format.width() == 2 { format!("{first}–{}", first + 1) } else { first.to_string() }
}

fn bytes_of(reading: &Reading, i: usize, format: Format) -> String {
    let end = ((i + format.width()) * 2).min(reading.data.len());
    modbus::hex(&reading.data[i * 2..end])
}

pub fn choice<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut T,
    options: &[(T, impl AsRef<str>)],
) {
    let current = options.iter().find(|(v, _)| v == value).map_or("?", |(_, name)| name.as_ref());
    ComboBox::from_id_salt(id).width(60.0).selected_text(current).show_ui(ui, |ui| {
        for (option, name) in options {
            ui.selectable_value(value, *option, name.as_ref());
        }
    });
}

/// Baitu un vārdu secība; jau nolasītās vērtības pārrēķinās uzreiz.
fn byte_order(ui: &mut Ui, s: &mut Settings) {
    ui.checkbox(&mut s.high_byte_first, t("high_byte_first")).on_hover_text(t("byte_order_hint"));
    ui.checkbox(&mut s.high_word_first, t("high_word_first")).on_hover_text(t("byte_order_hint"));
}

fn frame_preview(ui: &mut Ui, frame: &Result<Vec<u8>, String>, ascii: bool) {
    match frame {
        Ok(frame) => {
            let text = modbus::frame_text(frame, ascii);
            ui.add(Label::new(RichText::new(text).monospace().weak()).wrap())
        }
        Err(error) => ui.colored_label(palette(ui).red, error),
    };
}
