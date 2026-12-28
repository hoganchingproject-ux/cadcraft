//! The DWG reader in a process of its own (`cadcraft_io::dwg_worker`): a file that kills it costs
//! that one file, not the viewer. The APK holds this program as `libdwg_worker.so`, because Android
//! starts only what it unpacked among an app's libraries.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

fn main() {
    #[cfg(target_os = "android")]
    if let Some(code) = cadcraft_io::dwg_worker::serve_if_asked() {
        std::process::exit(code);
    }
    eprintln!("CADCraft Viewer starts this program to read a DWG");
    std::process::exit(2);
}
