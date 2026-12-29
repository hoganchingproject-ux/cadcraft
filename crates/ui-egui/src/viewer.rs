//! A touch viewer: open a drawing, look at it, turn layers on and off and measure. The Android
//! app shows it instead of the desktop interface ([`CadApp::viewer`]).
//!
//! The drawing area is the desktop's ([`crate::canvas`]). Touches that start on it never reach
//! egui: [`Viewer::take_input`] takes them out of the frame's input and turns them into pans,
//! zooms and points, so a finger draws no selection window. Nothing here saves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use cadcraft_engine::snap::{SnapHit, mode, tracking::CursorQuery};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec2;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, pos2, vec2};
use serde_json::json;

use crate::CadApp;
use crate::canvas::{self, Xf, lens};
use crate::theme::Tokens;

/// The least height of what a finger presses (points).
const TOUCH: f32 = 48.0;
/// How far a finger may move (points) and how long it may stay (seconds) for a tap.
const TAP_SLOP: f32 = 12.0;
const TAP_TIME: f64 = 0.5;
/// How near a finger has to come to what it means (points).
const REACH: f64 = 24.0;
/// Two taps within this time (seconds) and distance (points) fit the drawing to the screen.
const DOUBLE_TIME: f64 = 0.35;
const DOUBLE_SLOP: f32 = 32.0;
/// The magnifier: its side, how far above the finger it is (points) and how much it enlarges.
const LENS: f32 = 132.0;
const LENS_UP: f32 = 56.0;
const LENS_ZOOM: f64 = 3.0;
/// The width of the screen a drawing was saved on, over its height.
const SAVED_ASPECT: f64 = 1.6;
/// How long a message stays (milliseconds).
const MESSAGE_MS: f64 = 5000.0;

/// What one finger does on the drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Moves the drawing; a tap says what is there.
    #[default]
    Look,
    /// Places the two points of a distance.
    Measure,
}

/// What the fingers on the drawing did since the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Did {
    Pan(egui::Vec2),
    /// Two fingers: the factor between their distances, and where their middle was and is.
    Zoom(f64, Pos2, Pos2),
    /// A finger tapped here, at this time.
    Tap(Pos2, f64),
    /// The finger placing a point was lifted here.
    Place(Pos2),
}

/// The fingers that went down on the drawing.
#[derive(Default)]
struct Fingers {
    /// Where each finger on the screen is, if the first went down on the drawing.
    at: BTreeMap<u64, Pos2>,
    /// The first finger went down on the drawing: every event until the next one is ours, the
    /// pointer events egui's backend makes of the first finger included.
    ours: bool,
    /// Where and when the first finger went down.
    down: Option<(Pos2, f64)>,
    /// It has moved further than a tap may.
    moved: bool,
    /// A second finger came down: what the others do until all are up is part of that gesture.
    several: bool,
}

/// One end of a measured distance.
#[derive(Clone, Copy, Debug, PartialEq)]
struct End {
    /// Where it is on what is shown (paper coordinates on a layout).
    at: Vec2,
    /// It is a point of the model seen through a layout's viewport, or the model itself is shown.
    model: bool,
}

/// A measured distance.
#[derive(Clone, Debug, PartialEq)]
pub struct Measured {
    ends: [End; 2],
    /// The distance and its parts along X and Y, as the drawing writes lengths.
    pub distance: String,
    pub dx: String,
    pub dy: String,
}

impl Measured {
    /// Measured on a layout's sheet, not in the building.
    pub fn on_paper(&self) -> bool {
        self.ends.iter().any(|e| !e.model)
    }
}

/// The viewer's state.
#[derive(Default)]
pub struct Viewer {
    pub tool: Tool,
    fingers: Fingers,
    did: Vec<Did>,
    /// The drawing area and what lies on it, as last drawn: a finger there is egui's.
    area: Option<Rect>,
    over: Vec<Rect>,
    /// The drawing and the layout what follows belongs to.
    shown: Option<(u64, String)>,
    /// What was on the screen before, and whether what is there now is new: its view is still to be
    /// made to fit.
    seen: BTreeSet<(u64, String)>,
    fresh: bool,
    first: Option<End>,
    pub measured: Option<Measured>,
    /// What the tapped object is.
    pub info: Option<(String, Vec<(String, String)>)>,
    pub layers: bool,
    last_tap: Option<(Pos2, f64)>,
    around: lens::Around,
    /// Asks the system for a file; the answer comes through `files`.
    pick: Option<Box<dyn Fn()>>,
    files: Option<Receiver<Result<PathBuf, String>>>,
}

