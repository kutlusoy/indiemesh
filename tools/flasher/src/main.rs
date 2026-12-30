//! IndieMesh flasher: one small window that turns an ESP32 board into a standalone node or an
//! antenna. The images (`images/` beside the program) and, optionally, `relay.conf` come from the
//! release folder; nothing else is needed.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod conf;
mod flash;
mod logfile;
mod profile;
mod secret;

use eframe::egui;
use flash::{Board, Images};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Shared {
    board: Option<Board>,
    looking: bool,
    message: String,
    flashing: bool,
    done: u32,
    total: u32,
    finished: Option<Result<(), String>>,
    /// When the restart began: after it the board holds everything, whatever the port does next.
    restarting: Option<Instant>,
    reading: bool,
    /// The settings read from a board that was flashed before; taken over by the window.
    read: Option<Result<Option<im_relay::config::Record>, String>>,
    /// What to tell after a successful run (where relay.conf went, a restart that stayed quiet).
    after: String,
}

struct App {
    shared: Arc<Mutex<Shared>>,
    images: Images,
    antenna: bool,
    sure: bool,
    /// Keep the identity and settings that are on the board (an update); off is a factory reset.
    keep: bool,
    ports: Vec<String>,
    checked: Instant,
    settings: Option<Result<conf::Parsed, String>>,
    secret: secret::State,
    auto: bool,
    reveal: bool,
    import: String,
    replacing: bool,
    ack: bool,
    note: String,
    /// The board the person says it is, for a chip that can be many boards (`profile`).
    profile: Option<usize>,
    /// The settings shown in the window: relay.conf when there is one, else the defaults. What is
    /// chosen here is written back to relay.conf after a successful flash.
    values: im_relay::config::Record,
    /// The last run erased the board and wrote nothing.
    wiped: bool,
    /// The person confirmed the erase.
    wipe_sure: bool,
    /// What the last read of a board found, for the person.
    read_note: String,
}

/// A switch, not a check box.
fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(38.0, 20.0), egui::Sense::click());
        if response.clicked() {
            *on = !*on;
        }
        let t = ui.ctx().animate_bool(response.id, *on);
        let off = egui::Color32::from_rgb(190, 192, 198);
        let lit = egui::Color32::from_rgb(60, 60, 64);
        let fill = egui::Color32::from_rgb(
            (off.r() as f32 + (lit.r() as f32 - off.r() as f32) * t) as u8,
            (off.g() as f32 + (lit.g() as f32 - off.g() as f32) * t) as u8,
            (off.b() as f32 + (lit.b() as f32 - off.b() as f32) * t) as u8,
        );
        ui.painter().rect_filled(rect, 10.0, fill);
        let x = rect.left() + 10.0 + t * (rect.width() - 20.0);
        ui.painter()
            .circle_filled(egui::pos2(x, rect.center().y), 7.5, egui::Color32::WHITE);
        ui.label(label);
    });
}

const BAD: egui::Color32 = egui::Color32::from_rgb(180, 30, 30);
const GOOD: egui::Color32 = egui::Color32::from_rgb(20, 120, 40);

