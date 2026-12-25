//! Cilnes "Sensori" logi, ko lietotājs var pārbīdīt un kuru izmēru var mainīt.
//!
//! Kamēr neviens nav aiztikts, tie sakārtojas paši. Pirmā pārbīde iegaumē visu logu vietas
//! iestatījumos, tāpēc pārējie paliek, kur bija, arī pēc programmas aizvēršanas.
//!
//! Logi nekad nepārklājas: velkamais pārējos pabīda malā vai uz leju. Teksts nepazūd: mazinot
//! logu, burti sarūk līdz 80 %, un par saturu mazāks logs nekļūst.

use crate::App;
use crate::theme::{card, palette, title_band};
use eframe::egui::{self, CursorIcon, Id, Pos2, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const GAP: f32 = 8.0;
/// Cik tuvu cita loga malai pievelk.
const SNAP: f32 = 10.0;
const SMALLEST: Vec2 = vec2(230.0, 60.0);
/// Līdz cik procentiem burti sarūk paši; mazākus var izvēlēties tikai lietotājs.
const SMALLEST_TEXT: u16 = 80;

/// Loga vieta, kādu izvēlējās lietotājs. Uz ekrāna logs var būt augstāks, ja saturs to prasa.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub key: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Place {
    fn new(key: &str, rect: Rect) -> Self {
        Self { key: key.into(), x: rect.min.x, y: rect.min.y, w: rect.width(), h: rect.height() }
    }

    fn rect(&self) -> Rect {
        Rect::from_min_size(pos2(self.x, self.y), vec2(self.w, self.h))
    }
}

/// Logs, ko lietotājs tagad velk vai kam maina izmēru.
struct Active {
    key: String,
    corner: bool,
    start: Rect,
    /// Izmērs, ko rāda pele; logs var būt lielāks, ja saturs neietilpst.
    target: Vec2,
    /// Platums, zem kura saturs vairs neietilpst.
    floor: f32,
    /// Līdz cik procentiem burti drīkst atkal izaugt.
    most: u16,
    /// Procenti, kas neietilpa, un izmērs, kurā tas notika.
    refused: Option<(u16, Vec2)>,
    released: bool,
    settled: bool,
}

#[derive(Default)]
pub struct State {
    pub free: bool,
    origin: Pos2,
    width: f32,
    /// Kur logi ir šajā un kur bija iepriekšējā kadrā, no satura sākuma.
    rects: HashMap<String, Rect>,
    before: HashMap<String, Rect>,
    /// Kur logus zīmēt, kad lietotājs tos ir pārbīdījis.
    shown: HashMap<String, Rect>,
    /// Augstums, ko prasa saturs.
    need: HashMap<String, f32>,
    active: Option<Active>,
}

impl State {
    pub fn begin(&mut self, ui: &Ui, free: bool) {
        self.free = free;
        self.origin = ui.max_rect().min;
        self.width = ui.available_width();
        self.before = std::mem::take(&mut self.rects);
    }

    #[cfg(test)]
    pub fn screen_rect(&self, key: &str) -> Option<Rect> {
        self.rects.get(key).map(|r| r.translate(self.origin.to_vec2()))
    }
}

/// Tuvākā mala, ja tā ir pavisam blakus.
fn snap(value: f32, edges: impl Iterator<Item = f32>) -> f32 {
    let near = edges.filter(|e| (e - value).abs() <= SNAP);
    near.min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs())).unwrap_or(value)
}

fn hits<'a>(rect: Rect, others: impl IntoIterator<Item = &'a Rect>) -> Option<Rect> {
    others.into_iter().find(|o| o.shrink(0.5).intersects(rect.shrink(0.5))).copied()
}

/// Izkārto tā, lai nekas nepārklājas. `fixed` paliek savā vietā, un pārējie atkāpjas malā, ja tur
/// ir brīvs, citādi uz leju; bez tā apakšējie tikai noslīd zem augšējiem.
fn settle(tiles: &mut [(String, Rect)], fixed: Option<&str>, width: f32) {
    for (_, rect) in tiles.iter_mut() {
        let size = vec2(rect.width().min(width.max(SMALLEST.x)), rect.height());
        let x = rect.min.x.min(width - size.x).max(0.0);
        *rect = Rect::from_min_size(pos2(x, rect.min.y.max(0.0)), size);
    }
    tiles.sort_by(|(a, r), (b, q)| {
        let first = |key: &str| Some(key) != fixed;
        first(a).cmp(&first(b)).then(r.min.y.total_cmp(&q.min.y)).then(r.min.x.total_cmp(&q.min.x))
    });
    for i in 1..tiles.len() {
        let rect = tiles[i].1;
        let placed: Vec<Rect> = tiles[..i].iter().map(|t| t.1).collect();
        let Some(hit) = hits(rect, &placed) else { continue };
        let sides = [hit.max.x + GAP, hit.min.x - GAP - rect.width()].map(|x| rect.translate(vec2(x - rect.min.x, 0.0)));
        let free = |r: &Rect| {
            let others = tiles.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, t)| &t.1);
            r.min.x >= 0.0 && r.max.x <= width + 0.5 && hits(*r, others).is_none()
        };
        let away = |r: &Rect| (r.min.x - rect.min.x).abs();
        let side = sides.into_iter().filter(free).min_by(|a, b| away(a).total_cmp(&away(b)));
        tiles[i].1 = side.filter(|_| fixed.is_some()).unwrap_or_else(|| {
            let mut rect = rect;
            while let Some(hit) = hits(rect, &placed) {
                rect = rect.translate(vec2(0.0, hit.max.y + GAP - rect.min.y));
            }
            rect
        });
    }
}

