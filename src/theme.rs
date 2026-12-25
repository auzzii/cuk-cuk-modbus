//! Gaišā un tumšā izskata krāsas un kopīgie loga elementi.

use crate::look::Colors;
use crate::modbus::BlockKind;
use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, Frame, RichText, Stroke, TextEdit, Theme, Ui,
};

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    dark: bool,
    background: Color32,
    /// Loga augša ar cilnēm un stāvokļa rinda.
    pub bar: Color32,
    /// Loga virsraksta josla; tumšajā izskatā tāda pati kā logs.
    band: Color32,
    pub card: Color32,
    /// Apakšējo logu fons.
    pub lower: Color32,
    line: Color32,
    text: Color32,
    muted: Color32,
    field: Color32,
    button: Color32,
    hover: Color32,
    pub accent: Color32,
    on_accent: Color32,
    pub green: Color32,
    pub red: Color32,
    /// Viss, kas maina ierīci.
    pub orange: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const LIGHT: Palette = Palette {
    dark: false,
    background: rgb(0xCFD7DF),
    bar: rgb(0xBAC6D1),
    band: rgb(0xD3E3EC),
    card: rgb(0xF8FAFB),
    lower: rgb(0xF8FAFB),
    line: rgb(0x8E9DAB),
    text: rgb(0x101A24),
    muted: rgb(0x394855),
    field: rgb(0xFFFFFF),
    button: rgb(0xDCE4EB),
    hover: rgb(0xC2D3DF),
    accent: rgb(0x075A78),
    on_accent: rgb(0xFFFFFF),
    green: rgb(0x0E5A2E),
    red: rgb(0x9A1616),
    orange: rgb(0x8A3B00),
};

const DARK: Palette = Palette {
    dark: true,
    background: rgb(0x151B21),
    bar: rgb(0x151B21),
    band: rgb(0x1F2830),
    card: rgb(0x1F2830),
    lower: rgb(0x151B21),
    line: rgb(0x36434F),
    text: rgb(0xE6EDF3),
    muted: rgb(0x9FB0BF),
    field: rgb(0x161D23),
    button: rgb(0x2D3945),
    hover: rgb(0x3A4856),
    accent: rgb(0x4CC2E0),
    on_accent: rgb(0x0C1A20),
    green: rgb(0x5FD08A),
    red: rgb(0xFF8A80),
    orange: rgb(0xF0A35A),
};