fn settings_file() -> Option<std::path::PathBuf> {
    let here = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [
        here.join("relay.conf"),
        std::path::PathBuf::from("relay.conf"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

impl App {
    fn new() -> Self {
        let settings = settings_file().map(|p| {
            std::fs::read_to_string(&p)
                .map_err(|e| format!("{}: {e}", p.display()))
                .and_then(|t| conf::parse(&t).map_err(|e| format!("relay.conf: {e}")))
        });
        let antenna = matches!(&settings, Some(Ok(p)) if p.antenna == Some(true));
        let secret = secret::load(&secret::folder());
        let auto = matches!(&settings, Some(Ok(p)) if p.record.auto_update);
        let values = match &settings {
            Some(Ok(p)) => p.record.clone(),
            _ => im_relay::config::Record::default(),
        };
        let mut app = Self {
            shared: Arc::default(),
            images: Images::beside_program(),
            antenna,
            sure: false,
            keep: true,
            ports: Vec::new(),
            checked: Instant::now() - Duration::from_secs(10),
            settings,
            secret,
            auto,
            reveal: false,
            import: String::new(),
            replacing: false,
            ack: false,
            note: String::new(),
            profile: None,
            values,
            wiped: false,
            wipe_sure: false,
            read_note: String::new(),
        };
        app.look();
        app
    }

    /// Asks the plugged-in ports which chip they carry (this restarts the board).
    fn look(&mut self) {
        let ports = flash::ports();
        self.ports = ports.clone();
        let shared = self.shared.clone();
        {
            let mut s = shared.lock().unwrap();
            if s.looking || s.flashing {
                return;
            }
            s.looking = true;
            s.board = None;
            self.profile = None;
            s.message = if ports.is_empty() {
                "No board found. Plug it in with a data cable.".into()
            } else {
                "Looking for the board ...".into()
            };
        }
        std::thread::spawn(move || {
            let result = if ports.is_empty() {
                Err(String::new())
            } else {
                flash::find(&ports)
            };
            let mut s = shared.lock().unwrap();
            s.looking = false;
            match result {
                Ok(board) => {
                    s.message = String::new();
                    s.board = Some(board);
                }
                Err(e) if e.is_empty() => {}
                Err(e) => s.message = format!("A port is there, but no board answered: {e}"),
            }
        });
    }

    /// The settings of the file with the secret that is stored here. Without a secret the board
    /// installs nothing, so the switch goes off with it.
    fn record(&self, from: &im_relay::config::Record) -> im_relay::config::Record {
        let mut r = from.clone();
        r.secret = match &self.secret {
            secret::State::Stored(k) => Some(*k),
            _ => None,
        };
        r.auto_update = self.auto && r.secret.is_some();
        r
    }

    fn store(&mut self, key: [u8; 32], replace: bool) {
        let dir = secret::folder();
        let done = if replace {
            secret::replace(&dir, &key)
        } else {
            secret::create(&dir, &key)
        };
        self.note = match done {
            Ok(()) => {
                self.secret = secret::State::Stored(key);
                self.import.clear();
                self.reveal = false;
                self.replacing = false;
                self.ack = false;
                String::new()
            }
            Err(e) => e,
        };
    }

    fn secret_ui(&mut self, ui: &mut egui::Ui) {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong("Update secret (autonomous updates)");
            match &self.secret {
                secret::State::Stored(k) => {
                    let k = *k;
                    ui.label(format!("Stored. Fingerprint: {}", secret::fingerprint(&k)));
                    ui.label(if self.reveal {
                        secret::hex(&k)
                    } else {
                        "*".repeat(64)
                    });
                    ui.horizontal(|ui| {
                        if ui.button(if self.reveal { "Hide" } else { "Reveal" }).clicked() {
                            self.reveal = !self.reveal;
                        }
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(secret::hex(&k));
                        }
                        if ui.button("Import / Replace").clicked() {
                            self.replacing = !self.replacing;
                        }
                    });
                    if self.replacing {
                        ui.label("Changing the secret does not change the secret on relays that are already installed. For them to accept updates under the new secret you must reconfigure or flash every affected relay locally. Keep a safe copy of the current secret.");
                        switch(ui, &mut self.ack, "I understand: boards already flashed keep the old secret.");
                        ui.horizontal(|ui| {
                            ui.text_edit_singleline(&mut self.import);
                            let parsed = secret::parse(&self.import);
                            if ui.add_enabled(self.ack && parsed.is_ok(), egui::Button::new("Replace with this")).clicked() {
                                if let Ok(key) = parsed {
                                    self.store(key, true);
                                }
                            }
                            if ui.add_enabled(self.ack, egui::Button::new("Generate new")).clicked() {
                                match secret::generate() {
                                    Ok(key) => self.store(key, true),
                                    Err(e) => self.note = e,
                                }
                            }
                        });
                    }
                }
                secret::State::Missing => {
                    ui.label("No update secret configured. Boards flashed now install nothing by themselves. Back the secret up when you make it: a lost secret cannot be recovered.");
                    ui.horizontal(|ui| {
                        if ui.button("Generate").clicked() {
                            match secret::generate() {
                                Ok(key) => self.store(key, false),
                                Err(e) => self.note = e,
                            }
                        }
                        ui.text_edit_singleline(&mut self.import);
                        let parsed = secret::parse(&self.import);
                        if ui.add_enabled(parsed.is_ok(), egui::Button::new("Import")).clicked() {
                            if let Ok(key) = parsed {
                                self.store(key, false);
                            }
                        }
                    });
                }
                secret::State::Broken(e) => {
                    ui.colored_label(BAD, e);
                    ui.label("Autonomous updates are off for boards flashed now. The file is not touched: repair or restore it.");
                }
            }
            if !self.note.is_empty() {
                ui.colored_label(BAD, &self.note);
            }
            ui.add_enabled_ui(matches!(self.secret, secret::State::Stored(_)), |ui| {
                switch(ui, &mut self.auto, "Enable autonomous updates on the next board (default off)");
            });
        });
    }

    /// Reads the settings of a board that was flashed before (the secret is never shown).
    fn read_board(&mut self, board: Board) {
        let shared = self.shared.clone();
        {
            let mut s = shared.lock().unwrap();
            if s.reading || s.flashing {
                return;
            }
            s.reading = true;
            s.read = None;
        }
        self.read_note = "Reading the board ...".into();
        std::thread::spawn(move || {
            let result = flash::read_settings(&board);
            let mut s = shared.lock().unwrap();
            s.reading = false;
            s.read = Some(result);
        });
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, flashing: bool, board: Option<&Board>) {
        let taken = self.shared.lock().unwrap().read.take();
        if let Some(result) = taken {
            self.read_note = match result {
                Ok(Some(record)) => {
                    self.auto = record.auto_update;
                    let note = match (&record.secret, &self.secret) {
                        (None, _) => "The board holds no update secret.".to_string(),
                        (Some(k), secret::State::Stored(mine)) if k == mine => {
                            format!("Its update secret is the one stored here ({}).", secret::fingerprint(k))
                        }
                        (Some(k), _) => format!(
                            "Its update secret ({}) is not the one stored here. Flashing writes the stored one, or none.",
                            secret::fingerprint(k)
                        ),
                    };
                    self.values = im_relay::config::Record {
                        secret: None,
                        seed: None,
                        ..record
                    };
                    format!("Settings read from the board. {note}")
                }
                Ok(None) => {
                    "The board holds no settings of this program (never flashed here, or erased)."
                        .into()
                }
                Err(e) => format!("Could not read the board: {e}"),
            };
        }
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong("Settings of the board");
            ui.horizontal(|ui| {
                let busy = flashing || self.shared.lock().unwrap().reading;
                if ui
                    .add_enabled(board.is_some() && !busy, egui::Button::new("Read from the board"))
                    .clicked()
                {
                    if let Some(b) = board {
                        self.read_board(b.clone());
                    }
                }
                if busy && self.shared.lock().unwrap().reading {
                    ui.spinner();
                }
            });
            if !self.read_note.is_empty() {
                ui.label(&self.read_note);
            }
            ui.add_enabled_ui(!flashing, |ui| {
                switch(ui, &mut self.values.relay, "Relay for others (off: the board only announces itself)");
                egui::Grid::new("settings").num_columns(2).show(ui, |ui| {
                    let mut n = u32::from(self.values.neighbours);
                    ui.label("Radio neighbours (1 to 16)");
                    ui.add(egui::DragValue::new(&mut n).range(1..=16));
                    self.values.neighbours = n as u8;
                    ui.end_row();
                    ui.label("Beacon every (ms, 500 to 600000)");
                    ui.add(egui::DragValue::new(&mut self.values.beacon_ms).range(500..=600_000).speed(50));
                    ui.end_row();
                    let mut v = u32::from(self.values.verify_per_second);
                    ui.label("Signature checks per second (1 to 100)");
                    ui.add(egui::DragValue::new(&mut v).range(1..=100));
                    self.values.verify_per_second = v as u8;
                    ui.end_row();
                });
            });
            ui.label(match &self.settings {
                Some(Ok(_)) => "Started from relay.conf. After a successful flash it holds what you chose here.",
                _ => "The defaults. After a successful flash they are saved as relay.conf beside this program.",
            });
        });
    }

    /// The settings record for the board: relay.conf (or the defaults), the secret, the board
    /// profile. `None` for an antenna, an error for a combination that is not written.
    fn prepared(&self, chip: &str) -> Result<Option<Vec<u8>>, String> {
        let named = matches!(&self.settings, Some(Ok(p)) if p.led_named);
        if self.antenna || matches!(&self.settings, Some(Err(_))) {
            return Ok(None);
        }
        let mut record = self.record(&self.values);
        profile::apply(chip, self.profile, named, &mut record)?;
        Ok(Some(record.encode().to_vec()))
    }

    fn start(&mut self, board: Board, wipe: bool) {
        self.wiped = wipe;
        self.wipe_sure = false;
        let kind_antenna = self.antenna;
        let keep = self.keep && !kind_antenna;
        let path = self.images.path(kind_antenna, &board.chip);
        let settings = self.prepared(&board.chip).ok().flatten();
        let shared = self.shared.clone();
        // What is chosen in the window becomes the relay.conf for the next board.
        let conf_text = (!kind_antenna && !wipe).then(|| {
            let mut record = self.values.clone();
            record.auto_update = self.auto && matches!(self.secret, secret::State::Stored(_));
            let named = matches!(&self.settings, Some(Ok(p)) if p.led_named);
            conf::render(&record, false, named)
        });
        let conf_path = settings_file().or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("relay.conf")))
        });
        {
            let mut s = shared.lock().unwrap();
            s.flashing = true;
            s.done = 0;
            s.total = 0;
            s.finished = None;
            s.restarting = None;
            s.after = String::new();
            s.message = flash::Stage::Connecting.text().into();
        }
        std::thread::spawn(move || {
            // The write runs in its own thread: a restart that never returns (the port of some
            // boards goes away at once) must not leave the window waiting for ever.
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = shared.clone();
            std::thread::spawn(move || {
                let result = if wipe {
                    let stage = |st: flash::Stage| {
                        let mut s = worker.lock().unwrap();
                        s.message = st.text().into();
                        if st == flash::Stage::Restarting {
                            s.restarting = Some(Instant::now());
                        }
                    };
                    flash::wipe(&board, &stage)
                } else {
                    std::fs::read(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))
                        .and_then(|image| {
                            let progress = |done: usize, total: usize| {
                                let mut s = worker.lock().unwrap();
                                if total > 0 {
                                    s.total = total as u32;
                                }
                                s.done = done as u32;
                            };
                            let stage = |st: flash::Stage| {
                                let mut s = worker.lock().unwrap();
                                s.message = st.text().into();
                                if st == flash::Stage::Restarting {
                                    s.restarting = Some(Instant::now());
                                }
                            };
                            flash::write(
                                &board,
                                &image,
                                settings.as_deref(),
                                keep,
                                &progress,
                                &stage,
                            )
                        })
                };
                let _ = tx.send(result);
            });
            let result = loop {
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(result) => break result,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break Err("the write stopped unexpectedly".into())
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let quiet = shared
                            .lock()
                            .unwrap()
                            .restarting
                            .is_some_and(|t| t.elapsed() > Duration::from_secs(10));
                        if quiet {
                            shared.lock().unwrap().after = "The board is written, but it did not answer the restart. It is safe to unplug it now; plug it in again to start it.".into();
                            break Ok(());
                        }
                    }
                }
            };
            let mut after = String::new();
            if result.is_ok() {
                if let (Some(text), Some(path)) = (&conf_text, &conf_path) {
                    after = match std::fs::write(path, text) {
                        Ok(()) => format!("{} now holds the settings you chose.", path.display()),
                        Err(e) => format!("{} could not be updated: {e}", path.display()),
                    };
                }
            }
            let mut s = shared.lock().unwrap();
            s.flashing = false;
            if !s.after.is_empty() && !after.is_empty() {
                s.after.push('\n');
            }
            s.after.push_str(&after);
            s.finished = Some(result);
        });
    }
}

