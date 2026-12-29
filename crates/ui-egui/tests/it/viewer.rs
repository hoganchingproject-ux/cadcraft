//! The touch viewer (the Android app's interface): what fingers do on the drawing.

use std::sync::mpsc::{Sender, channel};
use std::{cell::Cell, path::PathBuf, rc::Rc};

use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::viewer::{self, Tool, Viewer};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Pos2, TouchPhase, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable as _};
use serde_json::json;

type Files = Sender<Result<PathBuf, String>>;

/// The viewer over a 5400 × 3000 rectangle, with how often the file picker was asked for.
fn viewer() -> (Harness<'static, CadApp>, Files, Rc<Cell<u32>>) {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [5400, 3000] })).unwrap();
    with(s)
}

fn with(s: Session) -> (Harness<'static, CadApp>, Files, Rc<Cell<u32>>) {
    let (tx, rx) = channel();
    let asked = Rc::new(Cell::new(0));
    let picks = asked.clone();
    let mut app = CadApp::new(s, Services::default());
    app.viewer = Some(Viewer::new(move || picks.set(picks.get() + 1), rx));
    viewer::prepare(&mut app);
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(900.0, 500.0))
        .with_pixels_per_point(1.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    if !h.state().session.docs.is_empty() {
        h.get_by_label("Fit").click();
        h.run_steps(3);
    }
    (h, tx, asked)
}

/// One frame with what the system reports of fingers: egui's backend also makes a pointer of the
/// first one, as here.
fn fingers(h: &mut Harness<'static, CadApp>, events: &[(u64, TouchPhase, Pos2)]) {
    let mut raw = egui::RawInput { time: Some(h.ctx.input(|i| i.time)), ..Default::default() };
    for &(id, phase, pos) in events {
        raw.events.push(Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos, force: None });
        if id != 0 {
            continue;
        }
        let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        match phase {
            TouchPhase::Start => raw.events.extend([Event::PointerMoved(pos), button(true)]),
            TouchPhase::Move => raw.events.push(Event::PointerMoved(pos)),
            TouchPhase::End => raw.events.extend([button(false), Event::PointerGone]),
            TouchPhase::Cancel => raw.events.push(Event::PointerGone),
        }
    }
    let ctx = h.ctx.clone();
    h.state_mut().raw_input_hook(&ctx, &mut raw);
    for e in raw.events {
        h.event(e);
    }
    h.run_steps(1);
}

fn tap(h: &mut Harness<'static, CadApp>, at: Pos2) {
    fingers(h, &[(0, TouchPhase::Start, at)]);
    fingers(h, &[(0, TouchPhase::End, at)]);
}

fn screen(h: &Harness<'static, CadApp>, x: f64, y: f64) -> Pos2 {
    h.state().canvas.xf.unwrap().to_screen(Vec2::new(x, y))
}

fn world(h: &Harness<'static, CadApp>, at: Pos2) -> Vec2 {
    h.state().canvas.xf.unwrap().to_world(at)
}

fn height(h: &Harness<'static, CadApp>) -> f64 {
    h.state().session.state().unwrap().view().height
}

#[test]
fn one_finger_moves_the_drawing_with_it() {
    let (mut h, _files, _) = viewer();
    let (from, to) = (pos2(300.0, 250.0), pos2(420.0, 310.0));
    let (held, tall) = (world(&h, from), height(&h));
    fingers(&mut h, &[(0, TouchPhase::Start, from)]);
    fingers(&mut h, &[(0, TouchPhase::Move, pos2(330.0, 260.0))]);
    fingers(&mut h, &[(0, TouchPhase::Move, to)]);
    fingers(&mut h, &[(0, TouchPhase::End, to)]);
    h.run_steps(1);
    assert!(world(&h, to).dist(held) < 1e-6 * tall, "the point under the finger stays under it");
    assert_eq!(height(&h), tall);
    let app = h.state();
    assert!(app.session.selection().is_empty() && app.session.pending_window.is_none(), "no selection window");
    assert!(app.viewer.as_ref().unwrap().info.is_none(), "a drag is no tap");
}

