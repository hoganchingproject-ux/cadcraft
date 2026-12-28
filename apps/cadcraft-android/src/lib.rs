//! CADCraft Viewer for Android: [`cadcraft_ui_egui::viewer`] in an Android activity.
//!
//! `android/` holds the Java activity, which asks Android for a file and copies it here, the
//! manifest, and `build-apk.sh`, which makes the APK. `dwg_worker.rs` reads DWG files. On other systems this crate is empty.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_os = "android")]
mod android;
