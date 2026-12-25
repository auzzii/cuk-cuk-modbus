//! Meklē, kuri ID uz līnijas atbild. Tikai lasa, tāpēc ierīcēs neko nemaina.

use crate::controls::number;
use crate::lang::t;
use crate::modbus;
use crate::profiles::Profile;
use crate::theme::{self, palette};
use crate::{App, Source, tf};
use eframe::egui::{ScrollArea, Ui};
use std::collections::VecDeque;

/// Parastie ierīču ID. 0 ir kopējs visām, 248 līdz 255 ir rezervēti.
const USUAL: (u8, u8) = (1, 247);
/// Cik ilgi gaida atbildes sākumu, sekundēs. Klusos ID ir daudz, tāpēc īsāk nekā lasot.
const WAIT: f64 = 0.25;
/// Ar tik dažādiem pieprasījumiem mēģina katru ID; vairāk padarītu meklēšanu pārāk lēnu.
const MAX_PROBES: usize = 4;

struct Ask {
    id: u8,
    probe: usize,
    wait: f64,
}

struct Scan {
    queue: VecDeque<Ask>,
    /// Profili, ar kuru pieprasījumiem mēģina; garākais pirmais, jo tas sensoru nosaka drošāk.
    probes: Vec<Profile>,
    asked: Option<(Ask, Vec<u8>)>,
}

pub struct Found {
    pub id: u8,
    /// Profils, kura pieprasījumam ierīce atbildēja pareizi.
    pub profile: Option<Profile>,
    /// Bija sabojāta atbilde; tā notiek, ja divām ierīcēm ir viens ID.
    pub damaged: bool,
}

#[derive(Default)]
pub struct State {
    scan: Option<Scan>,
    pub range: Option<(u8, u8)>,
    pub found: Vec<Found>,
    finished: bool,
    /// Vai atrasto daļa jau jārāda: tikai pēc pirmās pogas "Meklēt ID" nospiešanas.
    pub shown: bool,
}

impl State {
    pub fn running(&self) -> bool {
        self.scan.is_some()
    }

    pub fn stop(&mut self) {
        self.scan = None;
    }
}

/// Pēc kā pazīst vienādus nolasījumus; ID te nav svarīgs.
pub fn request(p: &Profile) -> (u8, u32, u16) {
    (p.function, p.first_register.saturating_sub(p.offset), p.count)
}

impl App {
    pub fn start_scan(&mut self) {
        let (from, to) = self.scan.range.unwrap_or(USUAL);
        let s = &self.settings;
        let listed = |p: &Profile| s.sensors.iter().any(|s| request(&s.profile) == request(p));
        let mut probes: Vec<Profile> = Vec::new();
        for profile in s.profiles.iter().chain(s.sensors.iter().map(|s| &s.profile)) {
            // Ierīcei ar vairākiem profiliem pietiek ar pirmo.
            let known = |p: &Profile| request(p) == request(profile) || p.same_device(profile);
            if profile.frame().is_ok() && !probes.iter().any(known) {
                probes.push(profile.clone());
            }
        }
        if probes.is_empty() {
            probes.push(Profile::thm_v6());
        }
        probes.sort_by_key(|p| !listed(p));
        probes.truncate(MAX_PROBES);
        probes.sort_by_key(|p| std::cmp::Reverse(p.count));
        // Lēnā līnijā arī pati sūtīšana un atbilde aizņem laiku; ASCII ir divreiz garāks.
        let bits = if s.ascii { 22.0 } else { 11.0 };
        let wait = |p: &Profile| WAIT + (13.0 + 2.0 * p.count as f64) * bits / s.port.baud.max(300) as f64;
        let mut queue = VecDeque::new();
        for id in from..=to {
            queue.extend(probes.iter().enumerate().map(|(probe, p)| Ask { id, probe, wait: wait(p) }));
        }
        // Saraksta sensoriem, kas ātrajā meklēšanā klusēja, beigās dod to pilno gaidīšanas laiku.
        for sensor in s.sensors.iter().filter(|s| (from..=to).contains(&s.profile.id)) {
            if let Some(probe) = probes.iter().position(|p| request(p) == request(&sensor.profile)) {
                queue.push_back(Ask { id: sensor.profile.id, probe, wait: sensor.profile.timeout });
            }
        }
        self.scan.found.clear();
        self.scan.finished = false;
        self.scan.shown = true;
        self.scan.scan = Some(Scan { queue, probes, asked: None });
    }

