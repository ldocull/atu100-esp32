//! ATU-100 Panel: Windows control panel for the ATU-100 ESP32 module, with a
//! TCP bridge so other programs can use the tuner (see bridge.rs).
//!
//! Talks to the module's web API over Wi-Fi; works without the tuner
//! connected (Wi-Fi settings, stored PIC firmware, module status). With the
//! module's Bluetooth build it can also operate the tuner over Bluetooth LE
//! (ble.rs), for portable use; setup and updates stay on Wi-Fi.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod ble;
mod bridge;
mod discover;
mod esp_update;
mod follow;
mod live;
mod settings;

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText};

use api::Cmd;
use live::{Live, LiveRef};
use settings::Settings;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Tuner,
    Firmware,
    Module,
    Wifi,
    Bridge,
    Log,
}

struct App {
    live: LiveRef,
    settings: Settings,
    bridge: bridge::Bridge,
    tab: Tab,
    host_edit: String,
    // Tuner tab
    man_ind: u8,
    man_cap: u8,
    man_sw: bool,
    // Firmware tab
    hex_path: String,
    write_eeprom: bool,
    // Module firmware tab
    bin_path: String,
    bin: Option<BinFile>,
    confirm_back: bool,
    // Wi-Fi tab
    new_ssid: String,
    new_psk: String,
    ble: ble::Ble,
    ble_edit: String,
    // Band buttons
    follow: follow::Follow,
    show_points: bool,
    // Bridge tab
    port_edit: String,
}

/// The chosen .bin file, read again when it changes on disk.
struct BinFile {
    path: String,
    modified: Option<std::time::SystemTime>,
    build: std::result::Result<api::Build, String>,
}

