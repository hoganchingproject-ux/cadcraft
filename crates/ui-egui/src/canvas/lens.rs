//! The touch viewer's window into the drawing: a magnified piece of what is shown, drawn beside
//! the finger that hides it, and the pieces of the canvas [`crate::viewer`] needs.

use cadcraft_geom::{Bounds2, Vec2};

use super::{CadApp, Handle, Kind, Pos2, Rect, Rgb, SnapHit, Tokens, Xf};
use crate::gpu::Weights;

/// How much wider than the lens the area is whose objects are looked up once: moving the finger
/// within it looks through those only, not through the whole drawing.
const AROUND: f64 = 4.0;

/// The primitives around the lens, kept while it stays among them.
#[derive(Default)]
pub(crate) struct Around {
    /// The display list they index, and the area they are of.
    of: Option<(u64, Bounds2)>,
    prims: Vec<usize>,
}

impl Around {
    fn update(&mut self, app: &CadApp, vis: &Bounds2) {
        let Some(list) = &app.canvas.list else { return };
        let list_gen = app.canvas.list_gen;
        if self.of.as_ref().is_some_and(|(g, b)| *g == list_gen && b.contains_box(vis)) {
            return;
        }
        let area = vis.expand(0.5 * (AROUND - 1.0) * vis.width().max(vis.height()));
        self.prims = (0..list.prims.len())
            .filter(|&i| {
                let Some(p) = list.prims.get(i) else { return false };
                // Rays and construction lines run past their points.
                matches!(p.kind, Kind::Infinite { .. }) || Bounds2::from_points(list.points(p).iter().copied()).intersects(&area)
            })
            .collect();
        self.of = Some((list_gen, area));
    }
}

/// Draw the drawing around `at` (world) in `rect`, `zoom` times as large as `on` shows it.
/// Returns the transform it is drawn with.
pub(crate) fn draw(app: &CadApp, p: &egui::Painter, around: &mut Around, on: &Xf, at: Vec2, rect: Rect, zoom: f64) -> Xf {
    let t = Tokens::get();
    let xf = Xf { rect, center: at, scale: on.scale * zoom, twist: on.twist };
    let paper = app.canvas.list.as_ref().is_some_and(|l| l.sheet.is_some());
    let fill = if paper { t.paper } else { t.canvas };
    p.rect_filled(rect, 0.0, fill);
    around.update(app, &xf.world_bounds());
    if let Some(list) = &app.canvas.list {
        let prims = around.prims.iter().filter_map(|&i| list.prims.get(i));
        super::draw::draw_prims(p, &xf, list, prims, Rgb(fill.r(), fill.g(), fill.b()), Weights::Off);
    }
    xf
}

/// The object snap marker at `at` (screen).
pub(crate) fn snap_marker(p: &egui::Painter, at: Pos2, hit: &SnapHit) {
    super::draw_snap_marker(p, at, hit);
}

/// What the details card says about an object: its kind and rows of label and value.
pub(crate) fn describe(app: &CadApp, h: Handle, at: Vec2) -> Option<(String, Vec<(String, String)>)> {
    super::hover_details::describe(app, h, Some(at)).map(|(title, rows, _)| (title, rows))
}