impl Viewer {
    /// `pick` shows the system's file picker. The files chosen there, and those another app opens
    /// with this one, arrive on `files`.
    pub fn new(pick: impl Fn() + 'static, files: Receiver<Result<PathBuf, String>>) -> Self {
        Viewer { pick: Some(Box::new(pick)), files: Some(files), ..Viewer::default() }
    }

    /// Take the touches on the drawing, and the pointer events made of them, out of `raw`.
    pub fn take_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
        raw.events.retain(|e| match e {
            // An open list, such as that of the layouts, lies over the drawing.
            egui::Event::Touch { phase: egui::TouchPhase::Start, pos, .. } if self.fingers.at.is_empty() && egui::Popup::is_any_open(ctx) => {
                self.beside_list(ctx, *pos)
            }
            egui::Event::Touch { id, phase, pos, .. } => !self.touch(id.0, *phase, *pos, now),
            egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } | egui::Event::PointerGone => !self.fingers.ours,
            _ => true,
        });
        // egui's backend asks for no frame when a finger moves that egui knows nothing of.
        if !self.fingers.at.is_empty() || !self.did.is_empty() {
            ctx.request_repaint();
        }
    }

    /// The first finger goes down while a list is open: on what lies above the drawing it is
    /// egui's, and on the drawing it closes the list and does nothing more. Returns whether egui is
    /// to hear of it.
    fn beside_list(&mut self, ctx: &egui::Context, pos: Pos2) -> bool {
        let above = ctx.layer_id_at(pos).is_some_and(|l| l.order != egui::Order::Background);
        let f = &mut self.fingers;
        f.ours = !above && self.area.is_some_and(|a| a.contains(pos));
        if f.ours {
            // As the rest of a gesture whose other fingers are up: it neither taps nor places.
            f.several = true;
            egui::Popup::close_all(ctx);
            ctx.request_repaint();
        }
        !f.ours
    }

    /// Follow one finger. Returns whether it is on the drawing.
    fn touch(&mut self, id: u64, phase: egui::TouchPhase, pos: Pos2, now: f64) -> bool {
        let f = &mut self.fingers;
        match phase {
            egui::TouchPhase::Start => {
                if f.at.is_empty() {
                    f.ours = self.area.is_some_and(|a| a.contains(pos)) && !self.over.iter().any(|r| r.contains(pos));
                    (f.down, f.moved, f.several) = (Some((pos, now)), false, false);
                } else {
                    f.several = true;
                }
                if f.ours {
                    f.at.insert(id, pos);
                }
            }
            egui::TouchPhase::Move if f.ours => {
                let Some(was) = f.at.insert(id, pos) else {
                    f.at.remove(&id);
                    return true;
                };
                if let Some(other) = f.at.iter().find(|(k, _)| **k != id).map(|(_, p)| *p) {
                    let (before, after) = (was.distance(other), pos.distance(other));
                    let factor = if before > 1.0 && after > 1.0 { f64::from(after / before) } else { 1.0 };
                    self.did.push(Did::Zoom(factor, was.lerp(other, 0.5), pos.lerp(other, 0.5)));
                } else if let Some((down, _)) = f.down
                    && !f.several
                    && (f.moved || down.distance(pos) > TAP_SLOP)
                {
                    // The first step past a tap also makes up for the way the drawing stayed.
                    let from = if f.moved { was } else { down };
                    f.moved = true;
                    if self.tool == Tool::Look {
                        self.did.push(Did::Pan(pos - from));
                    }
                }
            }
            egui::TouchPhase::End if f.ours => {
                // A busy phone may tell of a quick drag only by where it ended.
                if f.at.get(&id).is_some_and(|was| *was != pos) {
                    self.touch(id, egui::TouchPhase::Move, pos, now);
                }
                let f = &mut self.fingers;
                f.at.remove(&id);
                if f.at.is_empty() && !f.several {
                    let quick = !f.moved && f.down.is_some_and(|(_, at)| now - at < TAP_TIME);
                    match self.tool {
                        Tool::Measure => self.did.push(Did::Place(pos)),
                        Tool::Look if quick => self.did.push(Did::Tap(pos, now)),
                        Tool::Look => {}
                    }
                }
            }
            egui::TouchPhase::Cancel if f.ours => {
                f.at.remove(&id);
                f.several = true;
            }
            _ => {}
        }
        self.fingers.ours
    }

    /// Where the finger that places a point is.
    fn aim(&self) -> Option<Pos2> {
        (self.tool == Tool::Measure && !self.fingers.several).then(|| self.fingers.at.values().next().copied()).flatten()
    }

    fn clear(&mut self) {
        (self.first, self.measured, self.info) = (None, None, None);
    }
}

