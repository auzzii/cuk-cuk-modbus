//! Skaitļu lauki: bultiņas uz augšu un uz leju, saraksts ar izvēli un rakstīšana ar tastatūru.

use crate::lang::t;
use crate::modbus::Format;
use eframe::egui::{
    self, Align, DragValue, Id, Label, Layout, Popup, PopupCloseBehavior, Rect, Response, RichText,
    ScrollArea, Sense, Shape, Stroke, Ui, UiBuilder, emath::Numeric, vec2,
};
use std::ops::RangeInclusive;
use std::time::Duration;

/// Cik ilgi bultiņa jātur, līdz skaitlis sāk mainīties pats, un cik bieži tas mainās.
const MIN_ZOOM: u16 = 50;
const MAX_ZOOM: u16 = 200;
const PERCENT_WIDTH: f32 = 42.0;
const HOLD: f64 = 0.4;
const REPEAT: f64 = 0.05;
/// Pēc tik atkārtojumiem solis kļūst desmit reizes lielāks.
const FAST_AFTER: u32 = 30;
const SCALES: [f64; 7] = [0.001, 0.01, 0.1, 1.0, 10.0, 100.0, 1000.0];

/// Vesels skaitlis ar bultiņām un sarakstu.
pub fn number<T: Numeric>(ui: &mut Ui, salt: &str, value: &mut T, range: RangeInclusive<T>) {
    let (low, high) = (range.start().to_f64(), range.end().to_f64());
    let digits = format!("{high:.0}").len();
    let [field, arrows, list] = areas(ui, digits, true);
    let id = ui.scope_id().with(salt);
    text_field(ui, id, field, DragValue::new(value).range(range));
    let now = value.to_f64();
    let picked = pick_from_list(ui, id, list, |ui, fresh| {
        // Garu diapazonu nerāda visu: pietiek ar divsimt skaitļiem ap pašreizējo.
        let (first, last) = if high - low <= 2000.0 {
            (low, high)
        } else {
            let first = ((now / 100.0).floor() * 100.0).max(low);
            (first, (first + 199.0).min(high))
        };
        let height = ui.spacing().interact_size.y;
        let mut area = ScrollArea::vertical().max_height(240.0);
        if fresh {
            let line = height + ui.spacing().item_spacing.y;
            area = area.vertical_scroll_offset((((now - first) as f32 - 3.0) * line).max(0.0));
        }
        let mut picked = None;
        area.show_rows(ui, height, (last - first) as usize + 1, |ui, rows| {
            for i in rows {
                let option = first + i as f64;
                if list_entry(ui, height, option == now, option.to_string()) {
                    picked = Some(option);
                }
            }
        });
        picked
    });
    let steps = arrow_steps(ui, id, arrows);
    let new = picked.unwrap_or(now + steps).clamp(low, high);
    if new != now {
        *value = T::from_f64(new);
    }
}

/// Laiks vai cits daļskaitlis ar bultiņām; `step` ir vienas bultiņas solis.
pub fn amount<T: Numeric>(
    ui: &mut Ui,
    salt: &str,
    value: &mut T,
    range: RangeInclusive<T>,
    step: f64,
    suffix: &str,
) {
    let (low, high) = (range.start().to_f64(), range.end().to_f64());
    let digits = 4.max(format!("{high:.0}").len()) + suffix.len();
    let [field, arrows, _] = areas(ui, digits, false);
    let id = ui.scope_id().with(salt);
    text_field(ui, id, field, DragValue::new(value).range(range).max_decimals(3).suffix(suffix));
    let steps = arrow_steps(ui, id, arrows);
    if steps != 0.0 {
        // Noapaļo, citādi pēc vairākiem soļiem sakrājas 0.30000000000000004.
        let new = ((value.to_f64() + steps * step) * 1000.0).round() / 1000.0;
        *value = T::from_f64(new.clamp(low, high));
    }
}

/// Reizinātājs: raksta ar tastatūru vai izvēlas no saraksta.
pub fn scale(ui: &mut Ui, salt: &str, value: &mut f64) {
    let height = ui.spacing().interact_size.y;
    let field = vec2(54.0 + ui.spacing().button_padding.x * 2.0, height);
    let (rect, _) = ui.allocate_exact_size(field + vec2(2.0 + height * 0.85, 0.0), Sense::hover());
    let id = ui.scope_id().with(salt);
    let drag = DragValue::new(value).max_decimals(6).prefix("× ");
    text_field(ui, id, Rect::from_min_size(rect.min, field), drag)
        .on_hover_text(t("multiply_by"));
    let list = Rect::from_min_max(egui::pos2(rect.min.x + field.x + 2.0, rect.min.y), rect.max);
    let now = *value;
    let picked = pick_from_list(ui, id, list, |ui, _| {
        SCALES.into_iter().filter(|s| list_entry(ui, height, *s == now, s.to_string())).last()
    });
    *value = picked.unwrap_or(now);
}