#[test]
fn a_drag_told_only_by_its_ends_still_moves_the_drawing() {
    let (mut h, _files, _) = viewer();
    let (from, to) = (pos2(300.0, 250.0), pos2(420.0, 310.0));
    let (held, tall) = (world(&h, from), height(&h));
    fingers(&mut h, &[(0, TouchPhase::Start, from), (0, TouchPhase::End, to)]);
    h.run_steps(1);
    assert!(world(&h, to).dist(held) < 1e-6 * tall, "the point under the finger stays under it");
    assert!(h.state().viewer.as_ref().unwrap().info.is_none(), "a drag is no tap");
}

#[test]
fn two_fingers_zoom_about_the_point_between_them_and_move_it() {
    let (mut h, _files, _) = viewer();
    let (a, b) = (pos2(400.0, 250.0), pos2(500.0, 250.0));
    let (middle, tall) = (world(&h, pos2(450.0, 250.0)), height(&h));
    fingers(&mut h, &[(0, TouchPhase::Start, a)]);
    fingers(&mut h, &[(1, TouchPhase::Start, b)]);
    fingers(&mut h, &[(0, TouchPhase::Move, pos2(350.0, 300.0)), (1, TouchPhase::Move, pos2(550.0, 300.0))]);
    fingers(&mut h, &[(0, TouchPhase::End, pos2(350.0, 300.0))]);
    // The finger that is left does not drag the drawing.
    fingers(&mut h, &[(1, TouchPhase::Move, pos2(700.0, 400.0))]);
    fingers(&mut h, &[(1, TouchPhase::End, pos2(700.0, 400.0))]);
    h.run_steps(1);
    assert!((height(&h) - tall / 2.0).abs() < 1e-3 * tall, "twice as far apart is twice as large: {} of {tall}", height(&h));
    assert!(world(&h, pos2(450.0, 300.0)).dist(middle) < 2e-3 * tall, "the point between the fingers stays between them");
}

#[test]
fn two_taps_measure_a_distance_between_the_corners_nearby() {
    let (mut h, _files, _) = viewer();
    h.get_by_label("Measure").click();
    h.run_steps(2);
    let (a, b) = (screen(&h, 0.0, 0.0), screen(&h, 5400.0, 3000.0));
    tap(&mut h, a + vec2(7.0, 5.0));
    h.run_steps(1);
    h.get_by_label("Touch the second point");
    tap(&mut h, b + vec2(-6.0, 4.0));
    h.run_steps(1);
    let m = h.state().viewer.as_ref().unwrap().measured.clone().unwrap();
    assert_eq!((m.dx.as_str(), m.dy.as_str()), ("5400", "3000"));
    assert!((m.distance.parse::<f64>().unwrap() - 5400f64.hypot(3000.0)).abs() < 1e-3, "{}", m.distance);
    assert!(!m.on_paper());
    h.get_by_label_contains("In the drawing's units");
    // The next tap starts another one.
    tap(&mut h, a);
    h.run_steps(1);
    assert!(h.state().viewer.as_ref().unwrap().measured.is_none());
}

#[test]
fn a_point_is_placed_where_the_finger_is_lifted_and_two_fingers_place_none() {
    let (mut h, _files, _) = viewer();
    h.get_by_label("Measure").click();
    h.run_steps(2);
    let (a, b, tall) = (screen(&h, 0.0, 0.0), screen(&h, 5400.0, 0.0), height(&h));
    // Zooming while measuring places nothing.
    fingers(&mut h, &[(0, TouchPhase::Start, a)]);
    fingers(&mut h, &[(1, TouchPhase::Start, a + vec2(100.0, 0.0))]);
    fingers(&mut h, &[(1, TouchPhase::End, a + vec2(100.0, 0.0))]);
    fingers(&mut h, &[(0, TouchPhase::End, a)]);
    h.run_steps(1);
    h.get_by_label("Touch the first point");
    // Down in the middle, dragged to the corner, lifted there.
    for corner in [a, b] {
        fingers(&mut h, &[(0, TouchPhase::Start, pos2(450.0, 250.0))]);
        fingers(&mut h, &[(0, TouchPhase::Move, corner)]);
        fingers(&mut h, &[(0, TouchPhase::End, corner)]);
    }
    h.run_steps(1);
    assert_eq!(height(&h), tall, "the drawing did not move");
    let m = h.state().viewer.as_ref().unwrap().measured.clone().unwrap();
    assert_eq!((m.distance.as_str(), m.dy.as_str()), ("5400", "0"));
}