impl App {
    fn place(&mut self, key: &str) -> Option<&mut Place> {
        self.settings.layout.iter_mut().find(|p| p.key == key)
    }

    /// Loga burtu izmērs procentos.
    pub fn percent(&self, key: &str) -> u16 {
        let zoom = &self.settings.zoom;
        match key {
            "sensors" => zoom.sensors,
            "scan_title" => zoom.scan,
            "scan_found" => zoom.found,
            _ => self.settings.tile_zoom.get(key).copied().unwrap_or(zoom.all),
        }
    }

    pub fn set_percent(&mut self, key: &str, percent: u16) {
        let zoom = &mut self.settings.zoom;
        match key {
            "sensors" => zoom.sensors = percent,
            "scan_title" => zoom.scan = percent,
            "scan_found" => zoom.found = percent,
            _ => drop(self.settings.tile_zoom.insert(key.into(), percent)),
        }
    }

    /// Visiem logiem viens burtu izmērs; arī paši logi sarūk vai izaug tikpat reižu.
    pub fn zoom_all(&mut self, percent: u16) {
        let zoom = &mut self.settings.zoom;
        if percent == zoom.all {
            return;
        }
        let times = percent as f32 / zoom.all.max(1) as f32;
        zoom.all = percent;
        for one in [&mut zoom.sensors, &mut zoom.scan, &mut zoom.found, &mut zoom.traffic, &mut zoom.history] {
            *one = percent;
        }
        self.settings.tile_zoom.clear();
        self.tiles.active = None;
        // Vecais satura augstums vairs neder; pareizo izmēra šajā kadrā.
        self.tiles.need.clear();
        for place in &mut self.settings.layout {
            (place.x, place.y) = (place.x * times, place.y * times);
            (place.w, place.h) = (place.w * times, place.h * times);
        }
    }

    /// Saliek visus logus sākuma kārtībā; sarukušie burti atkal ir kopējā izmērā.
    pub fn arrange_tiles(&mut self) {
        self.settings.layout.clear();
        self.tiles.active = None;
        let zoom = &mut self.settings.zoom;
        let all = zoom.all;
        let top = [&mut zoom.sensors, &mut zoom.scan, &mut zoom.found];
        for percent in top.into_iter().chain(self.settings.tile_zoom.values_mut()) {
            *percent = (*percent).max(all);
        }
    }

    /// Izvēlas vietu jauniem logiem un izrēķina, kur šajā kadrā zīmēt visus.
    /// `tiles`: redzamie logi ar platumu un aptuveno augstumu.
    pub fn place_tiles(&mut self, tiles: &[(String, f32, f32)]) {
        let width = self.tiles.width;
        let size = |app: &Self, p: &Place| {
            let guess = tiles.iter().find(|t| t.0 == p.key).map_or(0.0, |t| t.2);
            let need = app.tiles.need.get(&p.key).copied().unwrap_or(if p.h > 0.0 { 0.0 } else { guess });
            Rect::from_min_size(pos2(p.x, p.y), vec2(p.w, p.h.max(need)))
        };
        let current = |app: &Self| -> Vec<(String, Rect)> {
            let shown = app.settings.layout.iter().filter(|p| tiles.iter().any(|t| t.0 == p.key));
            shown.map(|p| (p.key.clone(), size(app, p))).collect()
        };
        for (key, w, h) in tiles {
            if key == "scan_found" && !self.tiles.before.contains_key(key) {
                continue; // tam vieta ir blakus meklēšanai
            }
            if self.place(key).is_some() {
                continue;
            }
            let taken: Vec<Rect> = current(self).into_iter().map(|t| t.1).collect();
            let mut spots = vec![Pos2::ZERO];
            for y in taken.iter().map(|r| r.max.y + GAP).chain([0.0]) {
                spots.extend(taken.iter().map(|r| r.max.x + GAP).chain([0.0]).map(|x| pos2(x, y)));
            }
            spots.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
            let fits = |spot: &&Pos2| {
                let rect = Rect::from_min_size(**spot, vec2(*w, *h));
                (spot.x == 0.0 || rect.max.x <= width) && hits(rect, &taken).is_none()
            };
            let spot = spots.iter().find(fits).copied().unwrap_or_default();
            self.settings.layout.push(Place::new(key, Rect::from_min_size(spot, vec2(*w, 0.0))));
        }
        let opened = tiles.iter().any(|t| t.0 == "scan_found") && !self.tiles.before.contains_key("scan_found");
        if opened {
            self.place_found();
        }
        let active = self.tiles.active.as_ref().map(|a| a.key.clone());
        let fixed = if opened { Some("scan_found".to_string()) } else { active };
        let mut shown = current(self);
        settle(&mut shown, fixed.as_deref(), width);
        // Vilkšana ir galā: iegaumē arī to, kur atkāpās pārējie.
        let done = self.tiles.active.as_ref().is_some_and(|a| a.released && a.settled);
        if done || opened {
            for (key, rect) in &shown {
                if let Some(place) = self.place(key) {
                    (place.x, place.y) = (rect.min.x, rect.min.y);
                }
            }
        }
        if done {
            self.tiles.active = None;
        }
        self.tiles.shown = shown.into_iter().collect();
    }

