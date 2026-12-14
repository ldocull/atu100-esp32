# ESP32 firmware (Rust, ESP-IDF)

Target: **ESP32-WROOM-32 DevKit** (classic ESP32, Xtensa). It flashes and logs over its USB port.

## One-time setup

1. **Rust:** install from <https://rustup.rs>.
2. **Espressif toolchain:** run `cargo install espup` and then `espup install`. On Linux or macOS,
   also run `. ~/export-esp.sh` in each new shell, or add it to your profile. On Windows, espup
   sets this up for you.
3. **Build and flash helpers:** run `cargo install ldproxy espflash`.
4. **USB driver:** DevKits use a CP210x or CH340 USB-serial chip. Windows usually installs the
   driver by itself.
5. **VS Code:** open this folder, or the repo's `atu100-esp32.code-workspace`, and accept the
   recommended extensions.

The first build downloads and compiles ESP-IDF v5.5.5 into `~/.espressif`, which takes 10 to 20
minutes. Later builds are quick.

## Everyday use

| What | How |
| --- | --- |
| Build, flash and watch the log | **Flash** button, or the task **Flash & monitor (USB)**, or `cargo run --release` |
| Log only | Task **Monitor only** (`espflash monitor`) |
| Test the logic on your PC | **Test** button, or the task **Test logic on PC** |
| Start over (clears Wi-Fi and memories) | Task **Erase flash** |

## Layout

- `src/logic/`: pure logic with unit tests, no hardware access. Covers the PIC line protocol
  (`pic_link.rs`), the frequency → L/C memory (`memory.rs`), and the band table (`band.rs`).
- `src/main.rs`: firmware. For now, it opens the PIC link and logs what the PIC says. Wi-Fi setup,
  UDP discovery, the port 4649 `tuner::` server and rigctld polling come in step 3.