    /// Nosūta nākamo pieprasījumu. `true`, kamēr meklē.
    pub fn advance_scan(&mut self) -> bool {
        let Some(scan) = &mut self.scan.scan else { return false };
        let found = &self.scan.found;
        scan.queue.retain(|ask| !found.iter().any(|f| f.id == ask.id && f.profile.is_some()));
        let Some(ask) = scan.queue.pop_front() else {
            self.scan.scan = None;
            self.scan.finished = true;
            self.status = Ok(tf!("scan_done", count = self.scan.found.len()));
            return false;
        };
        let seconds = scan.queue.iter().map(|a| a.wait).sum::<f64>() + ask.wait;
        let probe = Profile { id: ask.id, ..scan.probes[ask.probe].clone() };
        let Ok(frame) = probe.frame() else { return true };
        self.status = Ok(tf!("scan_running", id = ask.id, seconds = seconds.ceil()));
        let wait = ask.wait;
        scan.asked = Some((ask, frame.clone()));
        self.send_with(frame, Source::Scan, wait);
        true
    }

    pub fn scan_reply(&mut self, response: &[u8], silent: bool, good: bool) {
        let Some(scan) = &mut self.scan.scan else { return };
        let Some((ask, frame)) = scan.asked.take() else { return };
        // Daži adapteri atkārto pašu pieprasījumu; tā nav ierīces atbilde.
        if silent || !response.is_empty() && frame.starts_with(response) {
            return;
        }
        let intact = modbus::is_intact(response);
        // Nokavējusies atbilde var pienākt, kad jau jautā nākamajam ID.
        let id = if intact { response[0] } else { ask.id };
        if !self.scan.found.iter().any(|f| f.id == id) {
            self.scan.found.push(Found { id, profile: None, damaged: false });
            self.scan.found.sort_by_key(|f| f.id);
        }
        if let Some(found) = self.scan.found.iter_mut().find(|f| f.id == id) {
            found.damaged |= !intact;
            if good {
                found.profile = Some(Profile { id, ..scan.probes[ask.probe].clone() });
            }
        }
    }

    pub fn scan_view(&mut self, ui: &mut Ui) {
        ui.weak(t("scan_hint"));
        let running = self.scan.running();
        ui.horizontal_wrapped(|ui| {
            let (mut from, mut to) = self.scan.range.unwrap_or(USUAL);
            if running {
                ui.disable();
            }
            ui.weak(t("scan_from"));
            number(ui, "scan_from", &mut from, 1..=255);
            ui.weak(t("scan_to"));
            number(ui, "scan_to", &mut to, 1..=255);
            self.scan.range = Some((from, to.max(from)));
        });
        ui.horizontal_wrapped(|ui| {
            if running {
                if ui.add(theme::primary(ui, t("scan_stop"))).clicked() {
                    self.scan.stop();
                    self.status = Ok(t("scan_stopped"));
                }
            } else if ui.add_enabled(self.can_send(), theme::primary(ui, t("scan_start"))).clicked() {
                self.start_scan();
                ui.ctx().request_repaint();
            }
        });
        if running && let Ok(status) = &self.status {
            ui.label(status);
        }
    }

    pub fn found_view(&mut self, ui: &mut Ui) {
        let running = self.scan.running();
        if self.scan.found.is_empty() {
            if self.scan.finished {
                ui.colored_label(palette(ui).orange, t("scan_nothing"));
            } else {
                ui.weak(t("scan_empty"));
            }
            return;
        }
        let mut add = None;
        ScrollArea::vertical().id_salt("scan_found").max_height(400.0).show(ui, |ui| {
            for found in &self.scan.found {
                ui.push_id(found.id, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!("ID {}", found.id));
                        let listed = self.settings.sensors.iter().find(|s| s.profile.id == found.id);
                        match (listed, &found.profile) {
                            (Some(sensor), _) => {
                                ui.label(sensor.profile.device_name());
                                ui.weak(t("scan_listed"));
                            }
                            (None, Some(profile)) => {
                                ui.label(tf!("scan_like", name = profile.device_name()));
                                if ui.add_enabled(!running, eframe::egui::Button::new(t("scan_add"))).clicked() {
                                    add = Some(profile.clone());
                                }
                            }
                            (None, None) => {
                                ui.label(t("scan_unknown"));
                            }
                        }
                        if found.damaged {
                            ui.colored_label(palette(ui).orange, t("scan_damaged"));
                        }
                    });
                });
            }
        });
        if let Some(profile) = add {
            self.add_device(&profile);
        }
    }
}