/// Apakšējā loga virsraksta rinda: `contents` pa kreisi, izmēra maiņa procentos labajā stūrī.
/// Šaurā logā izmēra maiņa ir aiz `contents`, lai nekas nepārklājas.
pub fn zoom_header(ui: &mut Ui, percent: &mut u16, contents: impl FnOnce(&mut Ui)) {
    let height = ui.spacing().interact_size.y;
    let left = ui.available_width() - 2.0 * height - PERCENT_WIDTH - 28.0;
    if left < 150.0 {
        ui.horizontal_wrapped(|ui| {
            contents(ui);
            zoom_buttons(ui, percent, ["−", "%", "+"]);
        });
        return;
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(left, height), |ui| ui.horizontal_wrapped(contents));
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            ui.add_space(6.0); // pie malas ir vieta, aiz kuras velk loga platumu
            zoom_buttons(ui, percent, ["+", "%", "−"]);
        });
    });
}

pub fn zoom_buttons(ui: &mut Ui, percent: &mut u16, order: [&str; 3]) {
    let height = ui.spacing().interact_size.y;
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.spacing_mut().button_padding.x = 0.0;
    let before = *percent;
    for part in order {
        if part == "%" {
            let label = Label::new(format!("{before} %")).selectable(false).sense(Sense::click());
            let label = ui.add_sized([PERCENT_WIDTH, height], label);
            if label.on_hover_text(t("zoom_reset")).double_clicked() {
                *percent = 100;
            }
            continue;
        }
        let (on, next, hint) = if part == "+" {
            (before < MAX_ZOOM, (before / 10 * 10 + 10).min(MAX_ZOOM), t("zoom_in"))
        } else {
            (before > MIN_ZOOM, (before.div_ceil(10) * 10).saturating_sub(10).max(MIN_ZOOM), t("zoom_out"))
        };
        let button = egui::Button::new(part).min_size(vec2(height, height));
        if ui.add_enabled(on, button).on_hover_text(hint).clicked() {
            *percent = next;
        }
    }
    if *percent != before {
        ui.ctx().request_repaint();
    }
}

/// Zīmē saturu samazinātu vai palielinātu. Skaitļiem, kas nav stilā, jāreizina ar `zoom_of`.
pub fn zoomed<R>(ui: &mut Ui, percent: u16, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let zoom = percent.clamp(MIN_ZOOM, MAX_ZOOM) as f32 / 100.0;
    ui.scope(|ui| {
        let style = ui.style_mut();
        style.text_styles.values_mut().for_each(|font| font.size *= zoom);
        style.spacing.item_spacing *= zoom;
        style.spacing.button_padding *= zoom;
        style.spacing.interact_size *= zoom;
        contents(ui)
    })
    .inner
}

/// Cik reižu teksts šeit ir lielāks par parasto.
pub fn zoom_of(ui: &Ui) -> f32 {
    let body = egui::TextStyle::Body;
    body.resolve(ui.style()).size / egui::style::default_text_styles()[&body].size
}

/// Datu tips ar bultiņām uz augšu un uz leju; pēc pēdējā tipa atkal nāk pirmais.
pub fn format_arrows(ui: &mut Ui, salt: &str, format: &mut Format) {
    let height = ui.spacing().interact_size.y;
    let wide = height * 0.9;
    let (rect, _) = ui.allocate_exact_size(vec2(wide + (8.0 + 62.0) * zoom_of(ui), height), Sense::hover());
    let arrows = Rect::from_min_size(rect.min, vec2(wide, height));
    let id = ui.scope_id().with(salt);
    let count = Format::ALL.len();
    let now = Format::ALL.iter().position(|f| f == format).unwrap_or(0);
    let (up, down) = halves(arrows);
    let before = *format;
    if arrow(ui, id.with("up"), up, true, t("format_previous")).clicked() {
        *format = Format::ALL[(now + count - 1) % count];
    }
    if arrow(ui, id.with("down"), down, false, t("format_next")).clicked() {
        *format = Format::ALL[(now + 1) % count];
    }
    if *format != before {
        // Kolonnu platumus tabula zina tikai no iepriekšējās reizes, tāpēc zīmē vēlreiz.
        ui.ctx().request_discard("datu tips");
    }
    // Vienāds platums, lai tabula nelēkā, kad tips mainās.
    let name = rect.with_min_x(rect.min.x + wide + 8.0 * zoom_of(ui));
    let layout = Layout::left_to_right(Align::Center);
    ui.new_child(UiBuilder::new().id_salt(id.with("name")).max_rect(name).layout(layout))
        .add(Label::new(RichText::new(format.name()).strong()).selectable(false));
}