/// WCAG spilgtums, no 0.05 (melns) līdz 1.05 (balts).
fn light(c: Color32) -> f64 {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| {
        let v = v as f64 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
}

/// WCAG kontrasts: 4.5 ir mazākais labi salasāmam parastam tekstam.
fn contrast(a: Color32, b: Color32) -> f64 {
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

fn mix(a: Color32, b: Color32, part: f32) -> Color32 {
    let one = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * part).round() as u8;
    Color32::from_rgb(one(a.r(), b.r()), one(a.g(), b.g()), one(a.b(), b.b()))
}

/// Krāsa, kas ir tik tuvu dotajai, cik vien `good` atļauj, ejot uz `end` pusi.
fn toward(color: Color32, end: Color32, good: impl Fn(Color32) -> bool) -> Color32 {
    (0..=50).map(|i| mix(color, end, i as f32 / 50.0)).find(|c| good(*c)).unwrap_or(end)
}

fn solid([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Vai šim tekstam vajag tumšu fonu.
fn wants_dark(text: Color32) -> bool {
    contrast(text, Color32::BLACK) >= contrast(text, Color32::WHITE)
}

/// Fons, uz kura tekstu var izlasīt; der arī lietotāja krāsa, ja tā jau ir laba.
fn behind(text: Color32, fill: Color32) -> Color32 {
    let dark = wants_dark(text);
    let end = if dark { Color32::BLACK } else { Color32::WHITE };
    let good = |c: Color32, least: f64| contrast(text, c) >= least && (light(c) < light(text)) == dark;
    if good(fill, 4.5) {
        return fill;
    }
    // Ja jau jāmaina, tad ar rezervi, lai arī zaļais, sarkanais un oranžais paliktu krāsaini.
    let least = (contrast(text, end) * 0.9).clamp(4.5, 7.0);
    toward(fill, end, |c| good(c, least))
}

/// Kuri foni jāmaina, lai teksts nepazustu (valodas failu atslēgas).
pub fn adjusted(c: &Colors) -> Vec<&'static str> {
    let fills = [
        ("color_background", c.background),
        ("color_window", c.window),
        ("color_title", c.title),
        ("color_bar", c.bar),
    ];
    let text = solid(c.text);
    fills.into_iter().filter(|(_, f)| behind(text, solid(*f)) != solid(*f)).map(|(name, _)| name).collect()
}

/// Gatavā izskata galvenās krāsas, ar ko sākt savu izskatu.
pub fn colors_of(dark: bool) -> Colors {
    let p = if dark { DARK } else { LIGHT };
    let rgb = |c: Color32| [c.r(), c.g(), c.b()];
    Colors {
        background: rgb(p.background),
        bar: rgb(p.bar),
        window: rgb(p.card),
        title: rgb(p.band),
        text: rgb(p.text),
        accent: rgb(p.accent),
    }
}

/// Pilna krāsu kopa no lietotāja sešām krāsām.
fn custom(c: &Colors) -> Palette {
    let text = solid(c.text);
    let dark = wants_dark(text);
    let far = if dark { Color32::WHITE } else { Color32::BLACK };
    let [background, bar, card, band] =
        [c.background, c.bar, c.window, c.title].map(|fill| behind(text, solid(fill)));
    let all = [background, bar, card, band];
    let on_all = |color: Color32, least: f64| all.iter().all(|fill| contrast(color, *fill) >= least);
    // Mazāka prasība nekā tekstam, citādi uz vidēji tumša fona visas trīs kļūtu baltas.
    let signal = |color: Color32| toward(color, far, |c| on_all(c, 3.0));
    let base = if dark { DARK } else { LIGHT };
    let accent = toward(solid(c.accent), far, |a| contrast(a, card) >= 3.0);
    let on_accent = if wants_dark(accent) { Color32::BLACK } else { Color32::WHITE };
    Palette {
        dark,
        background,
        bar,
        band,
        card,
        lower: card,
        line: mix(card, text, 0.4),
        text,
        muted: toward(mix(text, card, 0.3), text, |c| on_all(c, 4.5)),
        field: behind(text, mix(card, if dark { Color32::BLACK } else { Color32::WHITE }, 0.3)),
        button: behind(text, mix(card, text, 0.12)),
        hover: behind(text, mix(card, text, 0.24)),
        accent,
        on_accent,
        green: signal(base.green),
        red: signal(base.red),
        orange: signal(base.orange),
    }
}

fn palette_id() -> egui::Id {
    egui::Id::unique("palette")
}

pub fn palette(ui: &Ui) -> Palette {
    let base = if ui.visuals().dark_mode { DARK } else { LIGHT };
    ui.data(|d| d.get_temp(palette_id())).unwrap_or(base)
}

/// Ieslēdz tumšo, gaišo vai lietotāja izskatu; stilu pārraksta tikai tad, ja kaut kas mainījies.
pub fn apply(ctx: &egui::Context, dark: bool, colors: Option<&Colors>) {
    let p = colors.map_or(if dark { DARK } else { LIGHT }, custom);
    if ctx.data(|d| d.get_temp::<Palette>(palette_id())) != Some(p) {
        ctx.data_mut(|d| d.insert_temp(palette_id(), p));
        install(ctx, &p);
        ctx.request_repaint();
    }
    ctx.set_theme(if p.dark { Theme::Dark } else { Theme::Light });
}

/// Ieliek krāsas programmas stilā.
fn install(ctx: &egui::Context, p: &Palette) {
    ctx.style_mut_of(if p.dark { Theme::Dark } else { Theme::Light }, |style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        let v = &mut style.visuals;
        v.panel_fill = p.background;
        v.window_fill = p.card;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.extreme_bg_color = p.field;
        v.faint_bg_color = p.field;
        v.weak_text_color = Some(p.muted);
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        v.widgets.noninteractive.fg_stroke.color = p.text;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        for (widget, fill) in [
            (&mut v.widgets.inactive, p.button),
            (&mut v.widgets.hovered, p.hover),
            (&mut v.widgets.active, p.hover),
            (&mut v.widgets.open, p.hover),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.fg_stroke.color = p.text;
            widget.corner_radius = CornerRadius::same(6);
        }
        // Teksta laukiem vajag malu, lai tos kartītē varētu pamanīt.
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
    });
}

pub fn card<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let p = palette(ui);
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(8)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contents(ui)
        })
        .inner
}

/// Virsraksta josla loga augšā, lai logus var viegli atšķirt. Sauc loga satura sākumā.
pub fn title_band(ui: &Ui) {
    let p = palette(ui);
    if p.band == p.card {
        return;
    }
    let inside = ui.max_rect();
    let rect = egui::Rect::from_min_max(
        inside.min - egui::vec2(12.0, 12.0),
        egui::pos2(inside.max.x + 12.0, inside.min.y + ui.spacing().interact_size.y + 3.0),
    );
    let round = CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
    ui.painter().rect_filled(rect, round, p.band);
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line));
}

/// Paneļa rāmis ar citu fonu.
pub fn panel(ui: &Ui, fill: Color32) -> Frame {
    Frame::side_top_panel(ui.style()).fill(fill)
}

/// Vienas rindas teksta lauks; telefonā tas ir augstāks, tāpēc tekstu liek vidū.
pub fn field(text: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(text).align(Align2::LEFT_CENTER)
}

