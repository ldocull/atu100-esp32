fn main() {
    // cfg.toml holds the Wi-Fi settings; copy cfg.toml.example to start.
    if !std::path::Path::new("cfg.toml").exists() {
        println!("cargo:warning=cfg.toml not found: Wi-Fi will start as an open access point 'ATU-100'");
    }
    println!("cargo:rerun-if-changed=cfg.toml");
    embuild::espidf::sysenv::output();
}