/// The settings a viewer needs, whatever a drawing or a profile says.
pub fn prepare(app: &mut CadApp) {
    let ui = &mut app.ui;
    (ui.show_viewcube, ui.show_command_line, ui.show_toolsets, ui.show_palettes) = (false, false, false, false);
    snaps(&mut app.session);
}

/// Points come from what is drawn, and from nothing else: no grid, no ortho, no tracking.
fn snaps(s: &mut Session) {
    let set = &mut s.settings;
    set.osmode = mode::END | mode::MID | mode::CEN | mode::QUA | mode::INT | mode::PER | mode::NEA;
    (set.orthomode, set.polarmode, set.otrack, set.gridmode, set.snapmode, set.dynmode) = (false, false, false, false, false, false);
}

/// The view as it is now: a frame's moves and zooms follow each other.
fn view_now(app: &CadApp, rect: Rect) -> Option<Xf> {
    let v = app.session.state().ok()?.view();
    Some(Xf { rect, center: v.center, scale: f64::from(rect.height()) / v.height.max(1e-12), twist: v.twist })
}

/// What the point at `pos` (screen) snaps to.
fn snap_at(app: &mut CadApp, xf: &Xf, pos: Pos2) -> Option<SnapHit> {
    snaps(&mut app.session);
    let base = app.viewer.as_ref().and_then(|v| v.first).map(|e| e.at);
    let q = CursorQuery { base, deferred: false, corner: false, aperture: REACH / xf.scale, tol: 0.0, now: 0.0, shift: false };
    app.session.snap_cursor(xf.to_world(pos), &q).snap
}

/// Lengths without the zeros that say nothing: `5400.0000` is `5400`.
fn tidy(length: &str) -> String {
    if length.contains('.') && length.parse::<f64>().is_ok() {
        length.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        length.to_string()
    }
}

/// The value after `label` in DIST's report.
fn reported(line: &str, label: &str) -> Option<String> {
    let rest = line.split_once(label)?.1;
    Some(tidy(rest.split(",  ").next()?.trim()))
}

/// Do what the fingers did.
fn act(app: &mut CadApp, rect: Rect) {
    let did = app.viewer.as_mut().map(|v| std::mem::take(&mut v.did)).unwrap_or_default();
    for d in did {
        let Some(xf) = view_now(app, rect) else { return };
        match d {
            Did::Pan(by) => pan(app, &xf, by),
            Did::Zoom(factor, was, now) => {
                let _ = app.session.zoom_about(factor, xf.to_world(was));
                if let Some(xf) = view_now(app, rect) {
                    pan(app, &xf, now - was);
                }
            }
            Did::Tap(at, time) => tap(app, &xf, at, time),
            Did::Place(at) => place(app, &xf, at),
        }
    }
}

fn pan(app: &mut CadApp, xf: &Xf, by: egui::Vec2) {
    if let Ok(st) = app.session.state_mut() {
        let v = st.view();
        st.set_view_quiet(cadcraft_engine::View { center: v.center - xf.screen_delta_to_world(by), ..v });
    }
}

/// A tap says what is there; a second one right after it fits the drawing to the screen.
fn tap(app: &mut CadApp, xf: &Xf, at: Pos2, time: f64) {
    let Some(v) = &mut app.viewer else { return };
    if v.last_tap.take().is_some_and(|(p, t)| time - t < DOUBLE_TIME && p.distance(at) < DOUBLE_SLOP) {
        v.info = None;
        fit(app);
        return;
    }
    v.last_tap = Some((at, time));
    let world = xf.to_world(at);
    let hit = app
        .session
        .state()
        .ok()
        .and_then(|st| cadcraft_engine::select::pick_in(&st.pick_doc(), &st.edit_space(), st.viewport_frozen(), world, 0.5 * REACH / xf.scale));
    let info = hit.and_then(|h| lens::describe(app, h, world));
    if let Some(v) = &mut app.viewer {
        v.info = info;
    }
}

