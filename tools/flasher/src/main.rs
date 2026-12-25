//! IndieMesh flasher: one small window that turns an ESP32 board into a standalone node or an
//! antenna. The images (`images/` beside the program) and, optionally, `relay.conf` come from the
//! release folder; nothing else is needed.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod conf;
mod flash;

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
    ports: Vec<String>,
    checked: Instant,
    settings: Option<Result<conf::Parsed, String>>,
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
        let mut app = Self {
            shared: Arc::default(),
            images: Images::beside_program(),
            antenna,
            sure: false,
            ports: Vec::new(),
            checked: Instant::now() - Duration::from_secs(10),
            settings,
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

    fn start(&mut self, board: Board) {
        let kind_antenna = self.antenna;
        let path = self.images.path(kind_antenna, &board.chip);
        let settings = match (&self.settings, kind_antenna) {
            (Some(Ok(p)), false) => Some(p.record.encode().to_vec()),
            _ => None,
        };
        let shared = self.shared.clone();
        {
            let mut s = shared.lock().unwrap();
            s.flashing = true;
            s.done = 0;
            s.total = 0;
            s.finished = None;
            s.message = "Erasing and writing. Do not unplug the board.".into();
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
                    flash::write(&board, &image, settings.as_deref(), &progress)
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
                    Some(Ok(_)) => ui.label("Settings: relay.conf is written to the board."),
                    Some(Err(e)) => ui.colored_label(egui::Color32::LIGHT_RED, e),
                    None => ui.label("Settings: the defaults (put a relay.conf beside this program to change them)."),
                };
            }
            ui.add_space(10.0);
            let problem = board.as_ref().and_then(|b| {
                let have = self.images.available(self.antenna);
                if !have.contains(&b.chip) {
                    Some(format!("There is no firmware for {} yet. Available: {}.", b.chip, have.join(", ")))
                } else if !self.antenna && b.flash_mb < 4 {
                    Some(format!("This board has {} MB of flash. A standalone node needs 4 MB: use it as an antenna.", b.flash_mb))
                } else if !self.antenna && matches!(&self.settings, Some(Err(_))) {
                    Some("Fix relay.conf first.".into())
                } else {
                    None
                }
            });
            if let Some(p) = &problem {
                ui.colored_label(egui::Color32::LIGHT_RED, p);
            }
            ui.checkbox(
                &mut self.sure,
                "This erases everything on the board. It is the board I want to use.",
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
            .with_inner_size([560.0, 420.0])
            .with_min_inner_size([480.0, 380.0]),
        ..Default::default()
    };
    eframe::run_native(
        "IndieMesh flasher",
        options,
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}