#[test]
fn a_tap_on_a_dimension_reads_its_value() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [5400, 0], "at": [2700, 400] })).unwrap();
    let (mut h, _files, _) = with(s);
    let at = screen(&h, 1200.0, 400.0);
    tap(&mut h, at);
    h.run_steps(1);
    let (title, rows) = h.state().viewer.as_ref().unwrap().info.clone().unwrap();
    assert!(title.contains("Dimension"), "{title}");
    assert!(rows.iter().any(|(_, v)| v.contains("5400")), "{rows:?}");
    // Nothing there: the card goes.
    h.step();
    let empty = pos2(at.x, 480.0);
    h.state_mut().viewer.as_mut().unwrap().tool = Tool::Look;
    for _ in 0..40 {
        h.step();
    }
    tap(&mut h, empty);
    h.run_steps(1);
    assert!(h.state().viewer.as_ref().unwrap().info.is_none());
}

#[test]
fn layers_are_turned_off_and_on() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "BEAMS" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [100, 50]] })).unwrap();
    let (mut h, _files, _) = with(s);
    let on = |h: &Harness<'static, CadApp>| h.state().session.doc().unwrap().layers.iter().find(|l| l.name == "BEAMS").unwrap().on;
    h.get_by_label("Layers").click();
    h.run_steps(3);
    h.get_by_label("BEAMS").click();
    h.run_steps(2);
    assert!(!on(&h));
    // A touch on the list is the list's: it does not move the drawing.
    let (row, view) = (h.get_by_label("BEAMS").rect().center(), h.state().session.state().unwrap().view());
    fingers(&mut h, &[(0, TouchPhase::Start, row)]);
    fingers(&mut h, &[(0, TouchPhase::Move, row + vec2(0.0, 90.0))]);
    fingers(&mut h, &[(0, TouchPhase::End, row + vec2(0.0, 90.0))]);
    assert_eq!(h.state().session.state().unwrap().view(), view);
    h.get_by_label("Show all").click();
    h.run_steps(2);
    assert!(on(&h));
}

#[test]
fn a_chosen_file_replaces_the_open_drawing_and_one_that_failed_says_why() {
    let (mut h, files, asked) = viewer();
    h.get_by_label("Open").click();
    h.run_steps(2);
    assert_eq!(asked.get(), 1);
    files.send(Err("the file could not be read".into())).unwrap();
    h.run_steps(2);
    h.get_by_label("the file could not be read");
    assert_eq!(h.state().session.docs.len(), 1, "the drawing stays");
    let missing = std::env::temp_dir().join("cadcraft-viewer-no-such.dxf");
    files.send(Ok(missing)).unwrap();
    h.run_steps(2);
    assert!(h.state().session.docs.is_empty(), "one drawing at a time");
}

#[test]
fn on_a_layout_a_point_of_the_empty_sheet_is_refused() {
    let (mut h, _files, _) = viewer();
    h.state_mut().session.execute("layout.new", &json!({ "name": "Sheet" })).unwrap();
    h.state_mut().session.execute("layout.set", &json!({ "name": "Sheet" })).unwrap();
    h.run_steps(3);
    h.get_by_label("Measure").click();
    h.run_steps(2);
    let area = h.state().canvas.rect.unwrap();
    tap(&mut h, area.left_bottom() + vec2(12.0, -12.0));
    h.run_steps(2);
    h.get_by_label("Touch closer to a line or a corner");
    assert!(h.state().session.running.is_none());
}

#[test]
fn on_a_layout_the_building_seen_through_a_viewport_is_measured_not_the_paper() {
    let (mut h, _files, _) = viewer();
    h.state_mut().session.execute("layout.new", &json!({ "name": "Sheet" })).unwrap();
    h.state_mut().session.execute("layout.set", &json!({ "name": "Sheet" })).unwrap();
    h.run_steps(3);
    let vp = {
        let doc = h.state().session.doc().unwrap();
        let sheet = doc.layouts.iter().find(|l| l.name == "Sheet").unwrap();
        sheet.entities.iter().find_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Viewport(v) => Some(v.clone()),
            _ => None,
        })
    }
    .unwrap();
    // Where the viewport puts the point of the model on the sheet.
    let scale = vp.height / vp.view_height;
    assert!(scale < 0.5, "the sheet shows it smaller: {scale}");
    let paper = |x: f64, y: f64| vp.center.xy() + (Vec2::new(x, y) - vp.view_center) * scale;
    h.get_by_label("Measure").click();
    h.run_steps(2);
    for p in [paper(0.0, 0.0), paper(5400.0, 0.0)] {
        let at = screen(&h, p.x, p.y);
        tap(&mut h, at + vec2(3.0, -2.0));
    }
    h.run_steps(1);
    let m = h.state().viewer.as_ref().unwrap().measured.clone().unwrap();
    assert_eq!(m.distance, "5400");
    assert!(!m.on_paper());
}

