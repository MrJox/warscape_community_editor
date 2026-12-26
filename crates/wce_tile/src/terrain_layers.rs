//! Terrain layers (docs/plans/procedural_roads.md), as the newer Terry's: height, blend and ground type maps made by composition. Each type
//! has a base and an ordered list of layers, applied in order over it.
//!
//! The tile's `HeightField`, `BlendField` and `GroundTypeField` keep holding the terrain as it shows, the composite, so that nothing reading
//! them has to know about layers: not the renderer, nor a kit save, which is how TEd gets the terrain the layers make. A [`Stack`] sits beside
//! each field. Nothing edits a layer directly either: every brush goes on editing the field, and [`Stack::absorb`] then finds where the field
//! differs from what the stack composes and takes the difference into the working layer, or the base without one.
//!
//! Undo goes by the stack's state, not the field's records: a stroke into a hidden layer leaves the field as it was, so they could not say
//! what it did. Each edit's record has a serial (`top_id`); [`Stack::sync`] keeps the state after it under that serial, and when the field
//! comes back to a serial it knows (an undo, a redo) it puts that state back. Samples are in blocks shared between states, so a state costs
//! what the edit touched. A change of the stack itself is its own undo entry ([`AnyState`]).
//!
//! The rules are read from Warhammer III's kit (`nuln_map_reduced_wh1`). ASSUMPTION: they are inferred from the layers' data; nothing compared
//! them with what Terry builds. A height layer adds (0 is nothing there), a blend layer goes over what is below by its weights (all 0 is
//! nothing), and a ground type layer replaces (Terry's 16 is nothing there, an alpha of 0 here: the field keeps colours, not numbers).
//!
//! A layer can depend on a scene layer (`depends`, the scene layer's `wce_layer_id`): an export leaves it out unless that layer is exported
//! (`TileProject::export_maps`). The editor shows it whatever.
//!
//! A layer can belong to some of a combined project's variations (`variations`, empty: all; docs/plans/tile_variations.md). The stack
//! shows the variation being viewed: a layer of other variations counts as hidden there ([`Stack::set_view_hidden`]), for showing and for
//! painting alike. [`Stack::combine`] makes one stack of the variations' stacks.
//!
//! A stack lives in `terrain_layers.wcl` beside the tile: TEd never sees it, and a tile without layers has no such file.

use std::collections::HashMap;
use std::sync::Arc;

use wce_formats::png_file::{deflate_bytes, inflate_bytes};

use crate::blend_field::BlendField;
use crate::ground_type_field::GroundTypeField;
use crate::height_field::HeightField;

/// The file of a tile's layers.
pub const FILE: &str = "terrain_layers.wcl";

const MAGIC: &[u8; 4] = b"WCTL";
const VERSION: u32 = 4;

/// Pixels a side of a block of samples.
const BLOCK: u32 = 64;

/// The states a stack keeps, past which the oldest go (their edits then undo only as far as the field's records say).
const STATES: usize = 512;

/// The owners whose layers go **under** the user's, right over the base, instead of over them: what the user paints goes over what they
/// make (the texture rules, docs/plans/auto_detail.md; the landforms: the tile generator's and the height patches', so that the roads and
/// rivers are laid over them too, docs/plans/tile_generator.md). An owner is one of them when it starts with one of these.
pub const UNDER_OWNERS: &[&str] = &[crate::texture_rules::OWNER, crate::tile_gen::OWNER, crate::height_patch::OWNER];

/// The owners of layers a tool no longer in the editor made (the erosion, shelved 2026-11-21): dropped when a tile is opened, as nothing
/// makes them again or takes them away.
const RETIRED_OWNERS: &[&str] = &["erosion#"];

/// Where a layer goes in its stack by its owner: 0 under the user's layers ([`UNDER_OWNERS`]), 1 the user's (no owner), 2 the procedural
/// features' on top (roads, walls, prefabs).
#[must_use]
pub fn order_of(owner: &str) -> u8 {
    if owner.is_empty() {
        1
    } else if UNDER_OWNERS.iter().any(|o| owner.starts_with(o)) {
        0
    } else {
        2
    }
}

/// What a layer of a type does to a pixel, and how a pixel of a field is read and written.
pub trait Kind {
    type Sample: Copy + Default + PartialEq;

    /// Samples a pixel, in a layer and in the base.
    const CHANNELS: usize;
    type Field;

    fn read(field: &Self::Field, x: u32, y: u32, out: &mut [Self::Sample]);

    /// Writes the composite: not an edit, and no one is told of it as one.
    fn write(field: &mut Self::Field, x: u32, y: u32, pixel: &[Self::Sample]);
    fn size(field: &Self::Field) -> (u32, u32);

    /// The rectangle edited since the last call.
    fn take_edited(field: &mut Self::Field) -> Option<(u32, u32, u32, u32)>;

    /// The serial of the last edit undo would take back, 0 with none.
    fn top_id(field: &Self::Field) -> u64;

    /// Applies a layer's pixel over `out`.
    fn over(out: &mut [Self::Sample], layer: &[Self::Sample], opacity: f32);

    /// Sets a layer's pixel so that it turns `below` into `new`. `shown` is what the stack composed before the edit.
    fn absorb(layer: &mut [Self::Sample], below: &[Self::Sample], shown: &[Self::Sample], new: &[Self::Sample], opacity: f32);

    /// Adds an edit to a pixel that is not what shows (a hidden layer, or one with layers over it): what the edit did to what is shown, on top of what
    /// the pixel holds. Taken from `new` itself, the pixel would keep what those layers over it put there, and a road's texture stayed after the road.
    fn onto(layer: &mut [Self::Sample], shown: &[Self::Sample], new: &[Self::Sample], opacity: f32);

    /// Changes a pixel of the base after an edit with no working layer.
    fn rebase(base: &mut [Self::Sample], shown: &[Self::Sample], new: &[Self::Sample]);

    /// Whether two pixels are the same, within what the field's own rounding leaves.
    fn same(a: &[Self::Sample], b: &[Self::Sample]) -> bool;
    fn put(out: &mut Vec<u8>, s: Self::Sample);
    fn get(bytes: &[u8]) -> Self::Sample;
    const BYTES: usize;
}

pub struct Height;

impl Kind for Height {
    type Sample = f32;
    type Field = HeightField;
    const CHANNELS: usize = 1;
    const BYTES: usize = 4;

    fn read(field: &HeightField, x: u32, y: u32, out: &mut [f32]) {
        out[0] = field.metres(x, y) as f32;
    }

    fn write(field: &mut HeightField, x: u32, y: u32, pixel: &[f32]) {
        field.compose_metres(x, y, f64::from(pixel[0]));
    }

    fn size(field: &HeightField) -> (u32, u32) {
        (field.width(), field.height())
    }

    fn take_edited(field: &mut HeightField) -> Option<(u32, u32, u32, u32)> {
        field.take_edited()
    }

    fn top_id(field: &HeightField) -> u64 {
        field.top_id()
    }

    fn over(out: &mut [f32], layer: &[f32], opacity: f32) {
        out[0] += layer[0] * opacity;
    }

    fn absorb(layer: &mut [f32], _: &[f32], shown: &[f32], new: &[f32], opacity: f32) {
        layer[0] += (new[0] - shown[0]) / opacity.max(0.01);
    }

    fn onto(layer: &mut [f32], shown: &[f32], new: &[f32], opacity: f32) {
        layer[0] += (new[0] - shown[0]) / opacity.max(0.01);
    }

    fn rebase(base: &mut [f32], shown: &[f32], new: &[f32]) {
        base[0] += new[0] - shown[0];
    }

    fn same(a: &[f32], b: &[f32]) -> bool {
        (a[0] - b[0]).abs() < 0.001
    }

    fn put(out: &mut Vec<u8>, s: f32) {
        out.extend(s.to_le_bytes());
    }

