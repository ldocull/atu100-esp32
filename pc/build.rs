fn main() {
    println!("cargo:rerun-if-changed=app_icon.ico");
    // Embed the icon and version info in the .exe (Explorer, taskbar, Alt-Tab).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("app_icon.ico");
        res.set("ProductName", "ATU-100 Panel");
        res.set("FileDescription", "ATU-100 Panel");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed Windows icon: {e}");
        }
    }
}