fn fit(app: &mut CadApp) {
    if let Err(e) = app.session.execute("zoom.extents", &json!({})) {
        app.set_status(e.to_string());
    }
}

/// Place a point of a distance: the first starts DIST, the second ends it, so what is measured is
/// what DIST measures (through a layout's viewport, in the model).
fn place(app: &mut CadApp, xf: &Xf, at: Pos2) {
    let model = app.session.state().is_ok_and(|st| st.space == cadcraft_doc::Space::Model);
    let hit = snap_at(app, xf, at);
    if hit.is_none() && !model {
        // A point of the empty sheet measures nothing in the building.
        app.set_status(crate::tl!("Touch closer to a line or a corner"));
        return;
    }
    let end = End { at: hit.map_or_else(|| xf.to_world(at), |h| h.point), model: model || hit.is_some_and(|h| h.viewport.is_some()) };
    let first = app.viewer.as_ref().and_then(|v| v.first);
    if first.is_none() {
        app.session.cancel();
        if let Err(e) = app.session.start("dist") {
            app.set_status(e.to_string());
            return;
        }
    }
    let said = app.session.log.len();
    let taken = match hit {
        Some(h) => app.session.input_snapped(h),
        None => app.session.input(Input::Point(end.at)),
    };
    let Some(v) = &mut app.viewer else { return };
    match (taken, first) {
        (Err(e), _) => {
            v.first = None;
            app.set_status(e.to_string());
        }
        (Ok(()), None) => (v.first, v.measured) = (Some(end), None),
        (Ok(()), Some(first)) => {
            let report = app.session.log.get(said..).unwrap_or_default().join("\n");
            let value = |label| report.lines().find_map(|l| reported(l, label));
            v.first = None;
            v.measured = value("Distance = ").map(|distance| Measured {
                ends: [first, end],
                distance,
                dx: value("Delta X = ").unwrap_or_default(),
                dy: value("Delta Y = ").unwrap_or_default(),
            });
        }
    }
}

/// Open the files that arrived; one drawing is open at a time.
fn open_arrived(app: &mut CadApp) {
    let Some(files) = app.viewer.as_ref().and_then(|v| v.files.as_ref()) else { return };
    let Some(file) = files.try_iter().last() else { return };
    match file {
        Ok(path) => {
            app.cancel_opening();
            app.session.cancel();
            if let Err(e) = app.session.execute("closeall", &json!({})) {
                app.session.echo(e.to_string());
            }
            // What the last one said is not about this one.
            app.status = None;
            app.open_path(&path);
        }
        Err(e) => app.set_status(e),
    }
}

/// What belongs to another drawing or layout goes when that one is shown.
fn follow_drawing(app: &mut CadApp) {
    let shown = app.session.state().ok().map(|st| (st.uid, st.space.layout().unwrap_or_default().to_string()));
    if app.viewer.as_ref().is_some_and(|v| v.shown != shown) {
        app.session.cancel();
        if let Some(v) = &mut app.viewer {
            v.clear();
            v.fresh = shown.as_ref().is_some_and(|s| v.seen.insert(s.clone()));
            v.shown = shown;
        }
    }
}

/// A drawing or a layout just opened: a sheet is shown whole, and of the model as much as the view
/// it was saved with showed on a wide screen. (Not all of the model: one stray object far away
/// would leave nothing to be seen.)
fn first_view(app: &mut CadApp, area: Rect) {
    if !app.viewer.as_mut().is_some_and(|v| std::mem::take(&mut v.fresh)) {
        return;
    }
    let Ok(st) = app.session.state_mut() else { return };
    log::info!("opened {}", st.title);
    if st.space == cadcraft_doc::Space::Model {
        let v = st.view();
        let narrower = SAVED_ASPECT * f64::from(area.height() / area.width().max(1.0));
        st.set_view_quiet(cadcraft_engine::View { height: v.height * narrower.max(1.0), ..v });
    } else {
        fit(app);
    }
}