    fn get(bytes: &[u8]) -> f32 {
        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

pub struct Blend;

impl Kind for Blend {
    type Sample = u16;
    type Field = BlendField;
    const CHANNELS: usize = 16;
    const BYTES: usize = 2;

    fn read(field: &BlendField, x: u32, y: u32, out: &mut [u16]) {
        out.copy_from_slice(field.pixel(x, y));
    }

    fn write(field: &mut BlendField, x: u32, y: u32, pixel: &[u16]) {
        field.compose_pixel(x, y, pixel);
    }

    fn size(field: &BlendField) -> (u32, u32) {
        (field.width(), field.height())
    }

    fn take_edited(field: &mut BlendField) -> Option<(u32, u32, u32, u32)> {
        field.take_edited()
    }

    fn top_id(field: &BlendField) -> u64 {
        field.top_id()
    }

    fn over(out: &mut [u16], layer: &[u16], opacity: f32) {
        let cover = (layer.iter().map(|&v| f32::from(v)).sum::<f32>() / 65535.0).min(1.0) * opacity;
        if cover <= 0.0 {
            return;
        }

        let mut sum = 0u32;
        let (mut top, mut most) = (0, 0);
        for (k, (o, &l)) in out.iter_mut().zip(layer).enumerate() {
            *o = (f32::from(*o) * (1.0 - cover) + f32::from(l) * opacity).round().min(65535.0) as u16;
            sum += u32::from(*o);
            if *o >= most {
                (top, most) = (k, *o);
            }
        }

        // A pixel sums to 65535 (`blend_field`): what the rounding left goes on its strongest channel.
        out[top] = (i64::from(most) + 65535 - i64::from(sum)).clamp(0, 65535) as u16;
    }

    fn absorb(layer: &mut [u16], below: &[u16], _: &[u16], new: &[u16], opacity: f32) {
        // The least cover that gives `new`: what a channel lost can only come from covering it.
        let mut cover = 0.0f32;
        for (&b, &n) in below.iter().zip(new) {
            if b > n {
                cover = cover.max(f32::from(b - n) / f32::from(b));
            }
        }

        for ((l, &b), &n) in layer.iter_mut().zip(below).zip(new) {
            let v = (f32::from(n) - f32::from(b) * (1.0 - cover)) / opacity.max(0.01);
            *l = v.round().clamp(0.0, 65535.0) as u16;
        }
    }

    fn onto(layer: &mut [u16], shown: &[u16], new: &[u16], opacity: f32) {
        let mut edit = [0u16; 16];
        Self::absorb(&mut edit, shown, shown, new, opacity);
        let cover = (edit.iter().map(|&v| f32::from(v)).sum::<f32>() / 65535.0).min(1.0);
        let full = layer.iter().map(|&v| u32::from(v)).sum::<u32>() > 65000;
        for (l, &e) in layer.iter_mut().zip(&edit) {
            *l = (f32::from(*l) * (1.0 - cover) + f32::from(e)).round().min(65535.0) as u16;
        }

        // A whole pixel (the base's) stays one: what the rounding left goes on its strongest channel.
        if full {
            let sum = layer.iter().map(|&v| i64::from(v)).sum::<i64>();
            if let Some(top) = layer.iter_mut().max() {
                *top = (i64::from(*top) + 65535 - sum).clamp(0, 65535) as u16;
            }
        }
    }

    fn rebase(base: &mut [u16], _: &[u16], new: &[u16]) {
        base.copy_from_slice(new);
    }

    fn same(a: &[u16], b: &[u16]) -> bool {
        a.iter().zip(b).all(|(&x, &y)| x.abs_diff(y) <= 2)
    }

    fn put(out: &mut Vec<u8>, s: u16) {
        out.extend(s.to_le_bytes());
    }

    fn get(bytes: &[u8]) -> u16 {
        u16::from_le_bytes([bytes[0], bytes[1]])
    }
}

pub struct Ground;

impl Kind for Ground {
    type Sample = u8;
    type Field = GroundTypeField;
    const CHANNELS: usize = 4;
    const BYTES: usize = 1;

    fn read(field: &GroundTypeField, x: u32, y: u32, out: &mut [u8]) {
        let [r, g, b] = field.rgb(x, y);
        out.copy_from_slice(&[r, g, b, 255]);
    }

    fn write(field: &mut GroundTypeField, x: u32, y: u32, pixel: &[u8]) {
        field.compose_rgb(x, y, [pixel[0], pixel[1], pixel[2]]);
    }

    fn size(field: &GroundTypeField) -> (u32, u32) {
        (field.width(), field.height())
    }

    fn take_edited(field: &mut GroundTypeField) -> Option<(u32, u32, u32, u32)> {
        field.take_edited()
    }

    fn top_id(field: &GroundTypeField) -> u64 {
        field.top_id()
    }

    fn over(out: &mut [u8], layer: &[u8], opacity: f32) {
        if layer[3] > 0 && opacity >= 0.5 {
            out[..3].copy_from_slice(&layer[..3]);
        }
    }

    fn absorb(layer: &mut [u8], below: &[u8], _: &[u8], new: &[u8], _: f32) {
        layer[..3].copy_from_slice(&new[..3]);
        layer[3] = if below[..3] == new[..3] { 0 } else { 255 };
    }

    fn onto(layer: &mut [u8], shown: &[u8], new: &[u8], _: f32) {
        if shown[..3] != new[..3] {
            layer[..3].copy_from_slice(&new[..3]);
            layer[3] = 255;
        }
    }

    fn rebase(base: &mut [u8], _: &[u8], new: &[u8]) {
        base.copy_from_slice(new);
    }

    fn same(a: &[u8], b: &[u8]) -> bool {
        a[..3] == b[..3]
    }

    fn put(out: &mut Vec<u8>, s: u8) {
        out.push(s);
    }

    fn get(bytes: &[u8]) -> u8 {
        bytes[0]
    }
}

/// What [`Stack::sync_region`] changed: nothing, a region of the field (x0, y0, x1, y1; ends excluded), or all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Synced {
    Nothing,
    Region([u32; 4]),
    All,
}

/// Samples by block, those of a block nobody touched left out. Most of a layer is empty, and a whole blend layer is 50 MB.
#[derive(Clone, Debug, PartialEq)]
struct Blocks<T> {
    across: u32,
    blocks: Vec<Option<Arc<Vec<T>>>>,
}

impl<T: Copy + Default> Blocks<T> {
    fn new(w: u32, h: u32) -> Self {
        let (across, down) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
        Self { across, blocks: vec![None; across as usize * down as usize] }
    }

    fn at(x: u32, y: u32, across: u32, channels: usize) -> (usize, usize) {
        (((y / BLOCK) * across + x / BLOCK) as usize, ((y % BLOCK) * BLOCK + x % BLOCK) as usize * channels)
    }

    fn pixel(&self, x: u32, y: u32, channels: usize) -> Option<&[T]> {
        let (b, i) = Self::at(x, y, self.across, channels);
        self.blocks[b].as_ref().map(|s| &s[i..i + channels])
    }

    /// A pixel to change: its block made if it was not there, copied if a state shares it.
    fn pixel_mut(&mut self, x: u32, y: u32, channels: usize) -> &mut [T] {
        let (b, i) = Self::at(x, y, self.across, channels);
        let block = self.blocks[b].get_or_insert_with(|| Arc::new(vec![T::default(); (BLOCK * BLOCK) as usize * channels]));
        &mut Arc::make_mut(block)[i..i + channels]
    }

    fn bytes(&self) -> usize {
        self.blocks.iter().flatten().map(|b| b.len() * size_of::<T>()).sum()
    }

    /// A copy mirrored about the map's middle (`pixel_layer::mirror_source`): its columns (`across_x`) or its rows. Only where it holds
    /// samples: a block it lacks stays empty.
    fn mirrored(&self, w: u32, h: u32, channels: usize, across_x: bool, corners: bool) -> Self {
        let mut out = Self::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = if across_x {
                    (crate::pixel_layer::mirror_source(w, x, corners), y)
                } else {
                    (x, crate::pixel_layer::mirror_source(h, y, corners))
                };
                if let Some(px) = self.pixel(sx, sy, channels) {
                    out.pixel_mut(x, y, channels).copy_from_slice(px);
                }
            }
        }

        out
    }

    /// Whether two hold the very same blocks (shared, not equal by value): one is a copy of the other with nothing written since.
    fn same(&self, other: &Self) -> bool {
        self.across == other.across
            && self.blocks.len() == other.blocks.len()
            && self.blocks.iter().zip(&other.blocks).all(|(a, b)| match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            })
    }

    /// The pixels its blocks cover (x0, y0, x1, y1, the ends past), none without a block.
    fn extent(&self) -> Option<[u32; 4]> {
        let mut out: Option<[u32; 4]> = None;
        for (i, b) in self.blocks.iter().enumerate() {
            if b.is_none() {
                continue;
            }

            let (bx, by) = (i as u32 % self.across.max(1), i as u32 / self.across.max(1));
            let r = [bx * BLOCK, by * BLOCK, (bx + 1) * BLOCK, (by + 1) * BLOCK];
            out = Some(out.map_or(r, |o| [o[0].min(r[0]), o[1].min(r[1]), o[2].max(r[2]), o[3].max(r[3])]));
        }

        out
    }
}

/// A layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer<T> {
    pub id: u64,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,

    /// The procedural feature that writes it (a road), empty for a layer of the user's. Such a layer is not edited by hand.
    pub owner: String,

    /// The scene layer it exports with (its `wce_layer_id`), empty: always.
    pub depends: String,

    /// The variations of a combined project it belongs to, empty: all (narrowed further by its `depends` layer's).
    pub variations: Vec<String>,

    /// Where it holds a block, it is what shows there, whatever is below (a combined project's "Variation patch" layer: those variations'
    /// own base, by the 64 x 64 blocks it differs in). Exact for every type: no difference to add, no rounding.
    pub replace: bool,
    samples: Blocks<T>,
}

impl<T: Copy + Default + PartialEq> Layer<T> {
    /// Whether it holds what `other` holds, its id aside (a road made again the same gets new ids for its layers).
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        self.owner == other.owner
            && self.name == other.name
            && self.visible == other.visible
            && self.opacity == other.opacity
            && self.depends == other.depends
            && self.variations == other.variations
            && self.replace == other.replace
            && self.samples == other.samples
    }

    /// Where its samples differ from `other`'s (`channels` a pixel) by more than `close` allows: their pixels' bounds (x0, y0, x1, y1;
    /// ends excluded), none where they hold the same. A block one holds and the other not is the default there. Its id and settings
    /// aside: compare those first ([`Layer::same_as`]).
    pub fn differs_from(&self, other: &Self, channels: usize, close: &dyn Fn(T, T) -> bool) -> Option<[u32; 4]> {
        let across = self.samples.across;
        let n = (BLOCK * BLOCK) as usize * channels;
        let mut out: Option<[u32; 4]> = None;
        for (b, (x, y)) in self.samples.blocks.iter().zip(&other.samples.blocks).enumerate() {
            let (x, y) = match (x, y) {
                (None, None) => continue,
                (Some(a), Some(c)) if Arc::ptr_eq(a, c) => continue,
                (a, c) => (a.as_deref(), c.as_deref()),
            };
            let get = |s: Option<&Vec<T>>, i: usize| s.map_or_else(T::default, |v| v[i]);
            for i in 0..n {
                if close(get(x, i), get(y, i)) {
                    continue;
                }

                let p = (i / channels) as u32;
                let (px, py) = ((b as u32 % across) * BLOCK + p % BLOCK, (b as u32 / across) * BLOCK + p / BLOCK);
                out = Some(out.map_or([px, py, px + 1, py + 1], |r| [r[0].min(px), r[1].min(py), r[2].max(px + 1), r[3].max(py + 1)]));
            }
        }

        out
    }
}

impl<T: Copy + Default> Layer<T> {
    /// Whether it belongs to a variation by its own list (its `depends` layer's is the scene's to say).
    #[must_use]
    pub fn in_variation(&self, variation: &str) -> bool {
        self.variations.is_empty() || self.variations.iter().any(|v| v == variation)
    }

    /// The bytes in memory of its samples.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.samples.bytes()
    }

    /// The rectangle of pixels it may hold samples in (x0, y0, x1, y1, the ends past; by its 64 x 64 blocks), none when it holds none: what
    /// it changes of the composite.
    #[must_use]
    pub fn extent(&self) -> Option<[u32; 4]> {
        self.samples.extent()
    }
}

/// What a stack holds at a moment. Cheap: the samples are shared.
#[derive(Clone, Debug, PartialEq)]
pub struct State<T> {
    base: Blocks<T>,
    layers: Vec<Layer<T>>,
    working: Option<u64>,
}

