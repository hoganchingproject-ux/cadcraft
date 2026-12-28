//! The entry points Android calls, and the way to the Java activity (`MainActivity.java`).

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard, PoisonError};

use cadcraft_engine::Session;
use cadcraft_io::dwg_worker;
use cadcraft_ui_egui::viewer::{self, Viewer};
use cadcraft_ui_egui::{CadApp, Services};
use jni::objects::{JClass, JObject, JString};
use jni::{EnvUnowned, JavaVM, jni_sig, jni_str};
use winit::platform::android::activity::AndroidApp;

/// A file the activity copied into the app's cache, or why it could not.
type File = Result<PathBuf, String>;

/// Where the activity's files go: to the viewer once it runs, and until then they wait here (the
/// app may have been started by opening a drawing in another app).
enum Inbox {
    Waiting(Vec<File>),
    Running(Sender<File>, egui::Context),
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox::Waiting(Vec::new()));

fn inbox() -> MutexGuard<'static, Inbox> {
    INBOX.lock().unwrap_or_else(PoisonError::into_inner)
}

fn arrived(file: File) {
    match &mut *inbox() {
        Inbox::Waiting(files) => files.push(file),
        Inbox::Running(to, ctx) => {
            // Fails only while the viewer is being closed.
            let _ = to.send(file);
            ctx.request_repaint();
        }
    }
}

/// `MainActivity.opened`: the file at `path` is there to be opened.
#[allow(unsafe_code)] // Android finds it by its name.
#[unsafe(no_mangle)]
extern "system" fn Java_org_cadcraft_viewer_MainActivity_opened<'a>(env: EnvUnowned<'a>, _: JClass<'a>, path: JString<'a>) {
    text(env, &path, |path| Ok(PathBuf::from(path)));
}

/// `MainActivity.failed`: the file chosen could not be copied, and why.
#[allow(unsafe_code)] // Android finds it by its name.
#[unsafe(no_mangle)]
extern "system" fn Java_org_cadcraft_viewer_MainActivity_failed<'a>(env: EnvUnowned<'a>, _: JClass<'a>, why: JString<'a>) {
    text(env, &why, Err);
}

fn text(mut env: EnvUnowned<'_>, s: &JString<'_>, file: impl FnOnce(String) -> File) {
    env.with_env(|env| -> jni::errors::Result<()> {
        arrived(file(s.try_to_string(env)?));
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

/// Have the activity show Android's file picker.
#[allow(unsafe_code)] // The virtual machine and the activity arrive as raw pointers.
fn pick(app: &AndroidApp) -> jni::errors::Result<()> {
    // SAFETY: both are valid for as long as `app` is, and the activity's reference is only
    // borrowed (`JObject` does not delete what it points to).
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        env.call_method(&activity, jni_str!("pick"), jni_sig!("()V"), &[])?;
        Ok(())
    })
}

/// Where Android unpacked the DWG reader (`dwg_worker.rs`).
#[allow(unsafe_code)] // The virtual machine and the activity arrive as raw pointers.
fn worker(app: &AndroidApp) -> jni::errors::Result<String> {
    // SAFETY: as in `pick`.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let path = env.call_method(&activity, jni_str!("worker"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        env.cast_local::<JString>(path)?.try_to_string(env)
    })
}

struct Shell(CadApp);

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.0.logic(ctx);
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.0.raw_input_hook(ctx, raw);
        self.0.before_input(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}

fn create(cc: &eframe::CreationContext<'_>, android: AndroidApp) -> Shell {
    cadcraft_ui_egui::framework::install_headless(&cc.egui_ctx);
    let (to, files) = std::sync::mpsc::channel();
    if let Inbox::Waiting(waiting) = std::mem::replace(&mut *inbox(), Inbox::Running(to.clone(), cc.egui_ctx.clone())) {
        for file in waiting {
            let _ = to.send(file);
        }
    }
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.viewer = Some(Viewer::new(
        move || {
            if let Err(e) = pick(&android) {
                log::error!("the file picker did not open: {e}");
            }
        },
        files,
    ));
    viewer::prepare(&mut app);
    if let Some(rs) = &cc.wgpu_render_state {
        app.set_wgpu(rs, None);
    }
    Shell(app)
}

#[allow(unsafe_code)] // `android-activity` finds it by its name.
#[unsafe(no_mangle)]
fn android_main(android: AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("cadcraft"));
    match worker(&android) {
        Ok(path) => dwg_worker::use_worker(path.into(), vec![dwg_worker::WORKER_ARG.into()]),
        Err(e) => log::error!("the DWG reader was not found: {e}"),
    }
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |_, _| Err("the viewer does not save".into()),
        plot: None,
    });
    cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let options = eframe::NativeOptions { android_app: Some(android.clone()), ..Default::default() };
    if let Err(e) = eframe::run_native("CADCraft Viewer", options, Box::new(|cc| Ok(Box::new(create(cc, android))))) {
        log::error!("CADCraft Viewer stopped: {e}");
    }
    // Android keeps the process for the next start, but an event loop runs only once in one.
    std::process::exit(0);
}
