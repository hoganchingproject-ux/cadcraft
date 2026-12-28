# CADCraft Viewer for Android

Open a DWG or DXF drawing on a phone or tablet, look at it, turn layers on and off, and measure.
It never changes or saves a drawing, and has no network access.

- **Drag** moves the drawing, **pinch** zooms, **a double tap** fits it to the screen.
- **Tap** an object to see what it is; a dimension shows its value.
- **Measure**: touch near two points. Hold and slide to aim with the magnifier; the point is
  placed where the finger is lifted, on the nearest corner, middle, crossing or line. Two fingers
  still move and zoom.

The interface is `crates/ui-egui/src/viewer.rs`; this app puts it in an Android activity.
DWG files are read by a program of their own in the APK (`src/dwg_worker.rs`), so a file that breaks
the reader does not end the app. `android/build-apk.sh OUT.apk` builds it, and `android/try-out.sh` opens a drawing on an emulated
phone. Android 9 or later, 64-bit ARM.
