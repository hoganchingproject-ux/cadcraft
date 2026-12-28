//! The boxes of what objects draw inside a block, for a build near a point
//! ([`crate::build_entities_near`]): those a [`Cull`] knows from the geometry, and of texts,
//! dimensions, leaders and nested references what they draw, measured by drawing it once.
//! Without a box each of them was drawn on every move of the cursor over the block they are in: a
//! floor plan overlaid as one block, with thousands of dimensions, took half a second a move.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, Insert};
use cadcraft_geom::Bounds2;

use crate::{Cull, Kind, Options, pipeline};

/// Copies of an array placed one by one to find its box; a larger one has none.
const MAX_COPIES: usize = 4096;

/// Objects measured at once, between two looks at whether to stop.
const PER_PART: usize = 1024;

/// Whether the box of `e` is measured by drawing it on its own. An annotative object is not: only at
/// the top level, where that would be, is it scaled.
fn drawn_alone(e: &Entity) -> bool {
    let kind =
        matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_) | EntityKind::Leader(_) | EntityKind::MLeader(_));
    kind && !cadcraft_doc::is_annotative(e)
}

/// The box of what `e` draws on its own, widened by a fiftieth of its size for the detail it is
/// drawn at. In a block it draws the same wherever the block is placed.
fn drawn(d: &Drawing, e: &Entity) -> Option<Bounds2> {
    let opts = Options { linetypes: false, ..Default::default() };
    let list = pipeline::build_entities_in_viewport(d, std::iter::once(e), &opts, &[]);
    // Lines without end have no box, and a point is drawn as large as the view asks.
    if list.truncated || list.prims.iter().any(|p| matches!(p.kind, Kind::Infinite { .. } | Kind::Point)) {
        return None;
    }
    // Every primitive's points: strokes (SHX letters, underlines) and fills (TrueType letters).
    let b = Bounds2::from_points(list.prims.iter().flat_map(|p| list.points(p).iter().copied()));
    // What draws nothing on its own may still draw in a reference.
    (!b.is_empty()).then(|| b.expand((b.max - b.min).len() / 50.0))
}

/// Measures what objects of block definitions draw.
pub(crate) struct DrawnBoxes<'a, 'd> {
    d: &'a Drawing,
    /// The drawing with every layer shown: an object on layer 0 is drawn on the layer of the
    /// reference it is in, whatever layer 0 is, and what a layer hides only makes a box smaller.
    shown: OnceCell<Drawing>,
    cull: &'a Cull<'d>,
    /// The boxes of what whole definitions draw, in their own coordinates, by address. A definition
    /// that holds itself meets `None` here while it is measured.
    blocks: RefCell<HashMap<usize, Option<Bounds2>>>,
}

impl<'a, 'd> DrawnBoxes<'a, 'd> {
    pub(crate) fn new(d: &'a Drawing, cull: &'a Cull<'d>) -> Self {
        DrawnBoxes { d, shown: OnceCell::new(), cull, blocks: RefCell::default() }
    }

    fn shown(&self) -> &Drawing {
        if self.d.layers.iter().all(|l| l.on && !l.frozen) {
            return self.d;
        }
        self.shown.get_or_init(|| {
            let mut d = self.d.clone();
            d.layers.iter_mut().for_each(|l| (l.on, l.frozen) = (true, false));
            d
        })
    }

    /// The boxes ([`DrawnBoxes::of`]) of the objects of `blk`, in their order; `None` when `cancelled`,
    /// asked before each. Texts and dimensions, which take the longest, are drawn on all cores.
    pub(crate) fn of_all(&self, blk: &Block, cancelled: impl Fn() -> bool) -> Option<Vec<Option<Bounds2>>> {
        let mut boxes = Vec::with_capacity(blk.entities.len());
        let all: Vec<&Entity> = blk.entities.iter().map(AsRef::as_ref).collect();
        for part in all.chunks(PER_PART) {
            if cancelled() {
                return None;
            }
            let shown = self.shown();
            let measure = |e: &&Entity| if drawn_alone(e) { drawn(shown, e) } else { None };
            #[cfg(not(target_arch = "wasm32"))]
            let drawn: Vec<Option<Bounds2>> = {
                use rayon::prelude::*;
                part.par_iter().map(measure).collect()
            };
            #[cfg(target_arch = "wasm32")]
            let drawn: Vec<Option<Bounds2>> = part.iter().map(measure).collect();
            for (e, drawn) in part.iter().zip(drawn) {
                if cancelled() {
                    return None;
                }
                boxes.push(if drawn_alone(e) { drawn } else { self.of(e) });
            }
        }
        Some(boxes)
    }

    /// The box of what `e`, an object of a block, draws there, in the block's coordinates (empty: it
    /// draws nothing), or `None` when it may draw past any box known of it.
    pub(crate) fn of(&self, e: &Entity) -> Option<Bounds2> {
        if let Some(b) = self.cull.cull_box(e, 1) {
            return Some(b);
        }
        match &e.kind {
            _ if drawn_alone(e) => drawn(self.shown(), e),
            // Only at the top level is an annotative reference scaled.
            EntityKind::Insert(ins) if !cadcraft_doc::is_annotative(e) => self.reference(e, ins),
            // A definition is not drawn, except a constant one: by the reference, with its value.
            EntityKind::AttDef(a) if !a.constant => Some(Bounds2::EMPTY),
            _ => None,
        }
    }

    /// The box of a reference: its block's, at each copy, and its attributes'.
    fn reference(&self, e: &Entity, ins: &Insert) -> Option<Bounds2> {
        // The frame of a clip can reach past the contents.
        if ins.clip.is_some() {
            return None;
        }
        let mut all = Bounds2::EMPTY;
        if let Some(blk) = self.d.block(&ins.block) {
            let contents = self.contents(blk)?;
            if !contents.is_empty() {
                let (rows, cols) = ins.array_size();
                if u64::from(rows) * u64::from(cols) > MAX_COPIES as u64 {
                    return None;
                }
                for m in ins.copy_transforms(blk.base.xy()) {
                    all = all.union(&Bounds2::from_points(contents.corners().map(|c| m.apply(c))));
                }
            }
        }
        if !ins.attribs.is_empty() {
            // Alone, without the block: attributes are drawn where they are, not through it.
            let mut own = e.clone();
            own.kind = EntityKind::Insert(Insert { block: String::new(), ..ins.clone() });
            all = all.union(&drawn(self.shown(), &own)?);
        }
        (all.is_empty() || (all.min.is_finite() && all.max.is_finite())).then_some(all)
    }

    fn contents(&self, blk: &Arc<Block>) -> Option<Bounds2> {
        let key = Arc::as_ptr(blk) as usize;
        if let Some(known) = self.blocks.borrow().get(&key) {
            return *known;
        }
        self.blocks.borrow_mut().insert(key, None);
        // An external reference that was not found draws its path.
        let measured = if blk.xref_path.is_some() && blk.entities.is_empty() {
            None
        } else {
            blk.entities.iter().try_fold(Bounds2::EMPTY, |all, be| Some(all.union(&self.of(be)?)))
        };
        self.blocks.borrow_mut().insert(key, measured);
        measured
    }
}
