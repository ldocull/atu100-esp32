//! Reads the Wi-Fi settings from cfg.toml (section [atu100-esp32]) and hands
//! them to the code as ATU_CFG_* environment variables. The toml-cfg crate
//! did this before, but it finds cfg.toml by looking for a folder named
//! "target" in the build path, and this project builds in D:/atu-tgt.

fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("cfg.toml");
    println!("cargo:rerun-if-changed={}", path.display());

    let mut ssid = String::new();
    let mut psk = String::new();
    let mut hostname = String::from("atu100");
    let mut callsign = String::new();

    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let mut in_section = false;
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('[') {
                    in_section = line == "[atu100-esp32]";
                    continue;
                }
                if !in_section || line.starts_with('#') {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else { continue };
                let value = match parse_string(value.trim()) {
                    Some(v) => v,
                    None => panic!("cfg.toml: {} must be a quoted string", key.trim()),
                };
                match key.trim() {
                    "wifi_ssid" => ssid = value,
                    "wifi_psk" => psk = value,
                    "hostname" => hostname = value,
                    "callsign" => callsign = value,
                    other => println!("cargo:warning=cfg.toml: unknown setting '{other}' ignored"),
                }
            }
            if ssid.is_empty() {
                println!("cargo:warning=cfg.toml has no wifi_ssid: Wi-Fi will start as an open access point 'ATU-100'");
            }
        }
        Err(_) => println!(
            "cargo:warning=cfg.toml not found: Wi-Fi will start as an open access point 'ATU-100'"
        ),
    }

    println!("cargo:rustc-env=ATU_CFG_WIFI_SSID={ssid}");
    println!("cargo:rustc-env=ATU_CFG_WIFI_PSK={psk}");
    println!("cargo:rustc-env=ATU_CFG_HOSTNAME={hostname}");
    println!("cargo:rustc-env=ATU_CFG_CALLSIGN={callsign}");
    embuild::espidf::sysenv::output();
}

/// A TOML basic ("...") or literal ('...') string, with an optional trailing comment.
fn parse_string(v: &str) -> Option<String> {
    let mut chars = v.chars();
    let quote = chars.next().filter(|&c| c == '"' || c == '\'')?;
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == quote {
            let rest = chars.as_str().trim();
            return (rest.is_empty() || rest.starts_with('#')).then_some(out);
        }
        if c == '\\' && quote == '"' {
            match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            }
        } else {
            out.push(c);
        }
    }
    None
}
