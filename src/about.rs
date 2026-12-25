//! Cilne "Par programmu": izstrādātājs, kontakts un īsi lietošanas nosacījumi.

use crate::theme::card;
use crate::{App, icon, lang::t, tf};
use eframe::egui::{self, CollapsingHeader, Image, Label, RichText, Ui};

const DEVELOPER: &str = "Auzzii";
pub const EMAIL: &str = "atis@casno.lv";

/// Pamācības tēmas: virsraksts un soļi.
const MANUAL: [(&str, &str); 8] = [
    ("manual_start", "manual_start_text"),
    ("manual_search", "manual_search_text"),
    ("manual_many", "manual_many_text"),
    ("manual_profiles", "manual_profiles_text"),
    ("manual_windows", "manual_windows_text"),
    ("manual_history", "manual_history_text"),
    ("manual_write", "manual_write_text"),
    ("manual_trouble", "manual_trouble_text"),
];

/// Tekstā `<atslēga>` aizstāj ar pogas nosaukumu, lai pamācība vienmēr sakrīt ar programmu.
fn with_names(text: &str) -> String {
    let mut parts = text.split('<');
    let mut result = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match part.split_once('>') {
            Some((key, rest)) => {
                let name = t(key);
                result += &format!("\"{}\"{rest}", name.trim_end_matches("..."));
            }
            None => result += part,
        }
    }
    result
}

impl App {
    pub fn about_panel(&mut self, ui: &mut Ui) {
        let logo = self.logo.get_or_insert_with(|| {
            let icon = icon();
            let size = [icon.width as usize, icon.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
            let smooth = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
            ui.ctx().load_texture("logo", image, smooth)
        });
        let image = Image::new(&*logo).fit_to_exact_size(egui::Vec2::splat(if self.narrow { 96.0 } else { 160.0 }));
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(image);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("CUK-CUK MODBUS").size(if self.narrow { 19.0 } else { 26.0 }).strong());
                    ui.weak(tf!("version", version = env!("CARGO_PKG_VERSION")));
                    ui.add(Label::new(t("about_text")).wrap());
                });
            });
        });
        card(ui, |ui| {
            ui.heading(t("developer"));
            ui.label(RichText::new(DEVELOPER).size(17.0).strong());
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to(EMAIL, format!("mailto:{EMAIL}"));
                if ui.button(t("copy")).clicked() {
                    ui.ctx().copy_text(EMAIL.into());
                    self.status = Ok(tf!("email_copied", email = EMAIL));
                }
            });
        });
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading(t("manual"));
            for (i, (title, text)) in MANUAL.into_iter().enumerate() {
                let title = RichText::new(t(title)).size(15.0).strong();
                CollapsingHeader::new(title).id_salt(text).default_open(i == 0).show(ui, |ui| {
                    for (i, step) in t(text).split(" | ").enumerate() {
                        ui.horizontal_top(|ui| {
                            ui.weak(format!("{}.", i + 1));
                            ui.add(Label::new(with_names(step)).wrap());
                        });
                    }
                });
            }
        });
        card(ui, |ui| {
            ui.heading(t("terms"));
            let terms = [
                t("terms_private"),
                t("terms_small"),
                tf!("terms_large", email = EMAIL),
                t("terms_selling"),
                t("terms_warranty"),
            ];
            for text in terms {
                ui.horizontal_top(|ui| {
                    ui.weak("•");
                    ui.add(Label::new(text).wrap());
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang;

    /// Katrs pogas nosaukums pamācībā ir īsts, un visās valodās soļu ir vienādi daudz.
    #[test]
    fn manual_names_only_real_buttons() {
        let (languages, _) = lang::available(std::path::Path::new("nav"));
        let mut steps: Vec<Vec<usize>> = Vec::new();
        for language in &languages {
            lang::select(language);
            for (_, text) in MANUAL {
                for part in t(text).split('<').skip(1) {
                    let key = part.split_once('>').expect("nav aizvērts").0;
                    assert_ne!(t(key), key, "{text}");
                }
                assert!(!with_names(&t(text)).contains(['<', '>']));
            }
            steps.push(MANUAL.iter().map(|(_, text)| t(text).split(" | ").count()).collect());
        }
        assert!(steps.windows(2).all(|pair| pair[0] == pair[1]), "{steps:?}");
        lang::select(&languages[0]);
    }
}