/// A map's base and layers.
pub struct Stack<K: Kind> {
    w: u32,
    h: u32,
    base: Blocks<K::Sample>,
    pub layers: Vec<Layer<K::Sample>>,

    /// The layer edits go to, by id; none: the base.
    pub working: Option<u64>,

    /// The state after each edit, by the serial of its record in the field, and the serial last seen.
    states: HashMap<u64, State<K::Sample>>,
    seen: u64,

    /// The layers of other variations than the one viewed: hidden while it is ([`Self::set_view_hidden`]). Not kept in the file or the
    /// states: it is the view's, not the stack's.
    view_hidden: std::collections::HashSet<u64>,
}

// Cheap: the samples are shared blocks (a job works on a copy, `tile_document::jobs`).
impl<K: Kind> Clone for Stack<K> {
    fn clone(&self) -> Self {
        Self {
            w: self.w,
            h: self.h,
            base: self.base.clone(),
            layers: self.layers.clone(),
            working: self.working,
            states: self.states.clone(),
            seen: self.seen,
            view_hidden: self.view_hidden.clone(),
        }
    }
}

impl<K: Kind> Stack<K> {
    /// Whether it is as a copy of it was taken (`clone`): the same base and layers, block for block, the same edits seen. What a job made
    /// from a copy may then take its place (`tile_document::jobs`).
    #[must_use]
    pub fn unchanged_since(&self, copy: &Self) -> bool {
        self.seen == copy.seen
            && self.working == copy.working
            && self.base.same(&copy.base)
            && self.layers.len() == copy.layers.len()
            && self.layers.iter().zip(&copy.layers).all(|(a, b)| {
                a.id == b.id
                    && a.name == b.name
                    && a.visible == b.visible
                    && a.opacity == b.opacity
                    && a.owner == b.owner
                    && a.depends == b.depends
                    && a.variations == b.variations
                    && a.replace == b.replace
                    && a.samples.same(&b.samples)
            })
    }

    /// A stack with no layers over what a field holds.
    pub fn new(field: &K::Field) -> Self {
        let (w, h) = K::size(field);
        let mut base = Blocks::new(w, h);
        let mut px = vec![K::Sample::default(); K::CHANNELS];
        for y in 0..h {
            for x in 0..w {
                K::read(field, x, y, &mut px);
                base.pixel_mut(x, y, K::CHANNELS).copy_from_slice(&px);
            }
        }

        let seen = K::top_id(field);
        let mut s = Self { w, h, base, layers: vec![], working: None, states: HashMap::new(), seen, view_hidden: Default::default() };
        s.states.insert(seen, s.state());
        s
    }

    /// Its width and height in pixels.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// The layers hidden because they belong to other variations than the one viewed (by id; the scene's say for a layer that depends
    /// on one). Whether that changed; the caller then composes the field again ([`Self::apply_all`]).
    pub fn set_view_hidden(&mut self, ids: std::collections::HashSet<u64>) -> bool {
        let changed = ids != self.view_hidden;
        self.view_hidden = ids;
        changed
    }

    /// Whether a layer shows in the view: visible, not transparent, of the variation viewed.
    fn shows(&self, l: &Layer<K::Sample>) -> bool {
        l.visible && l.opacity > 0.0 && !self.view_hidden.contains(&l.id)
    }

    /// Whether a layer is hidden because it belongs to other variations than the one viewed.
    #[must_use]
    pub fn hidden_by_view(&self, id: u64) -> bool {
        self.view_hidden.contains(&id)
    }

    /// A new layer; its id. A layer of the user's goes on top of theirs, under what procedural features own: those apply last, but for
    /// the owners that go under the user's layers ([`UNDER_OWNERS`]), whose layers go on top of those under.
    pub fn add(&mut self, id: u64, name: &str, owner: &str) -> u64 {
        let samples = Blocks::new(self.w, self.h);
        let rank = order_of(owner);
        let at = self.layers.iter().position(|l| order_of(&l.owner) > rank).unwrap_or(self.layers.len());
        self.layers.insert(
            at,
            Layer {
                id,
                name: name.to_owned(),
                visible: true,
                opacity: 1.0,
                owner: owner.to_owned(),
                depends: String::new(),
                variations: vec![],
                replace: false,
                samples,
            },
        );
        id
    }

    /// A layer of the user's, by id: what a procedural feature owns is not theirs to touch.
    #[must_use]
    pub fn user_index(&self, id: u64) -> Option<usize> {
        self.index_of(id).filter(|&i| self.layers[i].owner.is_empty())
    }

    /// Whether what procedural features own applies after everything else, but for what goes under the user's layers, which applies
    /// before them ([`order_of`]).
    #[must_use]
    pub fn owned_on_top(&self) -> bool {
        self.layers.windows(2).all(|w| order_of(&w[0].owner) <= order_of(&w[1].owner))
    }

    /// Makes it so, keeping the order within each part.
    pub fn put_owned_on_top(&mut self) {
        self.layers.sort_by_key(|l| order_of(&l.owner));
    }

    /// Where the layers procedural features own on top begin (the end without any): the user's layers and those under them go before.
    #[must_use]
    pub fn first_on_top(&self) -> usize {
        self.layers.iter().position(|l| order_of(&l.owner) == 2).unwrap_or(self.layers.len())
    }

    #[must_use]
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    #[must_use]
    pub fn state(&self) -> State<K::Sample> {
        State { base: self.base.clone(), layers: self.layers.clone(), working: self.working }
    }

    /// Puts a change of the stack itself in or takes it out (an undo entry of its own): the state, its composite in the field.
    pub fn put_state(&mut self, state: &State<K::Sample>, field: &mut K::Field) {
        (self.base, self.layers, self.working) = (state.base.clone(), state.layers.clone(), state.working);
        self.remember();
        self.apply_all(field);
    }

    /// Mirrors the base and every layer about the map's middle (`Blocks::mirrored`), the field left as it is: the caller mirrors it as an
    /// edit of its own, which [`Self::sync`] then finds the stack already agreeing with, and whose undo puts back the state before.
    pub fn mirror(&mut self, across_x: bool, corners: bool) {
        let (w, h) = (self.w, self.h);
        self.base = self.base.mirrored(w, h, K::CHANNELS, across_x, corners);
        for l in &mut self.layers {
            l.samples = l.samples.mirrored(w, h, K::CHANNELS, across_x, corners);
        }
    }

    /// Keeps the state under the serial last seen: a later undo comes back to it.
    pub fn remember(&mut self) {
        self.states.insert(self.seen, self.state());
        if self.states.len() > STATES {
            let oldest = self.states.keys().copied().min().unwrap_or(0);
            self.states.remove(&oldest);
        }
    }

    /// Follows the field: a new edit goes into the stack, and coming back to an edit it knows puts that state back (an undo, a redo; the
    /// working layer stays the one chosen). Whether anything changed. Not while an edit is open: its record does not exist yet.
    pub fn sync(&mut self, field: &mut K::Field) -> bool {
        self.sync_region(field) != Synced::Nothing
    }

    /// [`Stack::sync`], saying what changed: nothing, the edit's region (a new edit taken in), or all of it (a state put back).
    pub fn sync_region(&mut self, field: &mut K::Field) -> Synced {
        let Some(r) = K::take_edited(field) else { return Synced::Nothing };
        let id = K::top_id(field);
        if id != self.seen
            && let Some(state) = self.states.get(&id).cloned()
        {
            self.seen = id;
            let working = self.working;
            (self.base, self.layers) = (state.base, state.layers);
            self.working = working.filter(|&w| self.index_of(w).is_some());
            self.apply_all(field);
            return Synced::All;
        }

        self.seen = id;
        let changed = self.absorb(field, [r.0, r.1, r.2, r.3]);
        self.remember();
        if changed { Synced::Region([r.0, r.1, r.2, r.3]) } else { Synced::Nothing }
    }

    /// The base's pixel (under every layer), zeros where it holds nothing.
    pub fn base_at(&self, x: u32, y: u32, out: &mut [K::Sample]) {
        self.compose_with(x, y, 0, out, &|_| false);
    }

