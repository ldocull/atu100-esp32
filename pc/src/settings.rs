//! Settings kept in %APPDATA%\ATU100-Panel\settings.json.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Module address (IP or host name). Empty: search at start.
    pub host: String,
    pub bridge_enabled: bool,
    pub bridge_port: u16,
    /// Accept bridge connections from other computers, not just this one.
    pub bridge_lan: bool,
    /// Follow the radio through Hamlib rigctld.
    pub follow: bool,
    pub rigctld: String,
    /// Last folder a .hex file was opened from.
    pub hex_dir: String,
    /// Connect over Bluetooth at start instead of Wi-Fi.
    pub bluetooth: bool,
    /// Bluetooth name to look for ("ATU-100 WR9R"); empty: the first "ATU…".
    pub ble_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { host: String::new(), bridge_enabled: true, bridge_port: 4590, bridge_lan: false, follow: false, rigctld: "127.0.0.1:4532".into(), hex_dir: String::new(), bluetooth: false, ble_name: String::new() }
    }
}

fn path() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("ATU100-Panel");
    Some(dir.join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(t) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, t);
            }
        }
    }
}