/// Galvenā poga: tādas vienā vietā ir tikai viena.
pub fn primary(ui: &Ui, text: String) -> Button<'static> {
    let p = palette(ui);
    Button::new(RichText::new(text).strong().color(p.on_accent)).fill(p.accent)
}

/// Poga, kas maina ierīci.
pub fn warning(ui: &Ui, text: String) -> Button<'static> {
    let p = palette(ui);
    Button::new(RichText::new(text).strong().color(p.orange))
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.orange))
}

/// (fons, teksts) kadra blokam.
pub fn block_colors(ui: &Ui, kind: BlockKind) -> (Color32, Color32) {
    let (light, dark) = match kind {
        BlockKind::Plain => ((0xE4E4E4, 0x2D2D2D), (0x37424C, 0xDCE4EA)),
        BlockKind::Function => ((0xD6E7FA, 0x0C447C), (0x173F66, 0xB9D8F7)),
        BlockKind::Address => ((0xFAE8C8, 0x633806), (0x553A10, 0xFAD79C)),
        BlockKind::Data => ((0xDCEEC8, 0x27500A), (0x2C4A17, 0xCBE7AA)),
        BlockKind::Error => ((0xFAD7D7, 0x791F1F), (0x632424, 0xFBC9C9)),
    };
    let (fill, text) = if ui.visuals().dark_mode { dark } else { light };
    (rgb(fill), rgb(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gaišajā izskatā logs, fons un mala nedrīkst saplūst.
    #[test]
    fn light_windows_stand_out() {
        assert!(contrast(LIGHT.card, LIGHT.background) >= 1.35);
        assert!(contrast(LIGHT.line, LIGHT.card) >= 2.5);
        assert!(contrast(LIGHT.band, LIGHT.card) >= 1.2);
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        check("gaišs", &LIGHT);
        check("tumšs", &DARK);
    }

    fn check(name: &str, p: &Palette) {
        let pairs = [
            ("text", p.text, p.card),
            ("text/button", p.text, p.button),
            ("muted", p.muted, p.card),
            ("text/bar", p.text, p.bar),
            ("text/band", p.text, p.band),
            ("muted/background", p.muted, p.background),
            ("muted/bar", p.muted, p.bar),
            ("green/bar", p.green, p.bar),
            ("red/bar", p.red, p.bar),
            ("green", p.green, p.card),
            ("green/background", p.green, p.background),
            ("red", p.red, p.card),
            ("red/background", p.red, p.background),
            ("orange", p.orange, p.card),
            ("accent", p.accent, p.card),
            ("on_accent", p.on_accent, p.accent),
        ];
        for (pair, a, b) in pairs {
            assert!(contrast(a, b) >= 4.5, "{name} {pair}: {:.1}", contrast(a, b));
        }
        for fill in [p.field, p.hover, p.lower, p.background] {
            assert!(contrast(p.text, fill) >= 4.5, "{name} {fill:?}");
        }
    }

    /// Lai kādas krāsas lietotājs izvēlas, teksts nedrīkst pazust.
    #[test]
    fn custom_colours_never_hide_the_text() {
        let tones = [[0, 0, 0], [255, 255, 255], [118, 118, 118], [255, 0, 0], [255, 230, 0], [10, 40, 160], [60, 200, 90]];
        for text in tones {
            for window in tones {
                for background in tones {
                    for accent in tones {
                        let c = Colors { text, window, title: background, background, bar: window, accent };
                        let p = custom(&c);
                        for fill in [p.card, p.band, p.background, p.bar, p.lower, p.button, p.hover, p.field] {
                            assert!(contrast(p.text, fill) >= 4.5, "{c:?} {fill:?}");
                        }
                        for (color, least) in [(p.muted, 4.5), (p.green, 3.0), (p.red, 3.0), (p.orange, 3.0)] {
                            for fill in [p.card, p.background, p.bar] {
                                assert!(contrast(color, fill) >= least, "{c:?} {color:?} {fill:?}");
                            }
                        }
                        assert!(p.green != p.red && p.red != p.orange && p.green != p.orange, "{c:?}");
                        assert!(contrast(p.on_accent, p.accent) >= 4.5 && contrast(p.accent, p.card) >= 3.0, "{c:?}");
                    }
                }
            }
        }
    }

    /// Ja krāsas ir salasāmas, tās paliek tieši tādas, kādas lietotājs izvēlējies.
    #[test]
    fn good_colours_are_kept() {
        for dark in [true, false] {
            let c = colors_of(dark);
            let p = custom(&c);
            assert!(adjusted(&c).is_empty() && p.dark == dark);
            assert!([p.background, p.card, p.band, p.bar, p.accent] == [c.background, c.window, c.title, c.bar, c.accent].map(solid));
        }
        let same = Colors { window: [230, 237, 243], ..colors_of(true) };
        assert_eq!(adjusted(&same), ["color_window"]);
    }
}