    /// Which samples the base holds: its blocks' identities (a block changed is a new one, an undo puts the old one back). Cheap.
    #[must_use]
    pub fn base_identity(&self) -> u64 {
        self.base.blocks.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            let p = b.as_ref().map_or(0, |b| Arc::as_ptr(b) as usize as u64);
            (h ^ p).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// What lies under a layer at a pixel: what a procedural feature works from.
    pub fn below(&self, id: u64, x: u32, y: u32, out: &mut [K::Sample]) {
        self.compose(x, y, self.index_of(id).unwrap_or(self.layers.len()), out);
    }

    /// Whether any visible layer whose owner starts with `owner` has a pixel at a place (`empty`: what a layer's pixel holds where it has nothing).
    pub fn owned_at(&self, owner: &str, x: u32, y: u32, empty: impl Fn(&[K::Sample]) -> bool) -> bool {
        x < self.w
            && y < self.h
            && self
                .layers
                .iter()
                .any(|l| self.shows(l) && l.owner.starts_with(owner) && l.samples.pixel(x, y, K::CHANNELS).is_some_and(|p| !empty(p)))
    }

    /// Empties a layer, for a procedural feature to fill.
    pub fn clear_layer(&mut self, id: u64) {
        if let Some(i) = self.index_of(id) {
            self.layers[i].samples = Blocks::new(self.w, self.h);
        }
    }

    /// Sets a pixel of a layer. Not an edit: [`Self::apply_all`] then shows it.
    pub fn put(&mut self, id: u64, x: u32, y: u32, pixel: &[K::Sample]) {
        if let Some(i) = self.index_of(id) {
            self.layers[i].samples.pixel_mut(x, y, K::CHANNELS).copy_from_slice(pixel);
        }
    }

    /// A pixel of a layer as it holds it (not what shows); false, and `out` untouched, without such a layer or with nothing there.
    pub fn get(&self, id: u64, x: u32, y: u32, out: &mut [K::Sample]) -> bool {
        let Some(px) = self.index_of(id).and_then(|i| self.layers[i].samples.pixel(x, y, K::CHANNELS)) else { return false };
        out.copy_from_slice(px);
        true
    }

    /// Whether a layer depends on a scene layer for which `exported` says no.
    pub fn leaves_out(&self, exported: &dyn Fn(&str) -> bool) -> bool {
        self.layers.iter().any(|l| !l.depends.is_empty() && !exported(&l.depends))
    }

    /// Writes into a field what an export gets: the layers `keep` lets through, over the base.
    pub fn export_into(&self, field: &mut K::Field, keep: &dyn Fn(&Layer<K::Sample>) -> bool) {
        let mut out = vec![K::Sample::default(); K::CHANNELS];
        for y in 0..self.h {
            for x in 0..self.w {
                self.compose_with(x, y, self.layers.len(), &mut out, keep);
                K::write(field, x, y, &out);
            }
        }
    }

    /// The whole composite an export gets with the layers `keep` lets through, pixel after pixel, row after row (`CHANNELS` samples
    /// each): what [`Self::export_into`] writes, without a field.
    #[must_use]
    pub fn composite(&self, keep: &dyn Fn(&Layer<K::Sample>) -> bool) -> Vec<K::Sample> {
        let mut all = Vec::with_capacity(self.w as usize * self.h as usize * K::CHANNELS);
        let mut out = vec![K::Sample::default(); K::CHANNELS];
        for y in 0..self.h {
            for x in 0..self.w {
                self.compose_with(x, y, self.layers.len(), &mut out, keep);
                all.extend_from_slice(&out);
            }
        }

        all
    }

    /// The composite at a pixel from the base up to, not including, layer `end`, as the view shows it.
    fn compose(&self, x: u32, y: u32, end: usize, out: &mut [K::Sample]) {
        self.compose_with(x, y, end, out, &|l| !self.view_hidden.contains(&l.id));
    }

    fn compose_with(&self, x: u32, y: u32, end: usize, out: &mut [K::Sample], keep: &dyn Fn(&Layer<K::Sample>) -> bool) {
        match self.base.pixel(x, y, K::CHANNELS) {
            Some(px) => out.copy_from_slice(px),
            None => out.fill(K::Sample::default()),
        }

        for layer in self.layers[..end].iter().filter(|l| l.visible && l.opacity > 0.0 && keep(l)) {
            if let Some(px) = layer.samples.pixel(x, y, K::CHANNELS) {
                if layer.replace {
                    out.copy_from_slice(px);
                } else {
                    K::over(out, px, layer.opacity);
                }
            }
        }
    }

    /// Writes the composite over a rectangle into the field.
    pub fn apply(&self, field: &mut K::Field, rect: [u32; 4]) {
        let mut out = vec![K::Sample::default(); K::CHANNELS];
        for y in rect[1]..rect[3].min(self.h) {
            for x in rect[0]..rect[2].min(self.w) {
                self.compose(x, y, self.layers.len(), &mut out);
                K::write(field, x, y, &out);
            }
        }
    }

    /// [`Stack::apply`], and the rectangle (x0, y0, x1, y1, the ends past) of the samples it changed, none when none did: a layer's
    /// [`Layer::extent`] is by its blocks, and what follows the ground (the walls near it, laid again) asked for far more than moved
    /// (user 2026-12-07: a kit wall dragged laid again every wall 250 m around it).
    pub fn apply_changed(&self, field: &mut K::Field, rect: [u32; 4]) -> Option<[u32; 4]> {
        let (mut out, mut was) = (vec![K::Sample::default(); K::CHANNELS], vec![K::Sample::default(); K::CHANNELS]);
        let mut bounds: Option<[u32; 4]> = None;
        for y in rect[1]..rect[3].min(self.h) {
            for x in rect[0]..rect[2].min(self.w) {
                self.compose(x, y, self.layers.len(), &mut out);
                K::read(field, x, y, &mut was);
                if K::same(&out, &was) {
                    continue;
                }

                K::write(field, x, y, &out);
                bounds = Some(bounds.map_or([x, y, x + 1, y + 1], |b| [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)]));
            }
        }

        bounds
    }

    /// Writes the composite into the whole field.
    pub fn apply_all(&self, field: &mut K::Field) {
        self.apply(field, [0, 0, self.w, self.h]);
    }

    /// Takes an edit of the field over a rectangle into the working layer, or the base with none. Whether anything differed. A hidden layer
    /// takes it too and it does not show, which the panel warns of: paint going elsewhere would be worse. The field then goes back to what
    /// the stack composes: what layers above cover, what a hidden layer holds.
    pub fn absorb(&mut self, field: &mut K::Field, rect: [u32; 4]) -> bool {
        let target = self.working.and_then(|id| self.index_of(id));
        let (x1, y1) = (rect[2].min(self.w), rect[3].min(self.h));
        let (mut shown, mut new, mut below) =
            (vec![K::Sample::default(); K::CHANNELS], vec![K::Sample::default(); K::CHANNELS], vec![K::Sample::default(); K::CHANNELS]);
        let mut bounds: Option<[u32; 4]> = None;
        for y in rect[1]..y1 {
            for x in rect[0]..x1 {
                self.compose(x, y, self.layers.len(), &mut shown);
                K::read(field, x, y, &mut new);
                if K::same(&shown, &new) {
                    continue;
                }

                bounds = Some(bounds.map_or([x, y, x + 1, y + 1], |b| [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)]));
                let shows = |l: &Layer<K::Sample>| self.shows(l);
                if let Some(k) = target.filter(|&k| self.layers[k].replace) {
                    self.fill_block(k, x, y);
                    K::onto(self.layers[k].samples.pixel_mut(x, y, K::CHANNELS), &shown, &new, 1.0);
                    continue;
                }

                match target {
                    Some(k) if shows(&self.layers[k]) && self.layers[k + 1..].iter().any(shows) => {
                        let opacity = self.layers[k].opacity;
                        K::onto(self.layers[k].samples.pixel_mut(x, y, K::CHANNELS), &shown, &new, opacity);
                    }

                    Some(k) if shows(&self.layers[k]) => {
                        self.compose(x, y, k, &mut below);
                        let opacity = self.layers[k].opacity;
                        K::absorb(self.layers[k].samples.pixel_mut(x, y, K::CHANNELS), &below, &shown, &new, opacity);
                    }

                    Some(k) => K::onto(self.layers[k].samples.pixel_mut(x, y, K::CHANNELS), &shown, &new, 1.0),
                    None if self.layers.iter().any(shows) => K::onto(self.base.pixel_mut(x, y, K::CHANNELS), &shown, &new, 1.0),
                    None => K::rebase(self.base.pixel_mut(x, y, K::CHANNELS), &shown, &new),
                }
            }
        }