const GOOD: Color32 = Color32::from_rgb(90, 200, 120);
const WARN: Color32 = Color32::from_rgb(230, 180, 60);
const BAD: Color32 = Color32::from_rgb(230, 90, 80);

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let settings = Settings::load();
        let live = Live::new();
        live::spawn_poller(live.clone(), cc.egui_ctx.clone());
        let bridge = bridge::Bridge::new();
        bridge.apply(&live, settings.bridge_enabled, settings.bridge_port, settings.bridge_lan);
        let follow = follow::Follow::default();
        follow.apply(&live, settings.follow, &settings.rigctld);
        let mut app = App {
            ble: ble::Ble::default(),
            ble_edit: settings.ble_name.clone(),
            follow,
            show_points: false,
            host_edit: settings.host.clone(),
            port_edit: settings.bridge_port.to_string(),
            hex_path: default_hex(),
            live,
            settings,
            bridge,
            tab: Tab::Tuner,
            man_ind: 0,
            man_cap: 0,
            man_sw: false,
            write_eeprom: false,
            bin_path: default_bin(),
            bin: None,
            confirm_back: false,
            new_ssid: String::new(),
            new_psk: String::new(),
        };
        if app.settings.bluetooth {
            app.connect_ble(&cc.egui_ctx);
        } else {
            app.find(cc.egui_ctx.clone());
        }
        app
    }

    /// Operate the tuner over Bluetooth (the module's Bluetooth build).
    fn connect_ble(&mut self, ctx: &egui::Context) {
        let name = self.ble_edit.trim().to_string();
        self.ble.apply(&self.live, ctx, true, &name);
        self.settings.bluetooth = true;
        self.settings.ble_name = name;
        self.save_settings();
    }

    /// Back to Wi-Fi.
    fn stop_ble(&mut self) {
        if self.live.lock().unwrap().via_ble {
            self.ble.apply(&self.live, &egui::Context::default(), false, "");
            self.live.lock().unwrap().log("Bluetooth off; using Wi-Fi");
        }
        if self.settings.bluetooth {
            self.settings.bluetooth = false;
            self.save_settings();
        }
    }

    /// Search for the module (starting with the saved address) in the background.
    fn find(&mut self, ctx: egui::Context) {
        self.stop_ble();
        let live = self.live.clone();
        let last = self.host_edit.clone();
        {
            let mut l = live.lock().unwrap();
            if l.searching.is_some() {
                return;
            }
            l.searching = Some("searching…".into());
        }
        std::thread::spawn(move || {
            let (l2, c2) = (live.clone(), ctx.clone());
            let found = discover::find(&last, move |m| {
                l2.lock().unwrap().searching = Some(m);
                c2.request_repaint();
            });
            let mut l = live.lock().unwrap();
            l.searching = None;
            match found {
                Some(h) => {
                    l.log(format!("found the module at {h}"));
                    l.host = h;
                }
                None => l.log("module not found: is it powered and on the same network? Type its IP address and press Connect."),
            }
            ctx.request_repaint();
        });
    }

    fn connect(&mut self, host: String) {
        self.stop_ble();
        let mut l = self.live.lock().unwrap();
        l.host = host.trim().to_string();
        l.connected = false;
        l.status = None;
        l.firmware = None;
        l.wifi = None;
        l.pic_job = None;
        l.esp = None;
    }

    /// Run a request to the module in the background and log the result.
    fn run(&self, what: &'static str, f: impl FnOnce(&api::Client) -> api::Result<String> + Send + 'static) {
        let live = self.live.clone();
        let Some(client) = live.lock().unwrap().client() else {
            live.lock().unwrap().log(format!("{what}: not connected"));
            return;
        };
        std::thread::spawn(move || {
            let r = f(&client);
            let mut l = live.lock().unwrap();
            match r {
                Ok(msg) if msg.is_empty() => l.log(format!("{what}: done")),
                Ok(msg) => l.log(format!("{what}: {msg}")),
                Err(e) => l.log(format!("{what} failed: {e}")),
            }
        });
    }

    /// Run an operating request over whichever link is in use (Wi-Fi or
    /// Bluetooth) in the background and log the result.
    fn run_link(&self, what: &'static str, f: impl FnOnce(&live::Link) -> api::Result<String> + Send + 'static) {
        let live = self.live.clone();
        let Some(link) = live.lock().unwrap().link() else {
            live.lock().unwrap().log(format!("{what}: not connected"));
            return;
        };
        std::thread::spawn(move || {
            let r = f(&link);
            let mut l = live.lock().unwrap();
            match r {
                Ok(msg) if msg.is_empty() => l.log(format!("{what}: done")),
                Ok(msg) => l.log(format!("{what}: {msg}")),
                Err(e) => l.log(format!("{what} failed: {e}")),
            }
        });
    }

    fn send(&self, cmd: Cmd) {
        self.run_link("command", move |c| c.send(cmd).map(|_| format!("{cmd:?} sent")));
    }

    fn read_hex(&self) -> Option<Vec<u8>> {
        match std::fs::read(&self.hex_path) {
            Ok(b) => Some(b),
            Err(e) => {
                self.live.lock().unwrap().log(format!("cannot read {}: {e}", self.hex_path));
                None
            }
        }
    }

    fn save_settings(&mut self) {
        self.settings.save();
    }

    // ---------------------------------------------------------------- UI

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let (connected, host, searching, error, tuner, via_ble, ble_name) = {
            let l = self.live.lock().unwrap();
            (l.connected, l.host.clone(), l.searching.clone(), l.error.clone(), l.tuner_online(), l.via_ble, l.ble_name.clone())
        };
        ui.horizontal(|ui| {
            ui.label("Module:");
            let edit = ui.add(egui::TextEdit::singleline(&mut self.host_edit).desired_width(140.0).hint_text("IP address"));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Connect").clicked() || enter {
                let h = self.host_edit.clone();
                self.connect(h);
            }
            if ui.add_enabled(searching.is_none(), egui::Button::new("Find")).clicked() {
                self.find(ui.ctx().clone());
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.ble_edit).desired_width(110.0).hint_text("ATU-100 …"))
                .on_hover_text("Bluetooth name, such as ATU-100 WR9R. Leave empty for the first ATU-100 found.");
            let ble_button = if via_ble { "Bluetooth ✔" } else { "Bluetooth" };
            if ui
                .add_enabled(searching.is_none(), egui::Button::new(ble_button).selected(via_ble))
                .on_hover_text("Operate the tuner over Bluetooth (the module's Bluetooth build). Connect or Find goes back to Wi-Fi.")
                .clicked()
            {
                self.connect_ble(ui.ctx());
            }
            ui.separator();
            if let Some(m) = &searching {
                ui.spinner();
                ui.label(m);
            } else if via_ble && connected {
                ui.colored_label(GOOD, format!("● Bluetooth {ble_name}"));
                if tuner {
                    ui.colored_label(GOOD, "● tuner");
                } else {
                    ui.colored_label(WARN, "○ tuner not talking");
                }
            } else if via_ble {
                ui.spinner();
                ui.colored_label(WARN, error.clone().unwrap_or_else(|| "Bluetooth…".into()));
            } else if connected {
                ui.colored_label(GOOD, format!("● module {host}"));
                if tuner {
                    ui.colored_label(GOOD, "● tuner");
                } else {
                    ui.colored_label(WARN, "○ tuner not talking");
                }
            } else if host.is_empty() {
                ui.colored_label(WARN, "not connected");
            } else {
                ui.colored_label(BAD, format!("✖ {host}: {}", error.unwrap_or_else(|| "connecting…".into())));
            }
        });
        // Remember a host that answered.
        if connected && !via_ble && !host.is_empty() && self.settings.host != host {
            self.settings.host = host.clone();
            self.host_edit = host;
            self.save_settings();
        }
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (t, name) in [
                (Tab::Tuner, "Tuner"),
                (Tab::Firmware, "PIC firmware"),
                (Tab::Module, "Module firmware"),
                (Tab::Wifi, "Wi-Fi"),
                (Tab::Bridge, "Bridge"),
                (Tab::Log, "Log"),
            ] {
                ui.selectable_value(&mut self.tab, t, name);
            }
        });
        ui.separator();
    }

    fn tuner_tab(&mut self, ui: &mut egui::Ui) {
        let (connected, st) = {
            let l = self.live.lock().unwrap();
            (l.connected, l.status.clone())
        };
        let st = st.unwrap_or_default();
        let has = connected && st.online && st.has_tuner_data();

        if !connected {
            ui.label("Not connected to the module.");
        } else if !st.online {
            ui.colored_label(
                WARN,
                "The module is running, but the tuner is not talking to it. Check the ribbon to the tuner's PROG header and the 12 V supply.",
            );
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let swr = st.swr.filter(|_| has);
            let swr_col = match swr {
                Some(s) if s < 1.5 => GOOD,
                Some(s) if s < 2.5 => WARN,
                Some(_) => BAD,
                None => Color32::GRAY,
            };
            big(ui, "SWR", swr.map(|s| format!("{s:.2}")), swr_col);
            big(ui, "Power", st.power_w.filter(|_| has).map(|p| format!("{p:.1} W")), Color32::WHITE);
            big(ui, "L", st.l_uh.filter(|_| has).map(|l| format!("{l:.2} µH")), Color32::WHITE);
            big(ui, "C", st.c_pf.filter(|_| has).map(|c| format!("{c} pF")), Color32::WHITE);
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let flag = |ui: &mut egui::Ui, name: &str, on: Option<bool>, col: Color32| {
                let on = has && on.unwrap_or(false);
                ui.label(RichText::new(name).color(if on { col } else { Color32::DARK_GRAY }).strong());
            };
            flag(ui, "AUTO", st.auto, GOOD);
            flag(ui, "BYPASS", st.bypass, WARN);
            flag(ui, "TUNING", st.tuning, WARN);
            flag(ui, "OVERLOAD", st.overload, BAD);
            if has {
                ui.label(format!(
                    "relays ind {} cap {} {}",
                    st.ind.unwrap_or(0),
                    st.cap.unwrap_or(0),
                    if st.sw == Some(1) { "C at output" } else { "C at input" }
                ));
            }
            if let Some(p) = &st.pending {
                ui.label(format!("sending {p}…"));
            }
        });

        ui.add_space(6.0);
        self.band_group(ui, connected, has, &st);

        ui.add_space(6.0);
        // Commands wait in the module until the tuner talks, so only offer
        // them while it does.
        ui.add_enabled_ui(connected && st.online, |ui| {
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("  TUNE  ").size(18.0))).on_hover_text("Start a tune. Key the radio (a few watts) so the tuner has RF to measure.").clicked() {
                    self.send(Cmd::Tune);
                }
                let bypass = st.bypass.unwrap_or(false);
                if ui.button(if bypass { "Bypass OFF" } else { "Bypass ON" }).clicked() {
                    self.send(Cmd::Bypass(!bypass));
                }
                let auto = st.auto.unwrap_or(false);
                if ui.button(if auto { "Auto OFF" } else { "Auto ON" }).clicked() {
                    self.send(Cmd::Auto(!auto));
                }
                if ui.button("Reset L/C").on_hover_text("Set L and C to zero").clicked() {
                    self.send(Cmd::Reset);
                }
                if ui.button("Wake display").clicked() {
                    self.send(Cmd::Wake);
                }
            });

            ui.add_space(10.0);
            ui.group(|ui| {
                ui.label(RichText::new("Manual L/C").strong());
                ui.horizontal(|ui| {
                    ui.label("Inductors");
                    ui.add(egui::Slider::new(&mut self.man_ind, 0..=127));
                });
                ui.horizontal(|ui| {
                    ui.label("Capacitors");
                    ui.add(egui::Slider::new(&mut self.man_cap, 0..=127));
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.man_sw, "C at output side");
                    if ui.button("Set").clicked() {
                        self.send(Cmd::SetLc { ind: self.man_ind, cap: self.man_cap, sw: self.man_sw });
                    }
                    if has && ui.button("Copy current").clicked() {
                        self.man_ind = st.ind.unwrap_or(0);
                        self.man_cap = st.cap.unwrap_or(0);
                        self.man_sw = st.sw == Some(1);
                    }
                });
            });
        });
    }

    /// Band buttons, following the radio, and the saved settings.
    fn band_group(&mut self, ui: &mut egui::Ui, connected: bool, has: bool, st: &api::Status) {
        let radio = self.live.lock().unwrap().radio.clone();
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Band").strong());
                let c = ui
                    .checkbox(&mut self.settings.follow, "Follow the radio")
                    .on_hover_text("Reads the frequency from Hamlib rigctld, which GPA100 Server runs, so the bands need no clicking.");
                ui.label("rigctld");
                let r = ui.add_enabled(
                    !self.settings.follow,
                    egui::TextEdit::singleline(&mut self.settings.rigctld).desired_width(120.0),
                );
                if c.changed() || r.lost_focus() {
                    self.save_settings();
                }
                if c.changed() {
                    self.follow.apply(&self.live, self.settings.follow, self.settings.rigctld.trim());
                }
                match &radio {
                    Some(Ok(hz)) => {
                        ui.colored_label(GOOD, format!("{:.3} MHz", *hz as f64 / 1e6));
                    }
                    Some(Err(e)) => {
                        ui.colored_label(WARN, e);
                    }
                    None => {}
                }
            });
            let known = st.band_note.is_some();
            ui.add_enabled_ui(connected && known && !self.settings.follow, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for b in api::BANDS {
                        let on = st.band.as_deref() == Some(b);
                        let saved = st.saved_bands.iter().any(|s| s == b);
                        let text = RichText::new(format!(" {b} ")).size(15.0);
                        let text = if saved { text.color(if on { Color32::WHITE } else { GOOD }) } else { text };
                        let tip = if saved { "Set the L/C saved for this band" } else { "Nothing saved yet: the next good match is" };
                        if ui.add(egui::Button::new(text).selected(on)).on_hover_text(tip).clicked() {
                            self.run_link("band", move |c| c.report(&format!("band={b}")));
                        }
                    }
                });
            });
            if connected && !known {
                ui.colored_label(WARN, "The module's firmware is too old for band memory: update it on the Module firmware tab.");
            } else {
                let note = st.band_note.as_deref().filter(|n| !n.is_empty() && connected);
                ui.label(note.unwrap_or("Pick the radio's band. The last good match there is set before you transmit, and new ones are saved."));
            }
            if self.live.lock().unwrap().via_ble {
                ui.label("Saved settings can be listed and changed over Wi-Fi.");
            } else {
                ui.add_enabled_ui(connected && known, |ui| self.points_list(ui, has, st));
            }
        });
    }

    fn points_list(&mut self, ui: &mut egui::Ui, has: bool, st: &api::Status) {
        ui.horizontal(|ui| {
            let t = if self.show_points { "Hide saved settings" } else { "Saved settings…" };
            if ui.button(t).clicked() {
                self.show_points = !self.show_points;
                if self.show_points {
                    self.points("saved settings", |c| c.memory());
                }
            }
            if ui
                .add_enabled(has && st.band.is_some(), egui::Button::new("Save L/C now"))
                .on_hover_text("Save the present L/C for this band or frequency. Good matches are saved by themselves while you transmit.")
                .clicked()
            {
                self.points("save", |c| c.save_point());
            }
            if let Some(b) = st.band.clone().filter(|b| st.saved_bands.contains(b)) {
                if ui.button(format!("Forget {b}")).clicked() {
                    self.points("forget", move |c| c.forget_points(&b));
                }
            }
        });
        if !self.show_points {
            return;
        }
        let points = self.live.lock().unwrap().points.clone();
        if points.is_empty() {
            ui.label("Nothing saved yet.");
        }
        egui::Grid::new("points").num_columns(5).spacing([16.0, 2.0]).show(ui, |ui| {
            for p in points {
                ui.label(&p.band);
                ui.label(if p.freq == 0 { "whole band".into() } else { format!("{:.3} MHz", p.freq as f64 / 1e6) });
                ui.label(format!("ind {} cap {}", p.ind, p.cap));
                ui.label(if p.sw == 1 { "C at output" } else { "C at input" });
                ui.label(if p.swr > 0.0 { format!("SWR {:.2}", p.swr) } else { "-".into() });
                ui.end_row();
            }
        });
    }

    /// A request that answers with the saved settings: keep them for the list.
    fn points(&self, what: &'static str, f: impl FnOnce(&api::Client) -> api::Result<Vec<api::Point>> + Send + 'static) {
        let live = self.live.clone();
        self.run(what, move |c| {
            let p = f(c)?;
            let n = p.len();
            live.lock().unwrap().points = p;
            Ok(format!("{n} saved"))
        });
    }

    fn firmware_tab(&mut self, ui: &mut egui::Ui) {
        let (connected, fw, job, online) = {
            let l = self.live.lock().unwrap();
            (l.connected, l.firmware.clone(), l.pic_job.clone(), l.tuner_online())
        };
        let fw = fw.unwrap_or_default();

        egui::Grid::new("fw").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            ui.label("Stored in module:");
            ui.label(fw.stored.clone().map(|s| format!("{s}  ({} words)", fw.words)).unwrap_or_else(|| "nothing (automatic update off)".into()));
            ui.end_row();
            ui.label("PIC is running:");
            ui.label(match (&fw.pic, online) {
                (Some(p), _) => p.clone(),
                (None, true) => "unknown (older firmware)".into(),
                (None, false) => "- (tuner not talking)".into(),
            });
            ui.end_row();
            ui.label("Up to date:");
            if fw.stored.is_none() {
                ui.label("-");
            } else if fw.up_to_date {
                ui.colored_label(GOOD, "yes");
            } else {
                ui.colored_label(WARN, "no");
            }
            ui.end_row();
            ui.label("Note:");
            ui.label(&fw.note);
            ui.end_row();
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(".hex file:");
            ui.add(egui::TextEdit::singleline(&mut self.hex_path).desired_width(360.0));
            if ui.button("Browse…").clicked() {
                let mut dlg = rfd::FileDialog::new().add_filter("Intel HEX", &["hex"]);
                let dir = if self.settings.hex_dir.is_empty() {
                    PathBuf::from(&self.hex_path).parent().map(|p| p.to_path_buf())
                } else {
                    Some(PathBuf::from(&self.settings.hex_dir))
                };
                if let Some(d) = dir.filter(|d| d.is_dir()) {
                    dlg = dlg.set_directory(d);
                }
                if let Some(p) = dlg.pick_file() {
                    if let Some(d) = p.parent() {
                        self.settings.hex_dir = d.display().to_string();
                        self.save_settings();
                    }
                    self.hex_path = p.display().to_string();
                }
            }
        });

        ui.add_space(6.0);
        ui.add_enabled_ui(connected, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .button("Store for auto-update")
                    .on_hover_text("Keep this file in the module. It programs the PIC automatically whenever the PIC runs different firmware and there is no RF.")
                    .clicked()
                {
                    if let Some(hex) = self.read_hex() {
                        self.run("store firmware", move |c| c.store_firmware(&hex).map(|f| f.note));
                    }
                }
                if ui.add_enabled(fw.stored.is_some(), egui::Button::new("Remove stored")).clicked() {
                    self.run("remove firmware", |c| c.remove_firmware().map(|f| f.note));
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Program PIC now").on_hover_text("Program this file into the PIC once, now. Needs the tuner's 12 V supply. No RF while it runs.").clicked() {
                    if let Some(hex) = self.read_hex() {
                        let ee = self.write_eeprom;
                        self.run("program", move |c| c.program(&hex, ee).map(|_| "started".into()));
                    }
                }
                ui.checkbox(&mut self.write_eeprom, "Also write EEPROM (replaces your settings)");
                if ui.button("Read chip ID").on_hover_text("Checks the ICSP wiring without changing anything").clicked() {
                    self.run("read chip ID", |c| c.identify().map(|_| "started".into()));
                }
            });
        });

        if let Some(j) = job.filter(|j| j.state != "idle") {
            ui.add_space(8.0);
            let col = match j.state.as_str() {
                "ok" => GOOD,
                "error" => BAD,
                _ => WARN,
            };
            ui.colored_label(col, format!("Programmer: {}  {}", j.state, j.msg));
            if j.state == "busy" || j.state == "queued" {
                ui.add(egui::ProgressBar::new(j.progress as f32 / 100.0).show_percentage());
            }
        }
    }

    /// What is in the chosen .bin file.
    fn bin_build(&mut self) -> std::result::Result<api::Build, String> {
        let modified = std::fs::metadata(&self.bin_path).and_then(|m| m.modified()).ok();
        if let Some(b) = self.bin.as_ref().filter(|b| b.path == self.bin_path && b.modified == modified) {
            return b.build.clone();
        }
        let build = match std::fs::read(&self.bin_path) {
            Ok(d) => api::Build::from_image(&d)
                .ok_or_else(|| "not ATU-100 module firmware, or too old for Wi-Fi updates".to_string()),
            Err(_) => Err("choose atu100-esp32.bin".into()),
        };
        self.bin = Some(BinFile { path: self.bin_path.clone(), modified, build: build.clone() });
        build
    }

    fn update_module(&self, job: esp_update::Job, ctx: egui::Context) {
        let (host, client) = {
            let l = self.live.lock().unwrap();
            (l.host.clone(), l.client())
        };
        if let Some(c) = client {
            esp_update::start(self.live.clone(), host, c, job, ctx);
        }
    }

    fn module_tab(&mut self, ui: &mut egui::Ui) {
        let (connected, host, esp, job, pic) = {
            let l = self.live.lock().unwrap();
            (l.connected, l.host.clone(), l.esp.clone(), l.esp_job.clone(), l.pic_job.clone())
        };
        ui.label("Firmware of the ESP32 module itself. The tuner's own firmware is on the PIC firmware tab.");
        ui.add_space(6.0);
        let running_job = job.as_ref().is_some_and(|j| j.ok.is_none());
        let info = match esp {
            Some(Ok(f)) => Some(f),
            Some(Err(e)) if connected && !running_job => {
                if e.contains("404") {
                    ui.colored_label(WARN, "The module's firmware is too old for Wi-Fi updates. Flash it once over USB.");
                } else {
                    ui.colored_label(BAD, e);
                }
                None
            }
            _ => {
                if !connected && !running_job {
                    ui.label("Not connected to the module.");
                }
                None
            }
        };
        if let Some(f) = &info {
            let show = |b: &Option<api::Build>| b.as_ref().map(|b| b.to_string()).unwrap_or_else(|| "-".into());
            egui::Grid::new("esp").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                ui.label("Module:");
                ui.label(&host);
                ui.end_row();
                ui.label("Running:");
                ui.label(show(&f.running));
                ui.end_row();
                ui.label("Previous:");
                ui.label(show(&f.previous));
                ui.end_row();
                if f.failed.is_some() {
                    ui.label("Did not start:");
                    ui.colored_label(BAD, show(&f.failed));
                    ui.end_row();
                }
            });
            if f.trial {
                ui.colored_label(WARN, "New firmware, still being checked.");
            }
            if !f.fallback {
                ui.colored_label(WARN, "The module cannot go back to old firmware by itself. Flash it once over USB to add that.");
            }
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(".bin file:");
            ui.add(egui::TextEdit::singleline(&mut self.bin_path).desired_width(360.0));
            if ui.button("Browse…").clicked() {
                let mut dlg = rfd::FileDialog::new().add_filter("ESP32 firmware", &["bin"]);
                if let Some(d) = PathBuf::from(&self.bin_path).parent().filter(|d| d.is_dir()) {
                    dlg = dlg.set_directory(d);
                }
                if let Some(p) = dlg.pick_file() {
                    self.bin_path = p.display().to_string();
                }
            }
        });
        let file = self.bin_build();
        match &file {
            Ok(b) if info.as_ref().is_some_and(|f| f.running.as_ref() == Some(b)) => {
                ui.label(format!("In the file: {b} (the module runs this)"));
            }
            Ok(b) => {
                ui.label(format!("In the file: {b}"));
            }
            Err(e) => {
                ui.colored_label(WARN, e);
            }
        }

        ui.add_space(6.0);
        let pic_busy = pic.is_some_and(|j| j.state == "busy" || j.state == "queued");
        let ready = connected && !running_job && !pic_busy && info.as_ref().is_some_and(|f| !f.trial);
        ui.horizontal(|ui| {
            let update = ui
                .add_enabled(ready && file.is_ok(), egui::Button::new("Update module"))
                .on_hover_text("Sends the file and restarts the module. If the new firmware does not get back on Wi-Fi, the module returns to the one it runs now.");
            if update.clicked() {
                match std::fs::read(&self.bin_path) {
                    Ok(bin) => self.update_module(esp_update::Job::Install(bin), ui.ctx().clone()),
                    Err(e) => self.live.lock().unwrap().log(format!("cannot read {}: {e}", self.bin_path)),
                }
            }
            let can_go_back = ready && info.as_ref().is_some_and(|f| f.previous.is_some());
            if !self.confirm_back {
                if ui.add_enabled(can_go_back, egui::Button::new("Go back to previous")).clicked() {
                    self.confirm_back = true;
                }
            } else {
                ui.label("Go back?");
                if ui.add_enabled(can_go_back, egui::Button::new("Yes")).clicked() {
                    self.confirm_back = false;
                    self.update_module(esp_update::Job::GoBack, ui.ctx().clone());
                }
                if ui.button("No").clicked() {
                    self.confirm_back = false;
                }
            }
        });

        if let Some(j) = job {
            ui.add_space(8.0);
            let col = match j.ok {
                Some(true) => GOOD,
                Some(false) => BAD,
                None => WARN,
            };
            ui.colored_label(col, &j.msg);
            if let Some(p) = j.progress {
                ui.add(egui::ProgressBar::new(p).show_percentage());
            } else if j.ok.is_none() {
                ui.spinner();
            }
        }
    }

    fn wifi_tab(&mut self, ui: &mut egui::Ui) {
        let (connected, w) = {
            let l = self.live.lock().unwrap();
            (l.connected, l.wifi.clone())
        };
        match &w {
            Some(w) => {
                egui::Grid::new("wifi").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    ui.label("Mode:");
                    ui.label(match w.mode.as_str() {
                        "client" => "joined a network".to_string(),
                        "setup" => format!("setup access point '{}'", w.setup_ssid),
                        m => m.to_string(),
                    });
                    ui.end_row();
                    ui.label("Network:");
                    ui.label(&w.ssid);
                    ui.end_row();
                    ui.label("Address:");
                    ui.label(w.ip.clone().unwrap_or_else(|| "-".into()));
                    ui.end_row();
                    ui.label("Settings from:");
                    ui.label(if w.saved { "saved in the module" } else { "built into the firmware (cfg.toml)" });
                    ui.end_row();
                });
            }
            None => {
                ui.label(if connected { "Reading…" } else { "Not connected to the module." });
            }
        }

        ui.add_space(10.0);
        ui.add_enabled_ui(connected, |ui| {
            ui.group(|ui| {
                ui.label(RichText::new("Join another network").strong());
                ui.horizontal(|ui| {
                    ui.label("Network name");
                    ui.text_edit_singleline(&mut self.new_ssid);
                });
                ui.horizontal(|ui| {
                    ui.label("Password     ");
                    ui.add(egui::TextEdit::singleline(&mut self.new_psk).password(true));
                });
                if ui.button("Save and restart module").clicked() {
                    let (s, p) = (self.new_ssid.trim().to_string(), self.new_psk.clone());
                    self.new_psk.clear();
                    self.run("Wi-Fi", move |c| {
                        c.set_wifi(&s, &p).map(|_| format!("saved '{s}'; the module restarts and joins it. Press Find if its address changes."))
                    });
                }
            });
            ui.add_space(6.0);
            if ui
                .button("Forget saved network")
                .on_hover_text("The module goes back to the network built into its firmware, or to its setup access point")
                .clicked()
            {
                self.run("Wi-Fi", |c| c.forget_wifi().map(|_| "forgotten; the module restarts".into()));
            }
        });
    }

    fn bridge_tab(&mut self, ui: &mut egui::Ui) {
        let (clients, err) = {
            let l = self.live.lock().unwrap();
            (l.bridge_clients, l.bridge_error.clone())
        };
        ui.label("Other programs can use the tuner through this app with a simple text protocol over TCP.");
        ui.add_space(6.0);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut self.settings.bridge_enabled, "Bridge on").changed();
            ui.label("Port");
            let r = ui.add(egui::TextEdit::singleline(&mut self.port_edit).desired_width(60.0));
            if r.lost_focus() {
                if let Ok(p) = self.port_edit.trim().parse::<u16>() {
                    if p != self.settings.bridge_port && p > 0 {
                        self.settings.bridge_port = p;
                        changed = true;
                    }
                }
                self.port_edit = self.settings.bridge_port.to_string();
            }
            changed |= ui
                .checkbox(&mut self.settings.bridge_lan, "Allow other computers")
                .on_hover_text("Off: only programs on this PC can connect. On: anyone on your network can.")
                .changed();
        });
        if changed {
            self.save_settings();
            self.bridge.apply(&self.live, self.settings.bridge_enabled, self.settings.bridge_port, self.settings.bridge_lan);
        }
        match err {
            Some(e) => {
                ui.colored_label(BAD, e);
            }
            None if self.settings.bridge_enabled => {
                let host = if self.settings.bridge_lan { "this PC's address" } else { "127.0.0.1" };
                ui.colored_label(GOOD, format!("Listening on {host}, port {}. {clients} connected.", self.settings.bridge_port));
            }
            None => {
                ui.label("Bridge is off.");
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Commands (one per line, replies are one line)").strong());
        ui.label(
            RichText::new(
                "STATUS                 -> STATUS module=1 tuner=1 swr=1.25 power=12.3 l_uh=1.20 c_pf=100 ind=5 cap=12 sw=1 auto=1 bypass=0 tuning=0 overload=0 freq=14074000 band=20m\n\
                 WATCH ON | WATCH OFF   -> OK, then a STATUS line whenever it changes\n\
                 TUNE                   -> OK\n\
                 BYPASS ON | OFF        -> OK\n\
                 AUTO ON | OFF          -> OK\n\
                 SET <ind> <cap> <sw>   -> OK   (0-127, 0-127, 0/1)\n\
                 FREQ <hz> | BAND <20m> -> OK band=20m   recalls the saved L/C\n\
                 RESET | WAKE           -> OK\n\
                 HELP | QUIT\n\
                 Errors: ERR <message>",
            )
            .monospace(),
        );
        ui.add_space(4.0);
        ui.label(format!("Try it: open PowerShell and run   telnet 127.0.0.1 {}", self.settings.bridge_port));
        ui.label(RichText::new("(Telnet is a Windows optional feature; any TCP terminal such as PuTTY in Raw mode works too.)").weak());
    }

    fn log_tab(&mut self, ui: &mut egui::Ui) {
        let lines: Vec<String> = self.live.lock().unwrap().log.iter().cloned().collect();
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false; 2]).show(ui, |ui| {
            for l in lines {
                ui.label(RichText::new(l).monospace());
            }
        });
    }
}

