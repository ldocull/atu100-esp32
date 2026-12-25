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
    let mut oled_type = String::from("5");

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
                    "oled_type" => {
                        assert!(matches!(value.as_str(), "2" | "3" | "4" | "5"), "cfg.toml: oled_type must be \"2\" to \"5\"");
                        oled_type = value;
                    }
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
    println!("cargo:rustc-env=ATU_CFG_OLED_TYPE={oled_type}");
    embuild::espidf::sysenv::output();
    keep_bootloader();
}

/// Copies the bootloader ESP-IDF just built to .embuild/bootloader.bin, where
/// espflash.toml looks for it. esp-idf-sys puts a copy in the target folder
/// too, but where it lands depends on how the cargo version arranges that
/// folder, so espflash can't rely on it.
fn keep_bootloader() {
    let to = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".embuild").join("bootloader.bin");
    // back again if it was deleted
    println!("cargo:rerun-if-changed={}", to.display());

    // The linker arguments name ESP-IDF's own build folder.
    let args = std::env::var("DEP_ESP_IDF_SVC_EMBUILD_LINK_ARGS").unwrap_or_default();
    let Some(dir) = value_after(&args, "--ldproxy-cwd") else {
        panic!("cannot tell where ESP-IDF was built, so there is no bootloader to flash");
    };
    let from = std::path::Path::new(&dir).join("bootloader").join("bootloader.bin");
    let copy = || -> std::io::Result<()> {
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(&from, &to)?;
        // keep the original's time: a newer file would make cargo run this again every time
        let time = std::fs::metadata(&from)?.modified()?;
        std::fs::OpenOptions::new().write(true).open(&to)?.set_modified(time)
    };
    if let Err(e) = copy() {
        panic!("cannot copy the bootloader {} to {}: {e}", from.display(), to.display());
    }
}

/// The word after `key`, which may be in double quotes.
fn value_after(args: &str, key: &str) -> Option<String> {
    let rest = args.split_once(key)?.1.trim_start();
    let v = match rest.strip_prefix('"') {
        Some(r) => r.split('"').next(),
        None => rest.split_whitespace().next(),
    }?;
    (!v.is_empty()).then(|| v.to_string())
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