        let Some(bounds) = bounds else { return false };
        self.apply(field, bounds);
        true
    }

    /// Makes the block of a replace layer at a pixel, where it has none, from what shows below it there: it then changes nothing until
    /// painted.
    fn fill_block(&mut self, k: usize, x: u32, y: u32) {
        if self.layers[k].samples.pixel(x, y, K::CHANNELS).is_some() {
            return;
        }

        let (x0, y0) = (x / BLOCK * BLOCK, y / BLOCK * BLOCK);
        let mut px = vec![K::Sample::default(); K::CHANNELS];
        for by in y0..(y0 + BLOCK).min(self.h) {
            for bx in x0..(x0 + BLOCK).min(self.w) {
                self.compose(bx, by, k, &mut px);
                self.layers[k].samples.pixel_mut(bx, by, K::CHANNELS).copy_from_slice(&px);
            }
        }
    }

    /// Merges a layer into the one below it, or into the base. A merged layer applies its opacity for good; a hidden one goes.
    pub fn merge_down(&mut self, index: usize) {
        if index >= self.layers.len() {
            return;
        }

        let top = self.layers.remove(index);
        if self.working == Some(top.id) {
            self.working = None;
        }

        if !top.visible {
            return;
        }

        let mut px = vec![K::Sample::default(); K::CHANNELS];
        for y in 0..self.h {
            for x in 0..self.w {
                let Some(l) = top.samples.pixel(x, y, K::CHANNELS) else { continue };
                px.copy_from_slice(l);
                let target = match index.checked_sub(1) {
                    Some(under) => &mut self.layers[under].samples,
                    None => &mut self.base,
                };

                if top.replace {
                    target.pixel_mut(x, y, K::CHANNELS).copy_from_slice(&px);
                } else {
                    K::over(target.pixel_mut(x, y, K::CHANNELS), &px, top.opacity);
                }
            }
        }
    }

    /// One stack of several variations' (docs/plans/tile_variations.md, "The terrain merge"): the base is the reference's; the others'
    /// bases become **patches** right above it, patches building on patches (Revision 1: a level is often the one below it changed). In
    /// the sources' order, each variation against what the patches so far give it: a 64 x 64 block where its base differs goes into a
    /// replacing layer "Variation patch: <variations>" of it and of every later variation whose base has that block the same (`small`'s
    /// changes one layer of `small, medium`, `medium`'s own one of `medium`); then every variation's layers, in each variation's order, a layer that several have the same (id, settings and samples)
    /// once. A layer belongs to the variations that had it (none listed: all). What a variation's export composes is then its own
    /// composite, sample for sample ([`Self::composite`]). Layer ids that two different layers had are made new by `new_id`.
    ///
    /// # Errors
    ///
    /// No sources, no such reference, or maps of different sizes.
    pub fn combine(sources: &[(&str, &Self)], reference: usize, new_id: &mut dyn FnMut() -> u64) -> Result<Self, String> {
        Self::combine_by(sources, reference, new_id, &|_, a, b| a == b)
    }

    /// [`Self::combine`] with what makes a block of samples the same for a variation (`same(variation, candidate, its own)`): heights
    /// are the same when they are stored as the same 16-bit values in its range, so that a level stored in another range shares the
    /// patches of the levels it builds on and still exports as it was.
    ///
    /// # Errors
    ///
    /// As `combine`.
    pub fn combine_by(
        sources: &[(&str, &Self)],
        reference: usize,
        new_id: &mut dyn FnMut() -> u64,
        same: &dyn Fn(usize, &[K::Sample], &[K::Sample]) -> bool,
    ) -> Result<Self, String> {
        let Some(&(_, r)) = sources.get(reference) else { return Err(format!("no variation {reference} of {}", sources.len())) };
        if let Some((name, s)) = sources.iter().find(|(_, s)| (s.w, s.h) != (r.w, r.h)) {
            return Err(format!("{name}'s map is {} x {}, the reference's {} x {}", s.w, s.h, r.w, r.h));
        }

        let names = |set: &[usize]| -> Vec<String> {
            if set.len() == sources.len() { vec![] } else { set.iter().map(|&i| sources[i].0.to_owned()).collect() }
        };

        // The patches: per variation (but the reference) in order, the blocks the patches so far do not give it, each in a layer of the
        // variations from it on whose base has that block the same.
        let blank = || Some(Arc::new(vec![K::Sample::default(); (BLOCK * BLOCK) as usize * K::CHANNELS]));
        let zeros = vec![K::Sample::default(); (BLOCK * BLOCK) as usize * K::CHANNELS];
        let same_block = |v: usize, candidate: &Option<Arc<Vec<K::Sample>>>, own: &Option<Arc<Vec<K::Sample>>>| {
            same(v, candidate.as_deref().map_or(zeros.as_slice(), Vec::as_slice), own.as_deref().map_or(zeros.as_slice(), Vec::as_slice))
        };
        let order = (0..sources.len()).filter(|&i| i != reference).collect::<Vec<_>>();
        let mut patches: Vec<(Vec<usize>, Blocks<K::Sample>)> = vec![];
        for (at, &v) in order.iter().enumerate() {
            let base = &sources[v].1.base;
            let mut by_set: Vec<(Vec<usize>, Blocks<K::Sample>)> = vec![];
            for (i, block) in base.blocks.iter().enumerate() {
                // What the patches so far give it here: the last of them of it that holds the block, else the reference's base.
                let given = patches
                    .iter()
                    .rev()
                    .find(|(set, b)| set.contains(&v) && b.blocks[i].is_some())
                    .map_or(&r.base.blocks[i], |(_, b)| &b.blocks[i]);
                if same_block(v, given, block) {
                    continue;
                }

                let set = std::iter::once(v)
                    .chain(order[at + 1..].iter().copied().filter(|&w| same_block(w, block, &sources[w].1.base.blocks[i])))
                    .collect::<Vec<_>>();
                let slot = match by_set.iter().position(|(s, _)| *s == set) {
                    Some(k) => k,
                    None => {
                        by_set.push((set, Blocks::new(r.w, r.h)));
                        by_set.len() - 1
                    }
                };
                by_set[slot].1.blocks[i] = block.clone().or_else(blank);
            }

            patches.extend(by_set);
        }

        let mut layers = vec![];
        for (set, samples) in patches {
            let variations = names(&set);
            layers.push(Layer {
                id: new_id(),
                name: format!("Variation patch: {}", variations.join(", ")),
                visible: true,
                opacity: 1.0,
                owner: String::new(),
                depends: String::new(),
                variations,
                replace: true,
                samples,
            });
        }

        // Every variation's layers: each sequence merged into what the ones before made, so that each keeps its order.
        let same = |a: &Layer<K::Sample>, b: &Layer<K::Sample>| {
            a.id == b.id
                && a.name == b.name
                && a.visible == b.visible
                && a.opacity == b.opacity
                && a.owner == b.owner
                && a.depends == b.depends
                && a.replace == b.replace
                && a.samples == b.samples
        };
        let mut merged: Vec<(Layer<K::Sample>, Vec<usize>)> = vec![];
        for (i, (_, s)) in sources.iter().enumerate() {
            let (n, m) = (merged.len(), s.layers.len());
            let w = m + 1;
            let mut t = vec![0u32; (n + 1) * w];
            for a in (0..n).rev() {
                for b in (0..m).rev() {
                    t[a * w + b] = if same(&merged[a].0, &s.layers[b]) {
                        t[(a + 1) * w + b + 1] + 1
                    } else {
                        t[(a + 1) * w + b].max(t[a * w + b + 1])
                    };
                }
            }

            let mut next = Vec::with_capacity(n + m);
            let mut old = std::mem::take(&mut merged).into_iter();
            let (mut a, mut b) = (0, 0);
            while a < n || b < m {
                if a < n && b < m && t[a * w + b] == t[(a + 1) * w + b + 1] + 1 && same(&old.as_slice()[0].0, &s.layers[b]) {
                    let mut item = old.next().expect("a < n");
                    item.1.push(i);
                    next.push(item);
                    a += 1;
                    b += 1;
                } else if a < n && (b == m || t[(a + 1) * w + b] >= t[a * w + b + 1]) {
                    next.push(old.next().expect("a < n"));
                    a += 1;
                } else {
                    next.push((s.layers[b].clone(), vec![i]));
                    b += 1;
                }
            }

            merged = next;
        }

        let mut used = layers.iter().map(|l| l.id).collect::<std::collections::HashSet<_>>();
        for (mut l, set) in merged {
            if !used.insert(l.id) {
                l.id = new_id();
                used.insert(l.id);
            }

            l.variations = names(&set);
            layers.push(l);
        }

        let mut out = Self {
            w: r.w,
            h: r.h,
            base: r.base.clone(),
            layers,
            working: None,
            states: HashMap::new(),
            seen: 0,
            view_hidden: Default::default(),
        };
        out.put_owned_on_top();
        Ok(out)
    }

    fn write(&self, out: &mut Vec<u8>) {
        for v in [self.w, self.h, self.layers.len() as u32] {
            out.extend(v.to_le_bytes());
        }

        out.extend(self.working.unwrap_or(0).to_le_bytes());
        write_blocks::<K>(out, &self.base);
        for l in &self.layers {
            out.extend(l.id.to_le_bytes());
            put_text(out, &l.name);
            put_text(out, &l.owner);
            put_text(out, &l.depends);
            put_text(out, &l.variations.join(","));
            out.push(u8::from(l.replace));
            out.push(u8::from(l.visible));
            out.extend(l.opacity.to_le_bytes());
            write_blocks::<K>(out, &l.samples);
        }
    }

    fn read(r: &mut Reader, version: u32) -> Result<Self, String> {
        let (w, h, n) = (r.u32()?, r.u32()?, r.u32()?);
        let working = Some(r.u64()?).filter(|&id| id != 0);
        let base = read_blocks::<K>(r, w, h)?;
        let mut layers = vec![];
        for _ in 0..n {
            let (id, name, owner) = (r.u64()?, r.text()?, r.text()?);
            let depends = if version >= 3 { r.text()? } else { String::new() };
            let (variations, replace) = if version >= 4 {
                (r.text()?.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect(), r.take(1)?[0] != 0)
            } else {
                (vec![], false)
            };
            let (visible, opacity) = (r.take(1)?[0] != 0, r.f32()?);
            let samples = read_blocks::<K>(r, w, h)?;
            if RETIRED_OWNERS.iter().any(|o| owner.starts_with(o)) {
                continue;
            }

            layers.push(Layer { id, name, visible, opacity, owner, depends, variations, replace, samples });
        }

        Ok(Self { w, h, base, layers, working, states: HashMap::new(), seen: 0, view_hidden: Default::default() })
    }
}

fn write_blocks<K: Kind>(out: &mut Vec<u8>, b: &Blocks<K::Sample>) {
    out.extend((b.blocks.iter().flatten().count() as u32).to_le_bytes());
    for (i, block) in b.blocks.iter().enumerate() {
        if let Some(block) = block {
            out.extend((i as u32).to_le_bytes());
            block.iter().for_each(|&s| K::put(out, s));
        }
    }
}

fn read_blocks<K: Kind>(r: &mut Reader, w: u32, h: u32) -> Result<Blocks<K::Sample>, String> {
    let mut b = Blocks::new(w, h);
    for _ in 0..r.u32()? {
        let i = r.u32()? as usize;
        let bytes = r.take((BLOCK * BLOCK) as usize * K::CHANNELS * K::BYTES)?;
        let slot = b.blocks.get_mut(i).ok_or("terrain layers: a block out of its map")?;
        *slot = Some(Arc::new(bytes.chunks_exact(K::BYTES).map(K::get).collect()));
    }

    Ok(b)
}

/// A stack's state, of whichever type: what an undo entry of a change of the stack keeps.
#[derive(Clone)]
pub enum AnyState {
    Height(State<f32>),
    Blend(State<u16>),
    Ground(State<u8>),
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s.as_bytes());
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.bytes.len() {
            return Err("terrain layers: the file ends early".to_owned());
        }

        let (head, tail) = self.bytes.split_at(n);
        self.bytes = tail;
        Ok(head)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from(self.u32()?) | u64::from(self.u32()?) << 32)
    }

    fn text(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// A tile's layers: the types it has any of.
#[derive(Default)]
pub struct TerrainLayers {
    pub height: Option<Stack<Height>>,
    pub blend: Option<Stack<Blend>>,
    pub ground: Option<Stack<Ground>>,

    /// Changed since it was last saved.
    pub dirty: bool,

    /// The state before a change still in progress (an opacity being dragged), which its undo entry goes back to.
    pub pending: Option<AnyState>,
    next_id: u64,
}

impl std::fmt::Debug for TerrainLayers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = (
            self.height.as_ref().map_or(0, |s| s.layers.len()),
            self.blend.as_ref().map_or(0, |s| s.layers.len()),
            self.ground.as_ref().map_or(0, |s| s.layers.len()),
        );
        write!(f, "TerrainLayers {n:?}")
    }
}

