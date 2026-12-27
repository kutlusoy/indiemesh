//! IndieMesh flasher: one small window that turns an ESP32 board into a standalone node or an
//! antenna. The images (`images/` beside the program) and, optionally, `relay.conf` come from the
//! release folder; nothing else is needed.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod conf;
mod flash;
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
}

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
                        ui.checkbox(&mut self.ack, "I understand: boards already flashed keep the old secret.");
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
                    ui.colored_label(egui::Color32::LIGHT_RED, e);
                    ui.label("Autonomous updates are off for boards flashed now. The file is not touched: repair or restore it.");
                }
            }
            if !self.note.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &self.note);
            }
            ui.add_enabled(
                matches!(self.secret, secret::State::Stored(_)),
                egui::Checkbox::new(&mut self.auto, "Enable autonomous updates on the next board (default off)"),
            );
        });
    }

    /// The settings record for the board: relay.conf (or the defaults), the secret, the board
    /// profile. `None` for an antenna, an error for a combination that is not written.
    fn prepared(&self, chip: &str) -> Result<Option<Vec<u8>>, String> {
        let named = matches!(&self.settings, Some(Ok(p)) if p.led_named);
        let mut record = match (&self.settings, self.antenna) {
            (Some(Ok(p)), false) => self.record(&p.record),
            (None, false) => self.record(&im_relay::config::Record::default()),
            _ => return Ok(None),
        };
        profile::apply(chip, self.profile, named, &mut record)?;
        Ok(Some(record.encode().to_vec()))
    }

    fn start(&mut self, board: Board) {
        let kind_antenna = self.antenna;
        let keep = self.keep && !kind_antenna;
        let path = self.images.path(kind_antenna, &board.chip);
        let settings = self.prepared(&board.chip).ok().flatten();
        let shared = self.shared.clone();
        {
            let mut s = shared.lock().unwrap();
            s.flashing = true;
            s.done = 0;
            s.total = 0;
            s.finished = None;
            s.message = "Writing. Do not unplug the board.".into();
        }
        std::thread::spawn(move || {
            let result = std::fs::read(&path)
                .map_err(|e| format!("{}: {e}", path.display()))
                .and_then(|image| {
                    let progress = |done: usize, total: usize| {
                        let mut s = shared.lock().unwrap();
                        if total > 0 {
                            s.total = total as u32;
                        }
                        s.done = done as u32;
                    };
                    flash::write(&board, &image, settings.as_deref(), keep, &progress)
                });
            let mut s = shared.lock().unwrap();
            s.flashing = false;
            s.finished = Some(result);
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(300));
        let (board, looking, flashing, message, done, total, finished) = {
            let s = self.shared.lock().unwrap();
            (
                s.board.clone(),
                s.looking,
                s.flashing,
                s.message.clone(),
                s.done,
                s.total,
                s.finished.clone(),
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
                    Some(Err(e)) => ui.colored_label(egui::Color32::LIGHT_RED, e),
                    None => ui.label("Settings: the defaults (put a relay.conf beside this program to change them)."),
                };
            }
            if !self.antenna {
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
                ui.colored_label(egui::Color32::LIGHT_RED, p);
            }
            if !self.antenna {
                ui.checkbox(
                    &mut self.keep,
                    "Keep the address and the version floor that are on the board (untick for a factory reset)",
                );
            }
            let keeping = self.keep && !self.antenna;
            ui.checkbox(
                &mut self.sure,
                if keeping {
                    "It is the board I want to use."
                } else {
                    "This erases everything on the board, also its address. It is the board I want to use."
                },
            );
            ui.add_space(6.0);
            let ready = board.is_some() && problem.is_none() && self.sure && !flashing && !looking;
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new("Flash the board").min_size(egui::vec2(200.0, 34.0)),
                )
                .clicked()
            {
                if let Some(b) = board.clone() {
                    self.start(b);
                }
            }
            if flashing {
                let fraction = if total > 0 {
                    done as f32 / total as f32
                } else {
                    0.0
                };
                ui.add(egui::ProgressBar::new(fraction).show_percentage());
                ui.label(&message);
            }
            match &finished {
                Some(Ok(())) if !flashing => {
                    ui.colored_label(
                        egui::Color32::LIGHT_GREEN,
                        if self.antenna {
                            "Done. The board is an IndieMesh antenna now."
                        } else {
                            "Done. The board restarts as a standalone IndieMesh node."
                        },
                    );
                }
                Some(Err(e)) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("Failed: {e}"));
                    ui.label("Unplug the board, plug it in again (hold BOOT while plugging in if it is not seen) and retry.");
                }
                _ => {}
            }
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([600.0, 640.0])
            .with_min_inner_size([520.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "IndieMesh flasher",
        options,
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}