#[test]
fn a_drawing_is_first_shown_as_wide_as_it_was_saved_also_on_a_narrow_screen() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [1600, 1000] })).unwrap();
    s.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { center: Vec2::new(800.0, 500.0), height: 1000.0, ..Default::default() });
    let mut app = CadApp::new(s, Services::default());
    app.viewer = Some(Viewer::new(|| {}, channel().1));
    viewer::prepare(&mut app);
    let mut h = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(400.0, 860.0))
        .with_pixels_per_point(1.0)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    let area = h.state().canvas.rect.unwrap();
    let (a, b) = (screen(&h, 0.0, 0.0), screen(&h, 1600.0, 1000.0));
    assert!(area.expand(1.0).contains(a) && area.expand(1.0).contains(b), "{a:?} {b:?} in {area:?}");
    assert!(b.x - a.x > 0.9 * area.width(), "and no smaller than that: {a:?} {b:?} in {area:?}");
    // Only at first: coming back from a layout leaves the view as it was.
    let tall = height(&h);
    h.state_mut().session.execute("layout.new", &json!({ "name": "Sheet" })).unwrap();
    for name in ["Sheet", "Model"] {
        h.state_mut().session.execute("layout.set", &json!({ "name": name })).unwrap();
        h.run_steps(3);
    }
    assert_eq!(height(&h), tall);
}

/// The list of layouts opens over the drawing, where a finger otherwise moves that.
#[test]
fn the_model_is_chosen_from_the_list_with_a_finger() {
    let (mut h, _files, _) = viewer();
    h.state_mut().session.execute("layout.new", &json!({ "name": "Sheet" })).unwrap();
    h.state_mut().session.execute("layout.set", &json!({ "name": "Sheet" })).unwrap();
    h.run_steps(3);
    let on = |h: &Harness<'static, CadApp>| h.state().session.state().unwrap().space.layout().map(str::to_string);
    let list = h.get_by_label("Layout").rect().center();
    for (name, shown) in [("Model", None), ("Sheet", Some("Sheet"))] {
        tap(&mut h, list);
        h.run_steps(3);
        let row = h.get_all_by_label(name).map(|n| n.rect()).find(|r| r.top() > list.y + 20.0).unwrap().center();
        assert!(h.state().canvas.rect.unwrap().contains(row), "it lies over the drawing");
        tap(&mut h, row);
        h.run_steps(3);
        assert_eq!(on(&h).as_deref(), shown);
    }
    // Beside the open list a tap only closes it.
    tap(&mut h, list);
    h.run_steps(3);
    assert!(egui::Popup::is_any_open(&h.ctx));
    let view = h.state().session.state().unwrap().view();
    let beside = h.state().canvas.rect.unwrap().left_bottom() + vec2(20.0, -20.0);
    tap(&mut h, beside);
    h.run_steps(3);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    let app = h.state();
    assert_eq!((on(&h).as_deref(), app.session.state().unwrap().view()), (Some("Sheet"), view));
    assert!(app.session.selection().is_empty() && app.session.pending_window.is_none() && app.viewer.as_ref().unwrap().info.is_none());
    // Nor does it place a point while measuring.
    h.get_by_label("Measure").click();
    h.run_steps(2);
    tap(&mut h, list);
    h.run_steps(3);
    tap(&mut h, beside);
    h.run_steps(3);
    h.get_by_label("Touch the first point");
    assert!(h.state().status.is_none(), "{:?}", h.state().status);
    h.get_by_label("Measure").click();
    h.run_steps(2);
    // And then the drawing is the finger's again.
    let from = pos2(300.0, 250.0);
    fingers(&mut h, &[(0, TouchPhase::Start, from)]);
    fingers(&mut h, &[(0, TouchPhase::Move, from + vec2(80.0, 0.0))]);
    fingers(&mut h, &[(0, TouchPhase::End, from + vec2(80.0, 0.0))]);
    h.run_steps(1);
    assert_ne!(h.state().session.state().unwrap().view(), view);
}