impl TerrainLayers {
    /// An id for a new layer.
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Whether there is nothing to keep.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.height.as_ref().is_none_or(|s| s.layers.is_empty())
            && self.blend.as_ref().is_none_or(|s| s.layers.is_empty())
            && self.ground.as_ref().is_none_or(|s| s.layers.is_empty())
    }

    /// Shows variations of a combined project (`None`: every layer, as a project of one variation): a layer shows when it belongs to a
    /// shown variation that has its scene layer (`scene_has(key, variation)`, by `wce_layer_id`, for the layers that export with one);
    /// the others count as hidden in every stack. One shown: exactly its terrain; several: the patches of each together. Which types
    /// changed: their fields need composing again ([`Stack::apply_all`]).
    pub fn set_view(&mut self, shown: Option<&[String]>, scene_has: &dyn Fn(&str, &str) -> bool) -> [bool; 3] {
        fn hidden<K: Kind>(
            s: &Stack<K>,
            shown: Option<&[String]>,
            scene_has: &dyn Fn(&str, &str) -> bool,
        ) -> std::collections::HashSet<u64> {
            let Some(shown) = shown else { return Default::default() };
            s.layers
                .iter()
                .filter(|l| !shown.iter().any(|v| l.in_variation(v) && (l.depends.is_empty() || scene_has(&l.depends, v))))
                .map(|l| l.id)
                .collect()
        }

        [
            self.height.as_mut().is_some_and(|s| s.set_view_hidden(hidden(s, shown, scene_has))),
            self.blend.as_mut().is_some_and(|s| s.set_view_hidden(hidden(s, shown, scene_has))),
            self.ground.as_mut().is_some_and(|s| s.set_view_hidden(hidden(s, shown, scene_has))),
        ]
    }

    /// A variation's layers as a project of that variation alone has them (docs/plans/tile_variations.md, the exports): those that
    /// belong to it, and export with a scene layer it has (`scene_has`), their variations cleared. The bases stay.
    #[must_use]
    pub fn for_variation(&self, variation: &str, scene_has: &dyn Fn(&str) -> bool) -> Self {
        fn only<K: Kind>(s: &Stack<K>, v: &str, scene_has: &dyn Fn(&str) -> bool) -> Stack<K> {
            let mut s = s.clone();
            s.layers.retain(|l| l.in_variation(v) && (l.depends.is_empty() || scene_has(&l.depends)));
            for l in &mut s.layers {
                l.variations.clear();
            }

            if s.working.is_some_and(|id| s.index_of(id).is_none()) {
                s.working = None;
            }

            s.view_hidden.clear();
            s.states.clear();
            s
        }

        Self {
            height: self.height.as_ref().map(|s| only(s, variation, scene_has)),
            blend: self.blend.as_ref().map(|s| only(s, variation, scene_has)),
            ground: self.ground.as_ref().map(|s| only(s, variation, scene_has)),
            dirty: true,
            pending: None,
            next_id: self.next_id,
        }
    }

    /// One project's layers of several variations' ([`Stack::combine`] for each type). A type is in all of them or in none: a variation
    /// without layers of a type has to be given a stack over its map (`Stack::new`).
    ///
    /// # Errors
    ///
    /// A type some variations have and others not, or what [`Stack::combine`] refuses.
    pub fn combine(sources: &[(&str, &Self)], reference: usize) -> Result<Self, String> {
        Self::combine_in(sources, reference, None)
    }

    /// [`Self::combine`] with each source's height range (min_height, scale; its row's): heights the same as stored in it are the same
    /// ([`Stack::combine_by`]).
    ///
    /// # Errors
    ///
    /// As `combine`.
    pub fn combine_in(sources: &[(&str, &Self)], reference: usize, ranges: Option<&[(f64, f64)]>) -> Result<Self, String> {
        let mut out = Self { next_id: sources.iter().map(|(_, s)| s.next_id).max().unwrap_or(0), ..Self::default() };
        let mut next_id = out.next_id;
        let mut new_id = || {
            next_id += 1;
            next_id
        };

        fn kind<K: Kind>(
            what: &str,
            sources: &[(&str, &TerrainLayers)],
            get: impl Fn(&TerrainLayers) -> Option<&Stack<K>>,
            reference: usize,
            new_id: &mut dyn FnMut() -> u64,
            same: &dyn Fn(usize, &[K::Sample], &[K::Sample]) -> bool,
        ) -> Result<Option<Stack<K>>, String> {
            let stacks = sources.iter().filter_map(|(n, s)| get(s).map(|st| (*n, st))).collect::<Vec<_>>();
            if stacks.is_empty() {
                return Ok(None);
            }

            if stacks.len() != sources.len() {
                return Err(format!("{what} layers: some variations have them, others not"));
            }

            Stack::combine_by(&stacks, reference, new_id, same).map(Some)
        }

        let stored = |v: usize, a: &[f32], b: &[f32]| match ranges.and_then(|r| r.get(v)) {
            Some(&(min, scale)) => a.iter().zip(b).all(|(x, y)| {
                crate::height_field::quantize(f64::from(*x), min, scale) == crate::height_field::quantize(f64::from(*y), min, scale)
            }),
            None => a == b,
        };
        out.height = kind("height", sources, |s| s.height.as_ref(), reference, &mut new_id, &stored)?;
        out.blend = kind("blend", sources, |s| s.blend.as_ref(), reference, &mut new_id, &|_, a, b| a == b)?;
        out.ground = kind("ground type", sources, |s| s.ground.as_ref(), reference, &mut new_id, &|_, a, b| a == b)?;
        out.next_id = next_id;
        out.dirty = true;
        Ok(out)
    }

    /// The file's bytes.
    ///
    /// # Errors
    ///
    /// It could not be compressed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut raw = vec![];
        raw.extend(self.next_id.to_le_bytes());
        raw.push(u8::from(self.height.is_some()));
        if let Some(s) = &self.height {
            s.write(&mut raw);
        }

        raw.push(u8::from(self.blend.is_some()));
        if let Some(s) = &self.blend {
            s.write(&mut raw);
        }

        raw.push(u8::from(self.ground.is_some()));
        if let Some(s) = &self.ground {
            s.write(&mut raw);
        }

        let mut out = MAGIC.to_vec();
        out.extend(VERSION.to_le_bytes());
        out.extend((raw.len() as u64).to_le_bytes());
        out.extend(deflate_bytes(&raw).map_err(|e| e.to_string())?);
        Ok(out)
    }

    /// Reads the file's bytes.
    ///
    /// # Errors
    ///
    /// They are not such a file, or of a newer version.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut head = Reader { bytes };
        if head.take(4)? != MAGIC {
            return Err("not a terrain layers file".to_owned());
        }

        let version = head.u32()?;
        if version > VERSION {
            return Err(format!("terrain layers: version {version} is newer than this editor"));
        }

        let size = head.u64()? as usize;
        let mut raw = vec![0u8; size];
        inflate_bytes(head.bytes, &mut raw).map_err(|e| e.to_string())?;
        let mut r = Reader { bytes: &raw };
        let next_id = r.u64()?;
        let mut out = Self { next_id, ..Self::default() };
        if r.take(1)?[0] != 0 {
            out.height = Some(Stack::read(&mut r, version)?);
        }

        if r.take(1)?[0] != 0 {
            out.blend = Some(Stack::read(&mut r, version)?);
        }

        if r.take(1)?[0] != 0 {
            out.ground = Some(Stack::read(&mut r, version)?);
        }

        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_unchanged_until_one_is_written() {
        let mut s = Stack::<Height> {
            w: 128,
            h: 128,
            base: Blocks::new(128, 128),
            layers: vec![],
            working: None,
            states: HashMap::new(),
            seen: 0,
            view_hidden: Default::default(),
        };
        let id = s.add(7, "a", "");
        s.put(id, 3, 3, &[1.0]);
        let copy = s.clone();
        assert!(s.unchanged_since(&copy));
        let mut written = copy.clone();
        written.put(id, 100, 100, &[2.0]);
        assert!(s.unchanged_since(&copy) && !written.unchanged_since(&copy), "a write copies the block it touches");
        s.layers[0].visible = false;
        assert!(!s.unchanged_since(&copy));
    }

    #[test]
    fn a_layers_extent_is_its_blocks() {
        let mut l = Layer::<f32> {
            id: 1,
            name: String::new(),
            visible: true,
            opacity: 1.0,
            owner: String::new(),
            depends: String::new(),
            variations: vec![],
            replace: false,
            samples: Blocks::new(300, 200),
        };
        assert_eq!(l.extent(), None);
        *l.samples.pixel_mut(70, 10, 1).first_mut().unwrap() = 1.0;
        *l.samples.pixel_mut(130, 140, 1).first_mut().unwrap() = 1.0;
        assert_eq!(l.extent(), Some([64, 0, 192, 192]));
    }

    #[test]
    fn combined_variations_each_compose_as_they_did() {
        // Three variations: a and b share their base and a layer, c's base differs; b and c have a layer of their own each, c's of
        // the same id as a's shared one.
        let base = |h: f32| {
            let mut s = Stack::<Height> {
                w: 70,
                h: 3,
                base: Blocks::new(70, 3),
                layers: vec![],
                working: None,
                states: HashMap::new(),
                seen: 0,
                view_hidden: Default::default(),
            };
            for x in 0..70 {
                for y in 0..3 {
                    s.base.pixel_mut(x, y, 1)[0] = 10.0 + x as f32 * 0.25;
                }
            }

            s.base.pixel_mut(65, 1, 1)[0] = h;
            s
        };
        let mut a = base(11.0);
        let hills = a.add(1, "hills", "");
        a.put(hills, 5, 1, &[2.5]);
        let mut b = a.clone();
        let walls = b.add(2, "walls", "");
        b.put(walls, 6, 2, &[-1.0]);
        let mut c = base(37.5);
        let own = c.add(1, "moat", "");
        c.put(own, 7, 0, &[-3.0]);
        let sources = [("a", &a), ("b", &b), ("c", &c)];
        let mut next = 100;
        let combined = Stack::combine(&sources, 0, &mut || {
            next += 1;
            next
        })
        .unwrap();

        let names = combined.layers.iter().map(|l| (l.name.as_str(), l.variations.join(","))).collect::<Vec<_>>();
        assert_eq!(
            names,
            [("Variation patch: c", "c".to_owned()), ("hills", "a,b".to_owned()), ("walls", "b".to_owned()), ("moat", "c".to_owned())]
        );
        let ids = combined.layers.iter().map(|l| l.id).collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 4, "the moat got an id of its own");
        for (v, s) in sources {
            assert_eq!(combined.composite(&|l| l.in_variation(v)), s.composite(&|_| true), "{v}");
        }

        // Viewing b: c's layers count as hidden.
        let mut view = combined.clone();
        view.set_view_hidden(view.layers.iter().filter(|l| !l.in_variation("b")).map(|l| l.id).collect());
        let mut out = [0.0];
        view.compose(65, 1, view.layers.len(), &mut out);
        assert_eq!(out[0], 11.0);

        // A layer that exports with a scene layer follows that layer's variations too.
        let mut layers = TerrainLayers { height: Some(combined), ..TerrainLayers::default() };
        let walls = layers.height.as_ref().unwrap().layers.iter().position(|l| l.name == "walls").unwrap();
        layers.height.as_mut().unwrap().layers[walls].depends = "7".to_owned();
        let changed = layers.set_view(Some(&["b".to_owned()]), &|key, _| key != "7");
        let s = layers.height.as_ref().unwrap();
        assert!(changed[0] && s.hidden_by_view(s.layers[walls].id), "walls' scene layer is not in b");
        assert!(!s.hidden_by_view(s.layers.iter().find(|l| l.name == "hills").unwrap().id));
        layers.set_view(None, &|_, _| false);
        assert!(!layers.height.as_ref().unwrap().layers.iter().any(|l| layers.height.as_ref().unwrap().hidden_by_view(l.id)), "no view");
    }

    #[test]
    fn a_variation_base_gives_back_heights_a_difference_could_not() {
        // A tile 9 cm high against one of 20 m: 20 + (0.0123457 - 20) is not 0.0123457 in f32; the replacing block is.
        let field = |m: f64| {
            let mut f = HeightField::flat(130, 2, 0.0);
            f.set_range(0.0, 30.0);
            f.begin_edit().unwrap();
            for x in 0..130 {
                f.set_metres(x, 0, m + f64::from(x) * 1e-4).unwrap();
            }

            f.end_edit();
            f
        };
        let (low, high) = (field(0.0123457), field(20.0));
        let (a, b) = (Stack::<Height>::new(&low), Stack::<Height>::new(&high));
        let mut next = 0;
        let combined = Stack::combine(&[("aa", &a), ("ab", &b)], 1, &mut || {
            next += 1;
            next
        })
        .unwrap();
        assert!(combined.layers[0].replace && combined.layers[0].variations == ["aa"]);
        assert_eq!(combined.layers[0].samples.blocks.iter().flatten().count(), 3, "the blocks that differ, whole");
        assert_eq!(combined.composite(&|l| l.in_variation("aa")), a.composite(&|_| true));
        assert_eq!(combined.composite(&|l| l.in_variation("ab")), b.composite(&|_| true));

        // Painted while it is the working layer: what it covers changes for aa only, a block it lacked is made from what showed.
        let mut s = combined;
        let mut f = low.clone();
        s.set_view_hidden(s.layers.iter().filter(|l| !l.in_variation("aa")).map(|l| l.id).collect());
        s.apply_all(&mut f);
        s.working = Some(s.layers[0].id);
        let before = s.composite(&|l| l.in_variation("ab"));
        f.begin_edit().unwrap();
        f.set_metres(5, 1, 3.0).unwrap();
        f.end_edit();
        s.absorb(&mut f, [0, 0, 130, 2]);
        assert!((f.metres(5, 1) - 3.0).abs() < 1e-5);
        assert_eq!(s.composite(&|l| l.in_variation("ab")), before, "ab never sees it");
    }

    #[test]
    fn patches_build_on_patches() {
        // `b` is `a` with its first block changed; `c` is `b` with its second block changed too.
        let field = |first: f64, second: f64| {
            let mut f = HeightField::flat(130, 2, 0.0);
            f.set_range(0.0, 30.0);
            f.begin_edit().unwrap();
            f.set_metres(3, 0, first).unwrap();
            f.set_metres(70, 0, second).unwrap();
            f.end_edit();
            f
        };
        let (a, b, c) = (field(1.0, 1.0), field(5.0, 1.0), field(5.0, 9.0));
        let stacks = [Stack::<Height>::new(&a), Stack::<Height>::new(&b), Stack::<Height>::new(&c)];
        let mut next = 0;
        let combined = Stack::combine(&[("a", &stacks[0]), ("b", &stacks[1]), ("c", &stacks[2])], 0, &mut || {
            next += 1;
            next
        })
        .unwrap();
        let patches = combined.layers.iter().map(|l| (l.name.as_str(), l.samples.blocks.iter().flatten().count())).collect::<Vec<_>>();
        assert_eq!(patches, [("Variation patch: b, c", 1), ("Variation patch: c", 1)], "b's change is c's too; c's own on it");
        for (v, s) in ["a", "b", "c"].iter().zip(&stacks) {
            assert_eq!(combined.composite(&|l| l.in_variation(v)), s.composite(&|_| true), "{v}");
        }
    }

    #[test]
    fn a_variation_alone_keeps_its_layers_and_composes_the_same() {
        let field = |m: f64| {
            let mut f = HeightField::flat(130, 2, 0.0);
            f.set_range(0.0, 30.0);
            f.begin_edit().unwrap();
            for x in 0..130 {
                f.set_metres(x, 0, m + f64::from(x) * 1e-2).unwrap();
            }

            f.end_edit();
            f
        };
        let (low, high) = (field(1.0), field(20.0));
        let (a, b) = (Stack::<Height>::new(&low), Stack::<Height>::new(&high));
        let mut next = 0;
        let mut combined = TerrainLayers {
            height: Some(
                Stack::combine(&[("aa", &a), ("ab", &b)], 1, &mut || {
                    next += 1;
                    next
                })
                .unwrap(),
            ),
            ..TerrainLayers::default()
        };

        // A layer that exports with a scene layer ab does not have, and one of every variation.
        let s = combined.height.as_mut().unwrap();
        let id = s.add(50, "with the keep", "");
        let at = s.user_index(id).unwrap();
        s.layers[at].depends = "keep".to_owned();
        s.put(id, 3, 1, &[7.0]);
        s.add(51, "everywhere", "");
        for (v, layers) in [("aa", vec!["everywhere", "with the keep"]), ("ab", vec!["everywhere"])] {
            let one = combined.for_variation(v, &|k| k != "keep" || v == "aa");
            let s = one.height.as_ref().unwrap();
            let mut names = s.layers.iter().filter(|l| l.name != "Variation patch: aa").map(|l| l.name.as_str()).collect::<Vec<_>>();
            names.sort_unstable();
            assert_eq!(names, layers, "{v}");
            assert!(s.layers.iter().all(|l| l.variations.is_empty()), "{v}: no variations of its own");
            let theirs = combined.height.as_ref().unwrap().composite(&|l| l.in_variation(v) && (l.depends != "keep" || v == "aa"));
            assert_eq!(s.composite(&|_| true), theirs, "{v}");
        }
    }

    fn stack() -> (HeightField, Stack<Height>) {
        let field = HeightField::flat(4, 4, 100.0);
        let s = Stack::new(&field);
        (field, s)
    }

    fn edit(field: &mut HeightField, x: u32, y: u32, metres: f64) {
        field.begin_edit().unwrap();
        field.set_metres(x, y, metres).unwrap();
        field.end_edit();
    }

    #[test]
    fn apply_changed_gives_the_samples_that_moved_not_the_layers_blocks() {
        let (mut f, mut s) = stack();
        let id = s.add(1, "wall", "");
        s.put(id, 2, 1, &[5.0]);
        let whole = s.layers[0].extent().expect("a block");
        assert_eq!(s.apply_changed(&mut f, whole), Some([2, 1, 3, 2]));
        assert_eq!(f.metres(2, 1), 105.0);

        // Written again the same: nothing moved.
        assert_eq!(s.apply_changed(&mut f, whole), None);
    }

    #[test]
    fn a_height_layer_takes_the_edit_and_adds() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        edit(&mut f, 1, 1, 110.0);
        assert!(s.absorb(&mut f, [0, 0, 4, 4]));
        assert_eq!(f.metres(1, 1), 110.0);

        // Hidden, the base shows: it never had the edit.
        s.layers[0].visible = false;
        s.apply_all(&mut f);
        assert_eq!(f.metres(1, 1), 100.0);
        s.layers[0].visible = true;
        s.layers[0].opacity = 0.5;
        s.apply_all(&mut f);
        assert_eq!(f.metres(1, 1), 105.0);
    }

    #[test]
    fn an_edit_at_half_opacity_lands_where_it_was_made() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        s.layers[0].opacity = 0.5;
        edit(&mut f, 0, 0, 104.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        assert!((f.metres(0, 0) - 104.0).abs() < 0.001);
    }

    #[test]
    fn with_no_working_layer_the_base_takes_it() {
        let (mut f, mut s) = stack();
        s.add(1, "hills", "");
        edit(&mut f, 2, 2, 90.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        assert_eq!(s.layers[0].bytes(), 0);
        s.layers[0].visible = false;
        s.apply_all(&mut f);
        assert_eq!(f.metres(2, 2), 90.0);
    }

    #[test]
    fn nothing_differs_nothing_grows() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        assert!(!s.absorb(&mut f, [0, 0, 4, 4]));
        assert_eq!(s.layers[0].bytes(), 0);
    }

    #[test]
    fn a_layer_keeps_only_the_blocks_it_was_touched_in() {
        let (mut f, mut s) = (HeightField::flat(200, 200, 0.0), Stack::<Height>::new(&HeightField::flat(200, 200, 0.0)));
        s.working = Some(s.add(1, "hills", ""));
        edit(&mut f, 190, 190, 3.0);
        s.absorb(&mut f, [0, 0, 200, 200]);
        assert_eq!(s.layers[0].samples.blocks.iter().flatten().count(), 1);
        edit(&mut f, 1, 2, 1.0);
        s.absorb(&mut f, [0, 0, 200, 200]);
        assert_eq!(s.layers[0].samples.blocks.iter().flatten().count(), 2);
        assert_eq!(s.layers[0].samples.pixel(190, 190, 1), Some(&[3.0f32][..]));
    }

    #[test]
    fn a_hidden_layer_takes_the_paint_and_it_does_not_show() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        edit(&mut f, 1, 1, 104.0);
        s.sync(&mut f);
        s.layers[0].visible = false;
        s.apply_all(&mut f);
        edit(&mut f, 1, 1, 102.0);
        s.sync(&mut f);
        assert_eq!(f.metres(1, 1), 100.0);
        s.layers[0].visible = true;
        s.apply_all(&mut f);
        assert_eq!(f.metres(1, 1), 106.0);
    }

    #[test]
    fn what_a_feature_owns_stays_on_top_of_the_users_layers() {
        let (_, mut s) = stack();
        s.add(1, "road", "road:1#0");
        s.add(2, "mine", "");
        s.add(3, "mine too", "");
        assert_eq!(s.layers.iter().map(|l| l.id).collect::<Vec<_>>(), [2, 3, 1]);
        assert!(s.owned_on_top());
        assert_eq!(s.user_index(1), None);
        assert_eq!(s.user_index(3), Some(1));

        // A tile saved before they had to be.
        s.layers.swap(1, 2);
        assert!(!s.owned_on_top());
        s.put_owned_on_top();
        assert!(s.owned_on_top());
    }

    #[test]
    fn the_texture_rules_go_under_the_users_layers() {
        let (_, mut s) = stack();
        s.add(1, "road", "road:1#0");
        s.add(2, "mine", "");
        s.add(3, "rules", crate::texture_rules::OWNER);
        s.add(4, "mine too", "");
        assert_eq!(s.layers.iter().map(|l| l.id).collect::<Vec<_>>(), [3, 2, 4, 1]);
        assert!(s.owned_on_top());
        assert_eq!(s.first_on_top(), 3);
        assert_eq!(s.user_index(3), None);

        s.layers.swap(0, 3);
        assert!(!s.owned_on_top());
        s.put_owned_on_top();
        assert_eq!(s.layers.iter().map(|l| l.id).collect::<Vec<_>>(), [3, 2, 4, 1]);
    }

    #[test]
    fn a_height_edit_under_a_layer_lands_where_it_was_made() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "mine", ""));
        s.add(2, "road", "road:1#0");
        s.layers[0].opacity = 0.5;
        edit(&mut f, 1, 1, 104.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        assert!((f.metres(1, 1) - 104.0).abs() < 0.001);
    }

    #[test]
    fn paint_over_a_layer_does_not_keep_that_layer_when_it_goes() {
        // The base all of channel 0, a road's channel 5 over half of it.
        let mut base = [0u16; 16];
        base[0] = 65535;
        let mut road = [0u16; 16];
        road[5] = 32768;
        let mut shown = base;
        Blend::over(&mut shown, &road, 1.0);

        // A stroke turns what shows half into channel 2.
        let mut new = shown.map(|v| v / 2);
        new[2] = 65535 - new.iter().map(|&v| u32::from(v)).sum::<u32>() as u16;
        Blend::onto(&mut base, &shown, &new, 1.0);
        assert!(base[5] <= 2, "{base:?}");
        assert!(base[2] > 30000, "{base:?}");
        assert_eq!(base.iter().map(|&v| u32::from(v)).sum::<u32>(), 65535, "{base:?}");
    }

    #[test]
    fn a_hidden_blend_layer_keeps_what_it_held() {
        let mut layer = [0u16; 16];
        layer[1] = 65535;
        let mut shown = [0u16; 16];
        shown[0] = 65535;

        // A quarter of channel 2 painted over what shows, none of which is this layer's.
        let mut new = [0u16; 16];
        (new[0], new[2]) = (49151, 16384);
        Blend::onto(&mut layer, &shown, &new, 1.0);
        assert!(layer[1].abs_diff(49151) <= 2 && layer[2].abs_diff(16384) <= 2, "{layer:?}");

        // Ground types: the same, and what was not painted stays.
        let mut layer = [7u8, 7, 7, 255];
        Ground::onto(&mut layer, &[1, 1, 1, 255], &[1, 1, 1, 255], 1.0);
        assert_eq!(layer, [7, 7, 7, 255]);
    }

    #[test]
    fn undo_and_redo_follow_the_stack_even_into_a_hidden_layer() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        s.remember();
        s.layers[0].visible = false;
        s.apply_all(&mut f);
        s.remember();
        edit(&mut f, 1, 1, 105.0);
        s.sync(&mut f);
        assert_eq!(s.layers[0].samples.pixel(1, 1, 1), Some(&[5.0f32][..]));

        f.undo();
        s.sync(&mut f);
        assert!(s.layers[0].samples.pixel(1, 1, 1).is_none());
        f.redo();
        s.sync(&mut f);
        assert_eq!(s.layers[0].samples.pixel(1, 1, 1), Some(&[5.0f32][..]));
        assert_eq!(f.metres(1, 1), 100.0);
    }

    #[test]
    fn a_new_edit_after_an_undo_is_a_new_edit() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        s.remember();
        edit(&mut f, 1, 1, 105.0);
        s.sync(&mut f);
        f.undo();
        s.sync(&mut f);
        edit(&mut f, 2, 2, 103.0);
        s.sync(&mut f);
        assert!(s.layers[0].samples.pixel(1, 1, 1).is_none_or(|p| p[0] == 0.0));
        assert_eq!(s.layers[0].samples.pixel(2, 2, 1), Some(&[3.0f32][..]));
    }

    #[test]
    fn a_change_of_the_stack_goes_back_and_a_later_undo_finds_it() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        s.remember();
        edit(&mut f, 1, 1, 105.0);
        s.sync(&mut f);

        // Hidden as an undo entry of its own, then a stroke on top.
        let before = s.state();
        s.layers[0].visible = false;
        s.apply_all(&mut f);
        let after = s.state();
        s.put_state(&after, &mut f);
        s.working = None;
        edit(&mut f, 2, 2, 90.0);
        s.sync(&mut f);

        // The stroke goes: the layer is still hidden.
        f.undo();
        s.sync(&mut f);
        assert!(!s.layers[0].visible);
        assert_eq!(f.metres(2, 2), 100.0);
        s.put_state(&before, &mut f);
        assert!(s.layers[0].visible);
        assert_eq!(f.metres(1, 1), 105.0);
    }

    #[test]
    fn merging_down_keeps_the_terrain() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "a", ""));
        edit(&mut f, 1, 1, 105.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        s.working = Some(s.add(2, "b", ""));
        edit(&mut f, 1, 1, 107.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        s.merge_down(1);
        assert_eq!(s.layers.len(), 1);
        s.apply_all(&mut f);
        assert_eq!(f.metres(1, 1), 107.0);
        s.merge_down(0);
        assert!(s.layers.is_empty());
        s.apply_all(&mut f);
        assert_eq!(f.metres(1, 1), 107.0);
    }

    #[test]
    fn a_blend_layer_goes_over_by_its_weights_and_keeps_the_sum() {
        let mut out = [65535u16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

        // A quarter of channel 2 over all of channel 0.
        let mut layer = [0u16; 16];
        layer[2] = 16384;
        Blend::over(&mut out, &layer, 1.0);
        assert_eq!(out.iter().map(|&v| u32::from(v)).sum::<u32>(), 65535);
        assert!(out[0].abs_diff(49151) <= 1 && out[2].abs_diff(16384) <= 1, "{out:?}");

        // Nothing there: nothing happens.
        let before = out;
        Blend::over(&mut out, &[0; 16], 1.0);
        assert_eq!(out, before);
    }

    #[test]
    fn a_blend_edit_comes_back_from_its_layer() {
        let mut below = [0u16; 16];
        below[0] = 65535;
        let mut new = [0u16; 16];
        (new[0], new[3]) = (40000, 25535);
        let mut layer = [0u16; 16];
        Blend::absorb(&mut layer, &below, &below, &new, 1.0);
        let mut out = below;
        Blend::over(&mut out, &layer, 1.0);
        assert!(Blend::same(&out, &new), "{out:?}");
    }

    #[test]
    fn a_ground_layer_replaces_where_it_has_a_pixel() {
        let mut out = [1u8, 2, 3, 255];
        Ground::over(&mut out, &[9, 9, 9, 0], 1.0);
        assert_eq!(out, [1, 2, 3, 255]);
        Ground::over(&mut out, &[9, 8, 7, 255], 1.0);
        assert_eq!(out, [9, 8, 7, 255]);

        // The same as below: nothing there, so that the layers under it still show.
        let mut layer = [0u8; 4];
        Ground::absorb(&mut layer, &[4, 4, 4, 255], &[4, 4, 4, 255], &[4, 4, 4, 255], 1.0);
        assert_eq!(layer[3], 0);
    }

    #[test]
    fn the_file_gives_back_what_it_was_given() {
        let (mut f, mut s) = stack();
        let mut l = TerrainLayers::default();
        let id = l.new_id();
        s.working = Some(s.add(id, "Hills ñ", "road:7"));
        s.layers[0].depends = "12".to_owned();
        edit(&mut f, 1, 2, 104.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        s.layers[0].opacity = 0.75;
        l.height = Some(s);
        let back = TerrainLayers::from_bytes(&l.to_bytes().unwrap()).unwrap();
        let (a, b) = (l.height.as_ref().unwrap(), back.height.as_ref().unwrap());
        assert_eq!(a.layers, b.layers);
        assert_eq!(a.base, b.base);
        assert_eq!(b.working, Some(id));
        assert!(back.blend.is_none() && back.ground.is_none());
        let mut back = back;
        assert_eq!(back.new_id(), id + 1);
    }

    #[test]
    fn a_shelved_tools_layer_is_dropped_when_opened() {
        let (_, mut s) = stack();
        s.add(1, "Erosion", "erosion#00000000000000ab");
        s.add(2, "hills", "");
        let l = TerrainLayers { height: Some(s), ..TerrainLayers::default() };
        let back = TerrainLayers::from_bytes(&l.to_bytes().unwrap()).unwrap();
        assert_eq!(back.height.unwrap().layers.iter().map(|l| l.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn an_export_leaves_out_what_depends_on_a_layer_left_out() {
        let (mut f, mut s) = stack();
        s.working = Some(s.add(1, "hills", ""));
        edit(&mut f, 1, 1, 105.0);
        s.absorb(&mut f, [0, 0, 4, 4]);
        s.layers[0].depends = "7".to_owned();
        assert!(s.leaves_out(&|k| k != "7"));
        assert!(!s.leaves_out(&|_| true));
        let mut out = f.clone();
        s.export_into(&mut out, &|l| l.depends != "7");
        assert_eq!(out.metres(1, 1), 100.0);
        assert_eq!(f.metres(1, 1), 105.0);
    }

    #[test]
    fn a_bad_file_is_an_error() {
        assert!(TerrainLayers::from_bytes(b"nope").is_err());
        assert!(TerrainLayers::from_bytes(b"WCTL").is_err());
    }
}