/// Vieta laukam, bultiņām un saraksta pogai.
fn areas(ui: &mut Ui, digits: usize, list: bool) -> [Rect; 3] {
    let height = ui.spacing().interact_size.y;
    let field = (digits as f32 * 8.5 + ui.spacing().button_padding.x * 2.0).max(44.0);
    let button = height * 0.85;
    let total = field + 2.0 + button + if list { 2.0 + button } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(total, height), Sense::hover());
    let part = |x: f32, width: f32| {
        Rect::from_min_size(rect.min + vec2(x, 0.0), vec2(width, height))
    };
    [part(0.0, field), part(field + 2.0, button), part(field + 4.0 + button, button)]
}

/// Lauks, kurā pēc klikšķa raksta. Vilkšanu ar peli izslēdz, lai skaitlis nemainās nejauši.
fn text_field(ui: &mut Ui, id: Id, rect: Rect, drag: DragValue<'_>) -> Response {
    let layout = Layout::centered_and_justified(egui::Direction::LeftToRight);
    ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(layout))
        .add(drag.speed(0.0).custom_formatter(|n, _| short(n)))
        .on_hover_cursor(egui::CursorIcon::Text)
}

/// Skaitlis bez liekām nullēm galā: `0.1`, nevis `0.100000`.
fn short(n: f64) -> String {
    ((n * 1e6).round() / 1e6).to_string()
}

fn halves(rect: Rect) -> (Rect, Rect) {
    rect.split_top_bottom_at_fraction(0.5)
}

/// Par cik soļiem mainīt skaitli: viens klikšķis ir viens solis, turot tas atkārtojas.
fn arrow_steps(ui: &mut Ui, id: Id, rect: Rect) -> f64 {
    let (up, down) = halves(rect);
    let up = arrow(ui, id.with("up"), up, true, t("increase"));
    let down = arrow(ui, id.with("down"), down, false, t("decrease"));
    repeated(ui, &up) - repeated(ui, &down)
}

fn repeated(ui: &Ui, response: &Response) -> f64 {
    let id = response.id.with("held");
    let now = ui.input(|i| i.time);
    // (kad atkārtot nākamreiz, cik reižu jau atkārtots)
    let held: Option<(f64, u32)> = ui.data(|d| d.get_temp(id));
    if response.is_pointer_button_down_on() {
        let (next, times) = held.unwrap_or((now + HOLD, 0));
        let due = now >= next;
        let state = if due { (now + REPEAT, times + 1) } else { (next, times) };
        ui.data_mut(|d| d.insert_temp(id, state));
        ui.ctx().request_repaint_after(Duration::from_secs_f64(REPEAT));
        return if !due {
            0.0
        } else if times >= FAST_AFTER {
            10.0
        } else {
            1.0
        };
    }
    ui.data_mut(|d| d.remove::<(f64, u32)>(id));
    let already = held.is_some_and(|(_, times)| times > 0);
    if response.clicked() && !already { 1.0 } else { 0.0 }
}

/// Maza trīsstūra poga. Trīsstūri zīmē pats, jo programmas fontā bultiņu nav.
fn arrow(ui: &mut Ui, id: Id, rect: Rect, up: bool, name: String) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let info = || egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone());
    response.widget_info(info);
    let visuals = ui.style().interact(&response);
    ui.painter().rect_filled(rect.shrink(0.5), 3.0, visuals.weak_bg_fill);
    let (center, wide) = (rect.center(), (rect.height() * 0.4).min(5.5));
    let tall = if up { -wide * 0.55 } else { wide * 0.55 };
    let points = vec![
        center + vec2(-wide, -tall),
        center + vec2(wide, -tall),
        center + vec2(0.0, tall),
    ];
    ui.painter().add(Shape::convex_polygon(points, visuals.fg_stroke.color, Stroke::NONE));
    response.on_hover_text(name)
}

/// Poga, kas atver sarakstu. `contents` saņem, vai saraksts tikko atvērts.
fn pick_from_list(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    contents: impl FnOnce(&mut Ui, bool) -> Option<f64>,
) -> Option<f64> {
    let button = arrow(ui, id.with("list"), rect, false, t("choose_from_list"));
    let open_id = id.with("was_open");
    let was_open = ui.data(|d| d.get_temp(open_id)).unwrap_or(false);
    let shown = Popup::menu(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let picked = contents(ui, !was_open);
            if picked.is_some() {
                ui.close();
            }
            picked
        });
    ui.data_mut(|d| d.insert_temp(open_id, shown.is_some()));
    shown.and_then(|s| s.inner)
}

fn list_entry(ui: &mut Ui, height: f32, selected: bool, text: String) -> bool {
    let entry = egui::Button::selectable(selected, text).min_size(vec2(76.0, height));
    ui.add(entry).clicked()
}