/// Android's Back: closes what is open, then the app.
fn back(app: &mut CadApp, ctx: &egui::Context) {
    if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack)) {
        return;
    }
    let Some(v) = &mut app.viewer else { return };
    if v.layers {
        v.layers = false;
    } else if v.first.is_some() || v.measured.is_some() || v.info.is_some() {
        v.clear();
        app.session.cancel();
    } else if v.tool == Tool::Measure {
        v.tool = Tool::Look;
    } else {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// Draw the viewer: the whole interface where [`CadApp::viewer`] is set.
pub(crate) fn draw(app: &mut CadApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    if ctx.current_pass_index() == 0 {
        open_arrived(app);
        back(app, &ctx);
    }
    follow_drawing(app);
    ui.spacing_mut().interact_size.y = TOUCH;
    let t = Tokens::get();
    let open = !app.session.docs.is_empty();
    if !open {
        app.canvas.drawings_closed();
    }
    bar(app, ui, open);
    let mut over = Vec::new();
    let shown = egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
        if !open {
            start_page(app, ui);
            return None;
        }
        let area = ui.available_rect_before_wrap();
        act(app, area);
        canvas::show(app, ui);
        first_view(app, area);
        marks(app, ui, area);
        Some(area)
    });
    if open {
        over.extend(card(app, &ctx));
        over.extend(layers(app, &ctx));
    }
    message(app, &ctx);
    if app.opening.show(&ctx).is_some() {
        app.cancel_opening();
    }
    if let Some(v) = &mut app.viewer {
        (v.area, v.over) = (shown.inner, over);
    }
}

fn button(ui: &mut egui::Ui, text: &str, on: bool) -> bool {
    ui.add(egui::Button::new(RichText::new(text).size(16.0)).selected(on).min_size(vec2(TOUCH, TOUCH - 8.0))).clicked()
}

/// The bar at the top: the file, what a finger does, the layers and the layout.
fn bar(app: &mut CadApp, ui: &mut egui::Ui, open: bool) {
    let t = Tokens::get();
    // Below the clock and the camera.
    let top = ui.ctx().input(|i| i.safe_area_insets().0.top);
    let margin = egui::Margin { left: 8, right: 8, top: (4.0 + top).round() as i8, bottom: 4 };
    egui::Panel::top("viewer_bar").frame(egui::Frame::NONE.fill(t.chrome).inner_margin(margin)).show(ui, |ui| {
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                if button(ui, crate::tl!("Open"), false) {
                    pick(app);
                }
                if !open {
                    return;
                }
                let (tool, layers) = app.viewer.as_ref().map_or((Tool::Look, false), |v| (v.tool, v.layers));
                if button(ui, crate::tl!("Measure"), tool == Tool::Measure) {
                    app.session.cancel();
                    if let Some(v) = &mut app.viewer {
                        v.clear();
                        v.tool = if tool == Tool::Measure { Tool::Look } else { Tool::Measure };
                    }
                }
                if button(ui, crate::tl!("Layers"), layers)
                    && let Some(v) = &mut app.viewer
                {
                    v.layers = !layers;
                }
                if button(ui, crate::tl!("Fit"), false) {
                    fit(app);
                }
                layouts(app, ui);
                let title = app.session.state().map(|st| st.title.clone()).unwrap_or_default();
                ui.label(RichText::new(title).color(t.text_dim));
            });
        });
    });
}

fn pick(app: &CadApp) {
    if let Some(pick) = app.viewer.as_ref().and_then(|v| v.pick.as_ref()) {
        pick();
    }
}

/// The model and the layouts.
fn layouts(app: &mut CadApp, ui: &mut egui::Ui) {
    let Ok(st) = app.session.state() else { return };
    let now = st.space.layout().unwrap_or("Model").to_string();
    let names: Vec<String> = std::iter::once("Model".to_string()).chain(st.doc.layouts.iter().map(|l| l.name.clone())).collect();
    let mut chosen = None;
    let list = egui::ComboBox::from_id_salt("viewer_layout").selected_text(RichText::new(&now).size(16.0)).height(360.0).show_ui(ui, |ui| {
        ui.spacing_mut().interact_size.y = TOUCH;
        for name in names {
            if ui.selectable_label(name == now, RichText::new(&name).size(16.0)).clicked() {
                chosen = Some(name);
            }
        }
    });
    list.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, crate::tl!("Layout")));
    if let Some(name) = chosen
        && let Err(e) = app.session.execute("layout.set", &json!({ "name": name }))
    {
        app.set_status(e.to_string());
    }
}