    /// "Atrastie ID" atveras blakus meklēšanai, nevis lapas apakšā.
    fn place_found(&mut self) {
        let width = self.tiles.width;
        let Some(scan) = self.place("scan_title").map(|p| p.rect()) else { return };
        // Ja lietotājs to jau ir nolicis blakus, tur tas arī paliek.
        let near = scan.expand(GAP + 2.0);
        if self.place("scan_found").is_some_and(|p| near.intersects(p.rect())) {
            return;
        }
        let right = width - scan.max.x - GAP;
        let half = (scan.width() - GAP) / 2.0;
        let (x, y, w) = if right >= 250.0 {
            (scan.max.x + GAP, scan.min.y, right.min(scan.width()))
        } else if half >= 250.0 {
            if let Some(place) = self.place("scan_title") {
                place.w = half;
            }
            (scan.min.x + half + GAP, scan.min.y, half)
        } else if scan.min.x >= 250.0 + GAP {
            let w = (scan.min.x - GAP).min(330.0);
            (scan.min.x - GAP - w, scan.min.y, w)
        } else {
            (scan.min.x, scan.max.y + GAP, scan.width())
        };
        self.settings.layout.retain(|p| p.key != "scan_found");
        let rect = Rect::from_min_size(pos2(x, y), vec2(w, scan.height()));
        self.settings.layout.push(Place::new("scan_found", rect));
    }

    /// Viens logs: velk aiz jebkuras tukšas vietas, izmēru maina aiz labā apakšējā stūra.
    pub fn tile(&mut self, ui: &mut Ui, key: &str, view: impl FnOnce(&mut Self, &mut Ui)) {
        let origin = self.tiles.origin.to_vec2();
        let placed = self.tiles.free && !self.settings.layout.is_empty();
        let shown = if placed { self.tiles.shown.get(key).copied() } else { None };
        // Pirms satura, lai pogas un lauki būtu virs vilkšanas vietas.
        let before = shown.or(self.tiles.before.get(key).copied()).filter(|_| self.tiles.free);
        if let Some(rect) = before {
            self.grip(ui, key, rect.translate(origin), false);
        }
        let rect = match shown {
            None => ui.push_id(key, |ui| card(ui, |ui| {
                title_band(ui);
                view(self, ui)
            })).response.rect,
            Some(rect) => {
                let rect = rect.translate(origin);
                let mut child = ui.new_child(UiBuilder::new().scope_id(Id::unique(("tile", key))).max_rect(rect));
                let mut need = Vec2::ZERO;
                card(&mut child, |ui| {
                    let margin = 2.0 * (ui.max_rect().min.x - rect.min.x);
                    title_band(ui);
                    view(self, ui);
                    need = ui.min_rect().size() + Vec2::splat(margin);
                    let height = (rect.height() - margin).max(0.0);
                    ui.expand_to_include_rect(Rect::from_min_size(ui.min_rect().min, vec2(0.0, height)));
                });
                self.fit(ui, key, rect.width(), need);
                let rect = child.min_rect();
                ui.expand_to_include_rect(rect);
                rect
            }
        };
        self.tiles.rects.insert(key.into(), rect.translate(-origin));
        if self.tiles.free {
            self.grip(ui, key, rect, true);
        }
    }