fn big(ui: &mut egui::Ui, label: &str, value: Option<String>, col: Color32) {
    ui.group(|ui| {
        ui.set_min_width(110.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(label).weak());
            ui.label(RichText::new(value.unwrap_or_else(|| "--".into())).size(28.0).color(col).strong());
        });
    });
}

/// The ESP32 build output (build-all.bat), if it is on this PC.
fn default_bin() -> String {
    let p = "D:\\atu-tgt\\atu100-esp32.bin";
    if std::path::Path::new(p).is_file() { p.into() } else { String::new() }
}

/// The PIC build output, if this app sits in the project folder.
fn default_hex() -> String {
    let candidates = [
        std::env::current_dir().ok().map(|d| d.join("../pic/build/ATU100-ESP32.hex")),
        std::env::current_dir().ok().map(|d| d.join("pic/build/ATU100-ESP32.hex")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.is_file())
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string().trim_start_matches(r"\\?\").to_string())
        .unwrap_or_default()
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            ui.add_space(2.0);
        });
        egui::CentralPanel::default_margins().show(ui, |ui| {
            self.tabs(ui);
            let via_ble = self.live.lock().unwrap().via_ble;
            if via_ble && matches!(self.tab, Tab::Firmware | Tab::Module | Tab::Wifi) {
                ui.label("This needs Wi-Fi. Bluetooth is for operating the tuner; press Connect or Find to use Wi-Fi.");
                return;
            }
            match self.tab {
                Tab::Tuner => {
                    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| self.tuner_tab(ui));
                }
                Tab::Firmware => self.firmware_tab(ui),
                Tab::Module => self.module_tab(ui),
                Tab::Wifi => self.wifi_tab(ui),
                Tab::Bridge => self.bridge_tab(ui),
                Tab::Log => self.log_tab(ui),
            }
        });
    }
}

/// The largest image in app_icon.ico (all its images are PNG), for the window's title bar.
fn window_icon() -> Option<egui::IconData> {
    let ico: &[u8] = include_bytes!("../app_icon.ico");
    let count = u16::from_le_bytes([*ico.get(4)?, *ico.get(5)?]) as usize;
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let e = ico.get(6 + 16 * i..22 + 16 * i)?;
        let w = if e[0] == 0 { 256 } else { e[0] as u32 };
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let data = ico.get(off..off + size)?;
        if data.starts_with(b"\x89PNG") && best.is_none_or(|(bw, _)| w > bw) {
            best = Some((w, data));
        }
    }
    eframe::icon_data::from_png_bytes(best?.1).ok()
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default();
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("WR9R ESP32-ATU100")
            .with_inner_size([760.0, 520.0])
            .with_min_inner_size([560.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native("ATU-100 Panel", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