const PAGE: egui::Color32 = egui::Color32::from_rgb(242, 242, 244);

fn light() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.panel_fill = PAGE;
    v.window_fill = PAGE;
    v.extreme_bg_color = egui::Color32::WHITE;
    v
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        PAGE.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(300));
        let (board, looking, flashing, message, done, total, finished, after) = {
            let s = self.shared.lock().unwrap();
            (
                s.board.clone(),
                s.looking,
                s.flashing,
                s.message.clone(),
                s.done,
                s.total,
                s.finished.clone(),
                s.after.clone(),
            )
        };
        if !looking
            && !flashing
            && finished.is_none()
            && self.checked.elapsed() > Duration::from_secs(2)
        {
            self.checked = Instant::now();
            if flash::ports() != self.ports {
                self.sure = false;
                self.look();
            }
        }
        egui::Frame::new().inner_margin(18.0).show(ui, |ui| {
            ui.add_space(6.0);
            ui.heading("IndieMesh board flasher");
            ui.add_space(10.0);
            ui.add_enabled_ui(!flashing, |ui| {
                ui.label("What should the board become?");
                ui.radio_value(
                    &mut self.antenna,
                    false,
                    "Standalone node: relays on its own, needs no PC or phone (4 MB flash)",
                );
                ui.radio_value(
                    &mut self.antenna,
                    true,
                    "Antenna: a radio for a PC or phone over USB",
                );
            });
            ui.add_space(10.0);
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                match &board {
                    Some(b) => ui.label(format!(
                        "Board found: {} with {} MB flash on {}",
                        b.chip, b.flash_mb, b.port
                    )),
                    None if looking => ui.label("Looking for the board ..."),
                    None => ui.label(if message.is_empty() {
                        "No board found."
                    } else {
                        &message
                    }),
                };
                if !flashing && ui.button("Search again").clicked() {
                    self.look();
                }
            });
            if !self.antenna {
                match &self.settings {
                    Some(Ok(p)) => ui.label(match &p.record.lora {
                        Some(l) => format!(
                            "Settings: relay.conf is written to the board. LoRa for {} is stored; this firmware does not transmit on LoRa yet.",
                            l.country()
                        ),
                        None => "Settings: relay.conf is written to the board.".into(),
                    }),
                    Some(Err(e)) => ui.colored_label(BAD, e),
                    None => ui.label("Settings: the defaults (put a relay.conf beside this program to change them)."),
                };
            }
            if !self.antenna {
                ui.add_space(6.0);
                self.settings_ui(ui, flashing, board.as_ref());
                ui.add_space(6.0);
                self.secret_ui(ui);
            }
            ui.add_space(10.0);
            if let Some(b) = &board {
                let list = profile::choices(&b.chip);
                if !self.antenna && !list.is_empty() {
                    ui.add_space(6.0);
                    ui.label("Which board is this? The chip alone does not tell.");
                    for (n, p) in list.iter().enumerate() {
                        ui.radio_value(&mut self.profile, Some(n), p.name);
                    }
                }
            }
            let problem = board.as_ref().and_then(|b| {
                let have = self.images.available(self.antenna);
                if !have.contains(&b.chip) {
                    Some(format!("There is no firmware for {} yet. Available: {}.", b.chip, have.join(", ")))
                } else if !self.antenna && b.flash_mb < 4 {
                    Some(format!("This board has {} MB of flash. A standalone node needs 4 MB: use it as an antenna.", b.flash_mb))
                } else if !self.antenna && self.prepared(&b.chip).is_err() {
                    self.prepared(&b.chip).err()
                } else if !self.antenna && matches!(&self.settings, Some(Err(_))) {
                    Some("Fix relay.conf first.".into())
                } else {
                    None
                }
            });
            if let Some(p) = &problem {
                ui.colored_label(BAD, p);
            }
            if !self.antenna {
                switch(
                    ui,
                    &mut self.keep,
                    "Keep the address and the version floor that are on the board (off: factory reset)",
                );
            }
            let keeping = self.keep && !self.antenna;
            switch(
                ui,
                &mut self.sure,
                if keeping {
                    "It is the board I want to use."
                } else {
                    "This erases everything on the board, also its address. It is the board I want to use."
                },
            );
            ui.add_space(6.0);
            let reading = self.shared.lock().unwrap().reading;
            let ready = board.is_some() && problem.is_none() && self.sure && !flashing && !looking && !reading;
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new("Flash the board").min_size(egui::vec2(200.0, 34.0)),
                )
                .clicked()
            {
                if let Some(b) = board.clone() {
                    self.start(b, false);
                }
            }
            if let Some(b) = board.clone() {
                ui.add_space(10.0);
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.strong("Start from nothing");
                    ui.label("Erases everything on the board: the program, its address, the settings and the update version floor. The board is empty afterwards; flash it again to set it up.");
                    ui.add_enabled_ui(!flashing && !looking, |ui| {
                        switch(ui, &mut self.wipe_sure, "Erase everything on this board.");
                        if ui
                            .add_enabled(self.wipe_sure, egui::Button::new("Erase the board"))
                            .clicked()
                        {
                            self.start(b, true);
                        }
                    });
                });
            }
            if flashing {
                let fraction = if total > 0 {
                    done as f32 / total as f32
                } else {
                    0.0
                };
                ui.add(egui::ProgressBar::new(fraction).show_percentage());
                ui.horizontal(|ui| {
                    if fraction >= 1.0 || total == 0 {
                        ui.spinner();
                    }
                    ui.label(&message);
                });
            }
            match &finished {
                Some(Ok(())) if !flashing => {
                    ui.colored_label(
                        GOOD,
                        if self.wiped {
                            "Done. The board is empty. Flash it again to set it up."
                        } else if self.antenna {
                            "Done. The board is an IndieMesh antenna now."
                        } else {
                            "Done. The board restarts as a standalone IndieMesh node. You can unplug it now."
                        },
                    );
                    if !after.is_empty() {
                        ui.label(&after);
                    }
                }
                Some(Err(e)) => {
                    ui.colored_label(BAD, format!("Failed: {e}"));
                    ui.label("Unplug the board, plug it in again (hold BOOT while plugging in if it is not seen) and retry.");
                    ui.label(format!("What happened step by step: {}", logfile::path().display()));
                }
                _ => {}
            }
        });
    }
}

fn main() -> eframe::Result {
    logfile::start();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([600.0, 640.0])
            .with_min_inner_size([520.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "IndieMesh flasher",
        options,
        Box::new(|cc| {
            // Light and plain: dark text on a very light grey page reads well on every screen,
            // whatever the system theme is.
            cc.egui_ctx.set_theme(egui::ThemePreference::Light);
            cc.egui_ctx.set_visuals_of(egui::Theme::Light, light());
            Ok(Box::new(App::new()))
        }),
    )
}