    /// Salīdzina saturu ar logu: mainot izmēru, pielāgo burtus, citādi logs izaug līdz saturam.
    fn fit(&mut self, ui: &Ui, key: &str, width: f32, need: Vec2) {
        let wide = need.x > width + 1.0;
        let known = self.tiles.need.insert(key.into(), need.y);
        if known.is_none_or(|h| (h - need.y).abs() > 0.5) {
            ui.ctx().request_repaint();
        }
        if wide && let Some(place) = self.place(key) {
            place.w = need.x;
            ui.ctx().request_repaint();
        }
        let percent = self.percent(key);
        let Some(active) = self.tiles.active.as_mut().filter(|a| a.key == key) else { return };
        if !active.corner {
            active.settled = true;
            return;
        }
        if wide {
            active.floor = need.x;
        }
        let target = active.target;
        let mut next = percent;
        if need.y > target.y + 0.5 || wide || target.x < active.floor {
            if percent > SMALLEST_TEXT {
                active.refused = Some((percent, target));
                next = (percent - 1).div_euclid(10).saturating_mul(10).max(SMALLEST_TEXT);
            }
        } else if percent < active.most {
            let larger = (percent / 10 * 10 + 10).min(active.most);
            let refused = active.refused.is_some_and(|(p, size)| {
                p <= larger && target.x < size.x + 4.0 && target.y < size.y + 4.0
            });
            if !refused && need.y * larger as f32 / percent as f32 <= target.y {
                next = larger;
            }
        }
        active.settled = next == percent;
        if next != percent {
            active.floor = 0.0;
            self.set_percent(key, next);
            if let Some(place) = self.place(key) {
                place.w = target.x;
            }
            ui.ctx().request_repaint();
        }
    }

    fn grip(&mut self, ui: &Ui, key: &str, rect: Rect, corner: bool) {
        let size = vec2(16.0, 16.0);
        let area = if corner { Rect::from_min_max(rect.max - size, rect.max) } else { rect };
        let response = ui.interact(area, Id::unique(("grip", key, corner)), Sense::click_and_drag());
        if corner {
            let active = response.hovered() || response.dragged();
            let color = if active { palette(ui).accent } else { ui.visuals().weak_text_color() };
            for d in [5.0, 10.0] {
                let ends = [rect.max - vec2(d + 3.0, 4.0), rect.max - vec2(4.0, d + 3.0)];
                ui.painter().line_segment(ends, egui::Stroke::new(1.5, color));
            }
        }
        if response.drag_started() {
            if self.settings.layout.is_empty() {
                let mut all: Vec<_> = self.tiles.before.iter().map(|(key, rect)| Place::new(key, *rect)).collect();
                all.sort_by(|a, b| a.key.cmp(&b.key));
                self.settings.layout = all;
            }
            let start = rect.translate(-self.tiles.origin.to_vec2());
            let percent = self.percent(key);
            let all = self.settings.zoom.all;
            self.tiles.active = Some(Active {
                key: key.into(),
                corner,
                start,
                target: start.size(),
                floor: 0.0,
                most: if percent < SMALLEST_TEXT { percent } else { percent.max(all) },
                refused: None,
                released: false,
                settled: false,
            });
        }
        let width = self.tiles.width;
        if response.dragged()
            && let Some(by) = response.total_drag_delta()
            && let Some(active) = self.tiles.active.as_mut().filter(|a| a.key == key && a.corner == corner)
        {
            let others: Vec<Rect> = self.settings.layout.iter().filter(|p| p.key != key).map(Place::rect).collect();
            let start = active.start;
            let Some(place) = self.settings.layout.iter_mut().find(|p| p.key == key) else { return };
            if corner {
                let end = start.max + by;
                let x = snap(end.x, others.iter().flat_map(|r| [r.max.x, r.min.x - GAP]).chain([width]));
                let y = snap(end.y, others.iter().flat_map(|r| [r.max.y, r.min.y - GAP]));
                let size = pos2(x.min(width), y) - start.min;
                active.target = size.max(SMALLEST);
                place.w = active.target.x.max(active.floor);
                place.h = active.target.y;
            } else {
                let to = start.min + by;
                let x = snap(to.x, others.iter().flat_map(|r| [r.min.x, r.max.x + GAP]).chain([0.0]));
                place.x = x.min(width - place.w).max(0.0);
                place.y = snap(to.y, others.iter().flat_map(|r| [r.min.y, r.max.y + GAP]).chain([0.0])).max(0.0);
            }
            active.settled = false;
            ui.ctx().request_repaint();
        }
        if response.drag_stopped()
            && let Some(active) = self.tiles.active.as_mut().filter(|a| a.key == key)
        {
            active.released = true;
            ui.ctx().request_repaint();
        }
        let cursor = match (corner, response.dragged()) {
            (true, _) => CursorIcon::ResizeNwSe,
            (false, true) => CursorIcon::Grabbing,
            (false, false) => CursorIcon::Grab,
        };
        response.on_hover_and_drag_cursor(cursor);
    }
}