fn start_page(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.35).max(0.0));
        ui.label(RichText::new("CADCraft").size(28.0).color(t.canvas_ink));
        ui.add_space(16.0);
        if !app.opening.busy() && button(ui, crate::tl!("Open a DWG or DXF drawing"), false) {
            pick(app);
        }
    });
}

/// The points and the measured line on the drawing, and the magnifier while a finger is down.
fn marks(app: &mut CadApp, ui: &egui::Ui, area: Rect) {
    let Some(xf) = view_now(app, area) else { return };
    let Some(v) = &app.viewer else { return };
    let p = ui.painter_at(area);
    let accent = Tokens::get().accent;
    let line = Stroke::new(2.5, accent);
    if let Some(m) = &v.measured {
        let [a, b] = m.ends.map(|e| xf.to_screen(e.at));
        p.line_segment([a, b], line);
        for q in [a, b] {
            p.circle_filled(q, 4.0, accent);
        }
        label(&p, a.lerp(b, 0.5), &m.distance, accent);
    }
    let first = v.first;
    if let Some(e) = first {
        p.circle_filled(xf.to_screen(e.at), 4.0, accent);
    }
    let Some(finger) = v.aim() else { return };
    let hit = snap_at(app, &xf, finger);
    let at = hit.map_or_else(|| xf.to_world(finger), |h| h.point);
    let to = xf.to_screen(at);
    if let Some(e) = first {
        p.line_segment([xf.to_screen(e.at), to], line);
    }
    // Above the finger, or beside it where there is no room above.
    let mut c = finger - vec2(0.0, LENS_UP + 0.5 * LENS);
    if c.y - 0.5 * LENS < area.top() {
        let side = if finger.x < area.center().x { 1.0 } else { -1.0 };
        c = pos2(finger.x + side * (LENS_UP + 0.5 * LENS), area.top() + 0.5 * LENS);
    }
    let half = 0.5 * LENS;
    c.x = c.x.clamp(area.left() + half, (area.right() - half).max(area.left() + half));
    let rect = Rect::from_center_size(c, vec2(LENS, LENS));
    let mut around = app.viewer.as_mut().map(|v| std::mem::take(&mut v.around)).unwrap_or_default();
    let inside = ui.painter_at(rect.intersect(area));
    let big = lens::draw(app, &inside, &mut around, &xf, at, rect, LENS_ZOOM);
    if let Some(v) = &mut app.viewer {
        v.around = around;
    }
    if let Some(e) = first {
        inside.line_segment([big.to_screen(e.at), c], line);
    }
    let ink = Stroke::new(1.0, accent);
    inside.line_segment([pos2(rect.left(), c.y), pos2(rect.right(), c.y)], ink);
    inside.line_segment([pos2(c.x, rect.top()), pos2(c.x, rect.bottom())], ink);
    if let Some(h) = &hit {
        lens::snap_marker(&inside, c, h);
        lens::snap_marker(&p, to, h);
    }
    p.rect_stroke(rect, 4.0, Stroke::new(2.0, accent), egui::StrokeKind::Outside);
}

/// A length written on the drawing.
fn label(p: &egui::Painter, at: Pos2, text: &str, fill: Color32) {
    let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(18.0), Color32::WHITE);
    let r = Rect::from_center_size(at, galley.size() + vec2(12.0, 6.0));
    p.rect_filled(r, 4.0, fill);
    p.galley(r.min + vec2(6.0, 3.0), galley, Color32::WHITE);
}

fn frame() -> egui::Frame {
    let t = Tokens::get();
    egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border)).corner_radius(8.0).inner_margin(egui::Margin::same(12))
}

