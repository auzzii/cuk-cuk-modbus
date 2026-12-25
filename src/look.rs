//! Paša lietotāja izskats: dažas galvenās krāsas, no kurām programma izveido pārējās.

use crate::lang::t;
use crate::theme::{self, field};
use crate::{App, tf};
use eframe::egui::{self, Align2, ComboBox, Grid, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Colors {
    pub background: [u8; 3],
    pub bar: [u8; 3],
    pub window: [u8; 3],
    pub title: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
}

impl Default for Colors {
    fn default() -> Self {
        theme::colors_of(true)
    }
}

impl Colors {
    fn parts(&mut self) -> [(String, &mut [u8; 3]); 6] {
        [
            (t("color_text"), &mut self.text),
            (t("color_background"), &mut self.background),
            (t("color_window"), &mut self.window),
            (t("color_title"), &mut self.title),
            (t("color_bar"), &mut self.bar),
            (t("color_accent"), &mut self.accent),
        ]
    }
}

fn to_hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

fn from_hex(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().trim_start_matches('#');
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(text, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

/// Krāsas kods, ko var ierakstīt ar tastatūru. Kamēr raksta, nepabeigtu kodu neaiztiek.
fn hex_field(ui: &mut Ui, name: &str, color: &mut [u8; 3]) {
    let id = ui.scope_id().with(("hex", name));
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| to_hex(*color));
    let response = ui.add(field(&mut text).desired_width(70.0));
    if response.changed() && let Some(new) = from_hex(&text) {
        *color = new;
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
}

impl App {
    /// Tumšs, gaišs vai paša lietotāja izskats; pēdējais uzreiz atver krāsu logu.
    pub fn look_menu(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        let name = |custom, dark| t(if custom { "theme_custom" } else if dark { "theme_dark" } else { "theme_light" });
        let menu = ComboBox::from_id_salt("look").width(80.0).selected_text(name(s.custom, s.dark));
        let menu = menu.show_ui(ui, |ui| {
            for dark in [true, false] {
                if ui.selectable_label(!s.custom && s.dark == dark, name(false, dark)).clicked() {
                    (s.custom, s.dark) = (false, dark);
                    self.colors_open = false;
                }
            }
            if ui.selectable_label(s.custom, format!("{}...", t("theme_custom"))).clicked() {
                s.colors.get_or_insert_with(|| theme::colors_of(s.dark));
                s.custom = true;
                self.colors_open = true;
            }
        });
        menu.response.on_hover_text(t("theme_hint"));
    }

    pub fn colors_window(&mut self, ui: &mut Ui) {
        if !self.colors_open {
            return;
        }
        let colors = self.settings.colors.get_or_insert_default();
        let window = egui::Window::new(t("colors_title")).id(egui::Id::unique("colors"));
        let window = window.pivot(Align2::RIGHT_TOP).default_pos(ui.max_rect().right_top() + egui::vec2(-8.0, 44.0));
        window.open(&mut self.colors_open).resizable(false).collapsible(false).show(ui, |ui| {
            ui.set_max_width(300.0);
            ui.weak(t("colors_hint"));
            Grid::new("colors").num_columns(3).show(ui, |ui| {
                for (name, color) in colors.parts() {
                    ui.label(&name);
                    ui.color_edit_button_srgb(color);
                    hex_field(ui, &name, color);
                    ui.end_row();
                }
            });
            let changed = theme::adjusted(colors);
            if !changed.is_empty() {
                let names: Vec<String> = changed.into_iter().map(t).collect();
                let text = tf!("colors_adjusted", names = names.join(", "));
                ui.colored_label(theme::palette(ui).orange, text);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(t("colors_start"));
                for (dark, name) in [(true, "theme_dark"), (false, "theme_light")] {
                    if ui.button(t(name)).clicked() {
                        *colors = theme::colors_of(dark);
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_codes() {
        assert_eq!(from_hex("#1b7A43"), Some([0x1B, 0x7A, 0x43]));
        assert_eq!(from_hex(&to_hex([0, 9, 255])), Some([0, 9, 255]));
        assert!(["", "12345", "+12345", "zzzzzz", "āāā"].iter().all(|bad| from_hex(bad).is_none()));
    }
}