/// The card at the bottom: what to do next, the distance, or what was tapped.
fn card(app: &mut CadApp, ctx: &egui::Context) -> Option<Rect> {
    let t = Tokens::get();
    let v = app.viewer.as_ref()?;
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut note = None;
    let title = if let Some(m) = &v.measured {
        rows.push((crate::tl!("Along X").into(), m.dx.clone()));
        rows.push((crate::tl!("Along Y").into(), m.dy.clone()));
        note = Some(if m.on_paper() { crate::tl!("Measured on the paper, not in the building") } else { crate::tl!("In the drawing's units") });
        crate::tf!("Distance {distance}", distance = m.distance)
    } else if v.first.is_some() {
        crate::tl!("Touch the second point").to_string()
    } else if v.tool == Tool::Measure {
        crate::tl!("Touch the first point").to_string()
    } else {
        let (title, all) = v.info.as_ref()?;
        rows.clone_from(all);
        title.clone()
    };
    let bottom = ctx.input(|i| i.safe_area_insets().0.bottom);
    let r = egui::Area::new(egui::Id::unique("viewer_card")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -12.0 - bottom)).show(ctx, |ui| {
        frame().show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(title).size(20.0).strong().color(t.text)).extend());
            egui::Grid::new("viewer_rows").spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                for (k, value) in &rows {
                    ui.label(RichText::new(k).color(t.text_dim));
                    ui.label(RichText::new(value).size(16.0).color(t.text));
                    ui.end_row();
                }
            });
            if let Some(note) = note {
                ui.label(RichText::new(note).color(t.text_dim));
            }
        });
    });
    Some(r.response.rect)
}

/// The list of layers, each turned on and off by its row.
fn layers(app: &mut CadApp, ctx: &egui::Context) -> Option<Rect> {
    if !app.viewer.as_ref()?.layers {
        return None;
    }
    let t = Tokens::get();
    let area = app.viewer.as_ref()?.area?;
    let doc = app.session.doc().ok()?.clone();
    let mut names: Vec<(&str, bool)> = doc.layers.iter().map(|l| (l.name.as_str(), l.on && !l.frozen)).collect();
    names.sort_by_key(|(n, _)| n.to_lowercase());
    let width = 320.0_f32.min(0.8 * area.width());
    let mut change = None;
    let mut all = false;
    let r = egui::Area::new(egui::Id::unique("viewer_layers")).fixed_pos(pos2(area.right() - width, area.top())).show(ctx, |ui| {
        egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
            ui.set_width(width - 16.0);
            ui.spacing_mut().interact_size.y = TOUCH;
            all = button(ui, crate::tl!("Show all"), false);
            let list = egui::ScrollArea::vertical().auto_shrink([false, false]).max_height((area.height() - 2.0 * TOUCH).max(TOUCH));
            list.show_rows(ui, TOUCH, names.len(), |ui, range| {
                for (name, on) in names.get(range).unwrap_or_default() {
                    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TOUCH), egui::Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, *name));
                    let tick = Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), vec2(20.0, 20.0));
                    ui.painter().rect_stroke(tick, 3.0, Stroke::new(1.5, t.text_dim), egui::StrokeKind::Inside);
                    if *on {
                        ui.painter().rect_filled(tick.shrink(4.0), 2.0, t.accent);
                    }
                    let text = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
                    let ink = if *on { t.text } else { t.text_faint };
                    text.text(pos2(row.left() + 40.0, row.center().y), Align2::LEFT_CENTER, name, FontId::proportional(16.0), ink);
                    if resp.clicked() {
                        change = Some((name.to_string(), !*on));
                    }
                }
            });
        });
    });
    let show = |app: &mut CadApp, name: &str, on: bool| {
        let p = if on { json!({ "name": name, "on": true, "frozen": false }) } else { json!({ "name": name, "on": false }) };
        if let Err(e) = app.session.execute("layer.set", &p) {
            app.set_status(e.to_string());
        }
    };
    if all {
        for (name, _) in names.iter().filter(|(_, on)| !on) {
            show(app, name, true);
        }
    } else if let Some((name, on)) = change {
        show(app, &name, on);
    }
    Some(r.response.rect)
}

/// What went wrong, for a while.
fn message(app: &CadApp, ctx: &egui::Context) {
    let Some((text, at)) = &app.status else { return };
    let left = MESSAGE_MS - (crate::now_ms() - at);
    if left <= 0.0 {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(left as u64 + 1));
    let t = Tokens::get();
    let top = app.viewer.as_ref().and_then(|v| v.area).map_or(80.0, |a| a.top() + 12.0);
    egui::Area::new(egui::Id::unique("viewer_message"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, top))
        .interactable(false)
        .show(ctx, |ui| {
            frame().show(ui, |ui| {
                ui.set_max_width((ctx.content_rect().width() - 48.0).min(480.0));
                ui.label(RichText::new(text).size(16.0).color(t.text));
            });
        });
}
