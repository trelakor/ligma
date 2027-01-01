//! What Figma draws over its canvas, drawn by Ligma: selection, handles,
//! hover outlines, size labels, frame and section names, measurements,
//! scrollbars and the rest. Figma's main thread sends it each frame along
//! with the render tree, as the frame's `uiCommands`, which its render worker
//! draws over the scene. With Ligma's renderer on, Figma's worker gets no
//! frames, so Ligma draws both, in the same frame, as Figma's worker does
//!
//! `uiCommands` is a header (see `header`), then a run of commands: a
//! `UICommandType` varint, then that command's Kiwi message,
//! `UI<Name>Command` in `render.bkiwi` (`UICommand` has a field for each).
//! Circles and strokes in batches, as vector editing draws, aren't Kiwi but
//! packed as they are (see `packed`), and strokes the same as the last
//! frame's are only said to be, so each tab's frames are read in order by a
//! `Decoder` of its own. Positions are in pane
//! units: a device pixel is `(point - viewPaneOffset) · zoomScale`, as the
//! last `SET_VIEW_PANE_OFFSET` and `SET_ZOOM_SCALE` set. Colors are a `Color`
//! of floats or a u32 of bytes R, G, B, A from the low byte up
//!
//! Each frame's commands are recorded into a picture once, as they come, and
//! the present thread draws that picture over the scene

use crate::native_renderer::fast::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use skia_safe::{
    font_arguments::{variation_position::Coordinate, VariationPosition},
    paint, path_effect::PathEffect, vertices::VertexMode, BlendMode, Canvas, Color4f, Data, FilterMode, Font, FontArguments, FontHinting, FontMgr,
    FourByteTag, Image, Matrix, MipmapMode, Paint, Path, PathBuilder, PathFillType, Picture, PictureRecorder, Point, RRect, Rect, SamplingOptions, Vertices,
};

use super::adjust::Adjust;
use super::outlines::Set;
use super::rt::{Raw, Schema, Value};
use super::tree::{Align, Grid, Guides, Kind};

/// A frame's overlay, ready to draw over the scene in device pixels
pub type Overlay = Option<Picture>;

/// One command drawn, in device pixels, and whether it's drawn where the
/// screen is rather than the canvas, as the rulers are
struct Item {
    picture: Picture,
    screen: bool,
    /// Whether it's the layout guides
    guides: bool,
}

/// `items` as one picture, the rulers over the rest, as page guides, sent
/// after them, go under them. Each is a band Figma fills along the top or
/// the left, with marks along it. Those that span a band are the ruler
/// itself, the rest its marks and where the selection is
fn compose(items: &[Item]) -> Option<Picture> {
    let band = |across: bool| {
        items.iter().enumerate().filter(|(_, item)| item.screen).map(|(i, item)| (i, item.picture.cull_rect())).find(|(_, r)| match across {
            true => r.top <= 1.0 && r.width() >= 8.0 * r.height() && r.height() >= 8.0,
            false => r.left <= 1.0 && r.height() >= 8.0 * r.width() && r.width() >= 8.0,
        })
    };
    let (top, left) = (band(true), band(false));
    let first = top.iter().chain(&left).map(|(i, _)| *i).min().unwrap_or(usize::MAX);
    let (top, left) = (top.map(|(_, r)| r), left.map(|(_, r)| r));
    // Across a band, wherever along it, as marks run past its ends. A
    // picture's bounds leave room for the miters of its strokes
    let within = |from: f32, to: f32, start: f32, end: f32| from >= start - 4.0 && to <= end + 4.0;
    let inside = |i: usize, r: &Rect, band: Option<Rect>| {
        i >= first
            && band.is_some_and(|band| match band.width() > band.height() {
                true => within(r.top, r.bottom, band.top, band.bottom),
                false => within(r.left, r.right, band.left, band.right),
            })
    };
    let mut parts: [Vec<&Picture>; 4] = Default::default();
    for (i, item) in items.iter().enumerate() {
        let r = item.picture.cull_rect();
        let which = match (item.screen, inside(i, &r, top), inside(i, &r, left)) {
            (true, true, false) if top.is_some_and(|band| r.width() < band.width() / 2.0) => 2,
            (true, false, true) if left.is_some_and(|band| r.height() < band.height() / 2.0) => 3,
            (true, true, _) | (true, _, true) => 1,
            _ => 0,
        };
        parts[which].push(&item.picture);
    }
    // Each ruler's marks within it, past where the other crosses it
    let across = top.map(|band| Rect::from_ltrb(left.map_or(band.left, |left| left.right.max(band.left)), band.top, band.right, band.bottom));
    let down = left.map(|band| Rect::from_ltrb(band.left, top.map_or(band.top, |top| top.bottom.max(band.top)), band.right, band.bottom));
    let mut recorder = PictureRecorder::new();
    let canvas = recorder.begin_recording(Rect::from_xywh(-1e5, -1e5, 2e5, 2e5), false);
    for (part, clip) in parts.iter().zip([None, None, across, down]) {
        canvas.save();
        if let Some(clip) = clip {
            canvas.clip_rect(clip, skia_safe::ClipOp::Intersect, true);
        }
        for picture in part {
            canvas.draw_picture(picture, None, None);
        }
        canvas.restore();
    }
    recorder.finish_recording_as_picture(None)
}

/// Where a frame shows Figma's canvas, as its header says: a unit of it in
/// device pixels, where its origin is, the size of what's shown, and the
/// screen's pixels a CSS pixel
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub scale: f64,
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub dpr: f64,
}

impl Place {
    /// The part of the canvas that's shown
    pub fn shown(&self) -> Rect {
        let (x, y) = (-self.origin.0 / self.scale, -self.origin.1 / self.scale);
        Rect::from_ltrb(x as f32, y as f32, (x + self.size.0 / self.scale) as f32, (y + self.size.1 / self.scale) as f32)
    }
}

/// Frames in a row whose overlay can't be read, and for how long, before
/// Figma's renderer is left to draw the tab. The schema of a Figma build
/// comes a little after its first frames
const LOST: u32 = 8;
const LOST_FOR: Duration = Duration::from_secs(3);

/// Turns frames' commands into pictures, keeping what later frames refer
/// back to
pub struct Decoder {
    schema: &'static Schema,
    /// The schema current when last looked at, as the commands are read
    /// with the Figma build's own once a tab hands it over
    seen: &'static Schema,
    /// The message definition of each command type, by type
    messages: Vec<Option<u32>>,
    names: Vec<Arc<str>>,
    /// Section names, kept by snapshot, as a frame whose names haven't
    /// changed sends only the snapshot's hash
    sections: Option<(u64, Value)>,
    /// The last frame's batches of strokes, by their place among them, which
    /// the next frame refers back to where they're the same
    strokes: Vec<Path>,
    /// The cells of the grids the last frame outlined, by the grid's id, as
    /// they're sent again only once they change
    grids: HashMap<(u32, u32), Value>,
    /// Images Figma's registered to be drawn, by their ids
    images: HashMap<u64, Image>,
    /// The layout guides shown, as the last frame to send them has them, and
    /// where the frame being read shows the canvas
    guides: Vec<Guides>,
    place: Place,
    /// The image being cropped
    cropped: Option<Cropped>,
    /// Commands and icons seen that aren't drawn yet, logged once each
    skipped: crate::native_renderer::fast::HashSet<String>,
    /// Frames in a row whose commands couldn't be read through, and what was
    /// wrong with the last, so each thing wrong is logged once
    failures: u32,
    failing: Option<Instant>,
    wrong: String,
    /// The last frame's commands and its overlay: Figma sends the same again
    /// in frames where only what's under it changed, which is shown as is
    last: Option<Last>,
    /// Takes outline mode's strokes of the frame being read, for `outlines`
    /// to draw instead
    outlines: Option<Set>,
    /// What the canvas was last cleared with for outline mode, and whether the
    /// frame being read is shown in it though Figma drew it out of it
    cleared: Color4f,
    outlined: bool,
}

#[derive(Clone)]
struct Last {
    bytes: Vec<u8>,
    place: Place,
    /// Whether it has layout guides, which the place moves too
    guided: bool,
    /// As `Decoder::outlined`
    outlined: bool,
    drawn: Picture,
}

struct Cropped {
    /// As `fetch_image` in run.rs takes it
    key: String,
    /// What it's wanted at, in device pixels, and whether it's been asked for
    width: f32,
    asked: bool,
    image: Option<Image>,
}

impl Decoder {
    pub fn new() -> Option<Self> {
        let seen = Schema::current();
        let (schema, (messages, names)) = [seen, Schema::bundled()].into_iter().find_map(|schema| Some((schema, Self::commands(schema)?)))?;
        Some(Decoder {
            schema,
            seen,
            messages,
            names,
            sections: None,
            strokes: Vec::new(),
            grids: HashMap::default(),
            images: HashMap::default(),
            guides: Vec::new(),
            place: Place::default(),
            cropped: None,
            skipped: Default::default(),
            failures: 0,
            failing: None,
            wrong: String::new(),
            last: None,
            outlines: None,
            cleared: Color4f::new(1.0, 1.0, 1.0, 1.0),
            outlined: false,
        })
    }

    /// The message definition and name of each command type in `schema`
    fn commands(schema: &Schema) -> Option<(Vec<Option<u32>>, Vec<Arc<str>>)> {
        let types = schema.def("UICommandType")?;
        let command = schema.def("UICommand")?;
        let count = types.fields.iter().map(|f| f.value as usize + 1).max().unwrap_or(0);
        let mut messages = vec![None; count];
        let mut names: Vec<Arc<str>> = vec![Arc::from(""); count];
        for t in &types.fields {
            let want = format!("{}command", t.name.replace('_', "").to_lowercase());
            names[t.value as usize] = t.name.clone();
            messages[t.value as usize] = command.fields.iter().find(|f| f.name.to_lowercase() == want).and_then(|f| match f.ty {
                super::rt::Type::Def(d) => Some(d),
                _ => None,
            });
        }
        Some((messages, names))
    }

    /// Reads with the current schema from now on, if it's changed and has
    /// the commands
    fn follow_schema(&mut self) {
        let current = Schema::current();
        if std::ptr::eq(current, self.seen) {
            return;
        }
        self.seen = current;
        if let Some((messages, names)) = Self::commands(current) {
            (self.schema, self.messages, self.names) = (current, messages, names);
            (self.failures, self.failing) = (0, None);
            self.last = None;
        }
    }

    /// The overlay of a frame, from its `uiCommands`, where it shows the
    /// canvas, and the layout guides shown, when they've changed
    pub fn decode(&mut self, bytes: &[u8], place: Place, guides: Option<&[Guides]>) -> Overlay {
        let changed = guides.filter(|guides| *guides != self.guides);
        if let Some(guides) = changed {
            self.guides = guides.to_vec();
        }
        if bytes.is_empty() {
            return None;
        }
        self.follow_schema();
        if let Some(last) = self.last.as_ref().filter(|last| last.bytes == bytes && last.outlined == self.outlined && !(last.guided && (changed.is_some() || last.place != place))) {
            return Some(last.drawn.clone());
        }
        self.place = place;
        let mut items = Vec::new();
        match self.draw(bytes, &mut items) {
            Ok(()) => (self.failures, self.failing) = (0, None),
            Err(error) => {
                self.failures += 1;
                self.failing.get_or_insert_with(Instant::now);
                if self.wrong != error {
                    log::warn!("native renderer: Figma's overlay couldn't be read: {error}");
                    self.wrong = error;
                }
            }
        }
        let drawn = compose(&items)?;
        let guided = items.iter().any(|item| item.guides);
        self.last = Some(Last { bytes: bytes.to_vec(), place, guided, outlined: self.outlined, drawn: drawn.clone() });
        Some(drawn)
    }

    /// `decode`, of a frame of outline mode with its outlines, which come
    /// apart
    pub fn decode_outlined(&mut self, bytes: &[u8], place: Place, guides: Option<&[Guides]>) -> (Overlay, Option<Set>) {
        self.last = None;
        self.outlines = Some(Set::at(&place));
        let drawn = self.decode(bytes, place, guides);
        // As big as they are, and never the same again
        self.last = None;
        (drawn, self.outlines.take().filter(|_| self.failures == 0))
    }

    /// The same for a frame that goes over outlines kept from others, as it's
    /// without them, and has layers' names as they are out of outline mode
    pub fn decode_over_outlines(&mut self, bytes: &[u8], place: Place, guides: Option<&[Guides]>) -> Overlay {
        self.outlined = true;
        let drawn = self.decode(bytes, place, guides);
        self.outlined = false;
        drawn
    }

    /// The image the last frame needs that isn't here, once, and how wide in
    /// device pixels, to be handed over with `arrived`
    pub fn wanted(&mut self) -> Option<(String, f32)> {
        let cropped = self.cropped.as_mut().filter(|cropped| !cropped.asked)?;
        cropped.asked = true;
        Some((cropped.key.clone(), cropped.width))
    }

    /// The last frame's overlay again, now that image `key` has come, unless
    /// it's no longer needed
    pub fn arrived(&mut self, key: &str, image: Image) -> Overlay {
        self.cropped.as_mut().filter(|cropped| cropped.key == key)?.image = Some(image);
        let last = self.last.take()?;
        self.outlined = last.outlined;
        let drawn = self.decode(&last.bytes, last.place, None);
        self.outlined = false;
        drawn
    }

    /// The overlay of a frame that came before one sent ahead of it, read
    /// without taking it as the last, as the one missing is still to come
    pub fn decode_ahead(&mut self, bytes: &[u8], place: Place, guides: Option<&[Guides]>) -> Overlay {
        let (strokes, grids, sections, last) = (self.strokes.clone(), self.grids.clone(), self.sections.clone(), self.last.clone());
        let before = guides.map(|_| self.guides.clone());
        let drawn = self.decode(bytes, place, guides);
        (self.strokes, self.grids, self.sections, self.last) = (strokes, grids, sections, last);
        if let Some(before) = before {
            self.guides = before;
        }
        drawn
    }

    /// Whether frame after frame can't be read, as when Figma's changed how
    /// it sends its overlay: a canvas without selections or handles can't be
    /// worked on, so Figma's renderer should draw it instead
    pub fn lost(&self) -> bool {
        self.failures >= LOST && self.failing.is_some_and(|at| at.elapsed() >= LOST_FOR)
    }

    /// What's wrong with the last frame or isn't drawn of it
    #[cfg(test)]
    pub fn wrong(&mut self) -> Option<String> {
        let wrong = (self.failures > 0).then(|| self.wrong.clone());
        wrong.into_iter().chain(self.skipped.drain().map(|what| format!("{what} isn't drawn"))).reduce(|all, next| format!("{all}, {next}"))
    }

    /// Reads a frame's header, up to its commands, and gives how they're
    /// packed and how many there are:
    ///
    /// - the version: 3 in mid 2026, 4 from November 2026, 7 from December,
    ///   and 6 where strokes aren't kept from frame to frame
    /// - 0, the count of commands, then the count of images registered
    /// - whether there's a rectangle the commands are within, and that, as
    ///   with a grid frame selected
    /// - 2, the images again: each an id and its bytes
    /// - 3, the count of commands again
    ///
    /// A later version is read as the last known, as most changes before
    /// were new commands, and these checks say where it's not laid out so
    fn header(raw: &mut Raw, schema: &Schema, registered: &mut HashMap<u64, Image>) -> Result<(u32, u32), String> {
        let version = raw.uint()?;
        let first = raw.uint()?;
        let count = raw.uint()?;
        let images = raw.uint()?;
        let bounds = raw.uint()?;
        if bounds == 1 {
            raw.value(schema.index("Rect").ok_or("no Rect in the schema")?)?;
        }
        let second = raw.uint()?;
        if (first, second, raw.uint()?) != (0, 2, images) || bounds > 1 {
            return Err(format!("unexpected header, version {version}"));
        }
        for _ in 0..images {
            let id = raw.uint64()?;
            let length = raw.uint()? as usize;
            if let Some(image) = Image::from_encoded(Data::new_copy(raw.take(length)?)) {
                registered.insert(id, image);
            }
        }
        if (raw.uint()?, raw.uint()?) != (3, count) {
            return Err(format!("unexpected header, version {version}"));
        }
        Ok((version, count))
    }

    /// Each command of a frame's, as drawn
    fn draw(&mut self, bytes: &[u8], items: &mut Vec<Item>) -> Result<(), String> {
        let mut raw = Raw::new(self.schema, bytes);
        let (version, count) = Self::header(&mut raw, self.schema, &mut self.images)?;
        let before = std::mem::take(&mut self.strokes);
        let mut grids = std::mem::take(&mut self.grids);
        let mut cropped = self.cropped.take();
        let mut state = State { zoom: 1.0, offset: (0.0, 0.0) };
        // Outline mode's are what comes once the canvas is cleared for them,
        // and the dashed boxes after the flush that follows
        let (mut outlining, mut flushed, mut points) = (false, false, Vec::new());
        // Layers' names come before sections'
        let mut names = self.outlined;
        // Dev: each command, the view it's drawn in and where it lands, a
        // frame every 3 s, while ligma-overlay-dump is in the temp folder
        static DUMPED: Mutex<Option<Instant>> = Mutex::new(None);
        let dump = super::dev() && {
            let mut last = DUMPED.lock().unwrap();
            let due = last.is_none_or(|at| at.elapsed().as_secs() >= 3);
            if due {
                *last = Some(Instant::now());
            }
            due && std::env::temp_dir().join("ligma-overlay-dump").exists()
        };
        for _ in 0..count {
            if raw.done() {
                break;
            }
            let t = raw.uint()?;
            let Some(&message) = self.messages.get(t as usize) else {
                return Err(format!("unknown command {t} at byte {}", raw.at()));
            };
            let name = self.names[t as usize].clone();
            if let (Some(set), Some(message)) = (self.outlines.as_mut(), message) {
                if outlining && &*name == "STROKE" {
                    set.stroke(&mut raw, message, &mut points)?;
                    continue;
                }
                if (outlining || flushed) && &*name == "RENDER_DASHED_LINES" {
                    let value = raw.value(message)?;
                    let (lines, dashes) = dashed_lines(&value);
                    set.dashed(&lines, dashes)?;
                    continue;
                }
                flushed = outlining && &*name == "FLUSH" || flushed && &*name == "STROKE";
                outlining = &*name == "CLEAR" || outlining && &*name != "FLUSH";
            }
            // Each on its own, so where it lands is known
            let mut recorder = PictureRecorder::new();
            let canvas = recorder.begin_recording(Rect::from_xywh(-1e5, -1e5, 2e5, 2e5), true);
            let mut value = Value::Array(Vec::new());
            let drawn = if packed(&name, version) {
                canvas.save();
                canvas.concat(&state.matrix());
                self.batch(&name, version, &mut raw, &before, canvas)?;
                canvas.restore();
                true
            } else {
                // Without its definition there's no telling where it ends
                value = raw.value(message.ok_or_else(|| format!("{name} has no definition, at byte {}", raw.at()))?)?;
                // What the last frame had that this one's still of goes on
                match &*name {
                    "RENDER_GRID_CELL_OUTLINES" | "RENDER_GRID_DRAG_OVERLAY" => {
                        let id = grid_id(&value);
                        if let Some(outline) = value.get("outline").cloned().or_else(|| grids.remove(&id)) {
                            self.grids.insert(id, outline);
                        }
                    }
                    "RENDER_RASTER_EDIT_MODE_IMAGE" => self.cropped = cropped.take(),
                    _ => {}
                }
                match &*name {
                    "CLEAR" if self.outlines.is_some() => self.cleared = color(value.get("color")),
                    "RENDER_SECTION_NAMES" => names = false,
                    "FILL_TEXT" if names => recolor(&mut value, |had| name_over_outlines(had, self.cleared)),
                    _ => {}
                }
                self.command(&name, &value, &mut state, canvas)
            };
            if let Some(picture) = recorder.finish_recording_as_picture(None).filter(|picture| !picture.cull_rect().is_empty()) {
                let bounds = picture.cull_rect();
                if dump {
                    super::render::trace(|| format!("overlay {name} zoom={:.4} offset={:.1},{:.1} at {:.0},{:.0} {:.0}x{:.0}", state.zoom, state.offset.0, state.offset.1, bounds.left, bounds.top, bounds.width(), bounds.height()));
                }
                items.push(Item { picture, screen: state.offset == (0.0, 0.0), guides: &*name == "RENDER_LAYOUT_GRIDS" });
            }
            if !drawn {
                let what = match value.get("image").or(value.get("handles")) {
                    Some(which) => format!("{name} {}", which.str()),
                    None => name.to_string(),
                };
                if self.skipped.insert(what.clone()) {
                    log::info!("native renderer: Figma's overlay command {what} isn't drawn yet");
                }
            }
        }
        Ok(())
    }

    /// Reads and draws one command packed as it is rather than as Kiwi:
    /// counts and colors as varints, sizes and points as plain floats
    fn batch(&mut self, name: &str, version: u32, raw: &mut Raw, before: &[Path], canvas: &Canvas) -> Result<(), String> {
        let color = |raw: &mut Raw| -> Result<Color4f, String> { Ok(bytes_color(raw.uint()?)) };
        if name == "BATCH_FILL_AND_STROKE_CIRCLES" {
            let count = raw.uint()? as usize;
            let radius = raw.float()?;
            let inside = fill(color(raw)?, true);
            let width = raw.float()?;
            let outside = stroke(color(raw)?, width, true);
            for center in raw.points(count)? {
                canvas.draw_circle(center, radius, &inside);
                canvas.draw_circle(center, radius, &outside);
            }
            return Ok(());
        }
        // The same strokes as the last frame's batch in this place, drawn in
        // what may be another color
        let same = version >= 7 && raw.uint()? == 1;
        let color = color(raw)?;
        let width = raw.float()?;
        let path = if same {
            before.get(self.strokes.len()).cloned().unwrap_or_else(|| PathBuilder::new().detach())
        } else {
            let mixed = name == "BATCH_STROKES";
            let count = if mixed { raw.uint()? as usize } else { 0 };
            let points = raw.uint()? as usize;
            // How many points each stroke has: 2 for a line, else 4 for a
            // cubic, which all of `BATCH_STROKE_CUBICS` are
            let counts = raw.take(count)?;
            let points = raw.points(points)?;
            let mut path = PathBuilder::new();
            let mut at = 0;
            let lengths = counts.iter().map(|&n| n as usize).chain(std::iter::repeat_n(4, if mixed { 0 } else { points.len() / 4 }));
            for n in lengths {
                match points.get(at..at + n) {
                    Some(&[from, to]) => path.move_to(from).line_to(to),
                    Some(&[from, a, b, to]) => path.move_to(from).cubic_to(a, b, to),
                    _ => return Err(format!("a stroke of {n} points, at byte {}", raw.at())),
                };
                at += n;
            }
            path.detach()
        };
        // Skia would mark where an empty one is
        if !path.is_empty() {
            canvas.draw_path(&path, &stroke(color, width, true));
        }
        self.strokes.push(path);
        Ok(())
    }

    /// Draws one command, false if it's one not drawn
    fn command(&mut self, name: &str, v: &Value, state: &mut State, canvas: &Canvas) -> bool {
        canvas.save();
        canvas.concat(&state.matrix());
        let drawn = match name {
            "SET_ZOOM_SCALE" => {
                state.zoom = num(v, "zoomScale", 1.0);
                true
            }
            "SET_VIEW_PANE_OFFSET" => {
                state.offset = vector(v.get("viewPaneOffset"));
                true
            }
            "FLUSH" | "CLEAR" | "SET_VIEWPORT" | "FLUSH_SHIMMER" | "FLUSH_PROCESSING_SHIMMER_BAND" => true,
            "STROKE" | "STROKE_WITH_SHIMMER" => {
                let path = network(v.get("network"), false);
                canvas.draw_path(&path, &stroke(color(v.get("color")), num(v, "thickness", 1.0), true));
                true
            }
            "FILL" => {
                let path = network(v.get("network"), true);
                canvas.draw_path(&path, &fill(color(v.get("color")), true));
                true
            }
            "FILL_CONVEX_POLYGON" | "FILL_CONVEX_POLYGON_WITH_SHIMMER" => {
                canvas.draw_path(&polygon(v.get("points"), true), &fill(color(v.get("color")), true));
                true
            }
            "FILL_CONVEX_POLYGON_IGNORING_SKIRT" => {
                canvas.draw_path(&polygon(v.get("points"), true), &fill(color(v.get("color")), false));
                true
            }
            "STROKE_NON_OVERLAPPING_POLYLINE" | "STROKE_POLYLINE_WITH_SHIMMER" => {
                let closed = v.get("isClosed").and_then(Value::num).unwrap_or(0.0) != 0.0;
                let width = v.get("lineWidth").or(v.get("thickness")).and_then(Value::num).unwrap_or(1.0) as f32;
                let mut paint = stroke(color(v.get("color")), width, true);
                paint.set_stroke_join(paint::Join::Miter);
                paint.set_stroke_miter(num(v, "miterLimit", 4.0));
                canvas.draw_path(&polygon(v.get("points"), closed), &paint);
                true
            }
            "FILL_CIRCLE" | "FILL_CIRCLE_IGNORING_SKIRT" | "FILL_CIRCLE_WITH_SHIMMER" => {
                let aa = name != "FILL_CIRCLE_IGNORING_SKIRT";
                canvas.draw_circle(vector(v.get("center")), num(v, "radius", 0.0), &fill(color(v.get("color")), aa));
                true
            }
            "STROKE_CIRCLE" => {
                canvas.draw_circle(vector(v.get("center")), num(v, "radius", 0.0), &stroke(color(v.get("color")), num(v, "thickness", 1.0), true));
                true
            }
            "BATCH_FILL_AND_STROKE_CIRCLES" => {
                let radius = num(v, "radius", 0.0);
                let inside = fill(color(v.get("fillColor")), true);
                let outside = stroke(color(v.get("strokeColor")), num(v, "lineWidth", 1.0), true);
                for center in v.get("centers").map(Value::items).unwrap_or_default() {
                    let center = vector(Some(center));
                    canvas.draw_circle(center, radius, &inside);
                    canvas.draw_circle(center, radius, &outside);
                }
                true
            }
            "FILL_ROTATED_ROUNDED_RECT" => {
                let r = rect(v.get("r"));
                let radius = num(v, "radius", 0.0);
                canvas.rotate(num(v, "angle", 0.0).to_degrees(), Some(Point::new(r.center_x(), r.center_y())));
                canvas.draw_rrect(RRect::new_rect_xy(r, radius, radius), &fill(color(v.get("color")), true));
                true
            }
            "FILL_DIAMOND_IGNORING_SKIRT" | "STROKE_DIAMOND" => {
                let (x, y) = vector(v.get("center"));
                let r = num(v, "radius", 0.0);
                let mut path = PathBuilder::new();
                path.move_to((x, y - r)).line_to((x + r, y)).line_to((x, y + r)).line_to((x - r, y)).close();
                let path = path.detach();
                let paint = if name == "STROKE_DIAMOND" { stroke(color(v.get("color")), num(v, "lineWidth", 1.0), true) } else { fill(color(v.get("color")), false) };
                canvas.draw_path(&path, &paint);
                true
            }
            "STROKE_LINE_WITHOUT_CAPS" => {
                let paint = stroke(color(v.get("color")), num(v, "lineWidth", 1.0), true);
                canvas.draw_line(vector(v.get("start")), vector(v.get("end")), &paint);
                true
            }
            "STROKE_CUBIC" => {
                let mut path = PathBuilder::new();
                path.move_to(vector(v.get("p0"))).cubic_to(vector(v.get("p1")), vector(v.get("p2")), vector(v.get("p3")));
                canvas.draw_path(&path.detach(), &stroke(color(v.get("color")), num(v, "thickness", 1.0), true));
                true
            }
            "FILL_TEXT" => {
                let font = font_of(v, "font");
                let paint = fill(color(v.get("color")), true);
                if let Some(matrix) = v.get("matrix").map(Value::items).and_then(|m| m.first()) {
                    canvas.concat(&affine(Some(matrix)));
                }
                if let Some(font) = font {
                    let (x, y) = vector(v.get("point"));
                    draw_text(canvas, v.get("text").map(Value::str).unwrap_or_default(), (x, y + font.size() * TEXT_DROP), &font, &paint);
                }
                true
            }
            "FILL_TEXT_WITH_BOX" => {
                text_with_box(v, canvas);
                true
            }
            "RENDER_FILL_AND_STROKE_ROUNDED_RECT" => {
                let r = rect(v.get("r"));
                let radius = num(v, "radius", 0.0);
                let angle = num(v, "angleInRadians", 0.0);
                if angle != 0.0 {
                    canvas.rotate(angle.to_degrees(), Some(Point::new(r.center_x(), r.center_y())));
                }
                canvas.draw_rrect(RRect::new_rect_xy(r, radius, radius), &fill(color(v.get("fillColor")), true));
                let thickness = num(v, "thickness", 0.0);
                if thickness > 0.0 {
                    // Inside, center or outside the rectangle
                    let out = match v.get("align").and_then(Value::num).unwrap_or(0.0) as u32 {
                        1 => -thickness / 2.0,
                        2 => thickness / 2.0,
                        _ => 0.0,
                    };
                    let r = r.with_outset((out, out));
                    let radius = (radius + out).max(0.0);
                    canvas.draw_rrect(RRect::new_rect_xy(r, radius, radius), &stroke(color(v.get("strokeColor")), thickness, true));
                }
                true
            }
            "RENDER_DASHED_LINES" => {
                let (lines, (dash, gap)) = dashed_lines(v);
                let effect = PathEffect::dash(&[dash, gap], 0.0);
                for (from, to, color) in lines {
                    let mut paint = stroke(color, num(v, "thickness", 1.0), true);
                    paint.set_path_effect(effect.clone());
                    canvas.draw_line(from, to, &paint);
                }
                true
            }
            "RENDER_SQUIGGLE_LINES" => {
                let points = v.get("points").map(Value::items).unwrap_or_default();
                let size = num(v, "fontSize", 12.0) * num(v, "scale", 1.0).max(1e-3);
                let mut paint = stroke(color(v.get("color")), size * 0.065, true);
                paint.set_stroke_cap(skia_safe::paint::Cap::Round);
                for pair in points.chunks(2) {
                    let [from, to] = pair else { continue };
                    canvas.draw_path(&squiggle(xy(from), xy(to), size), &paint);
                }
                true
            }
            "RENDER_SOLID_LOOP_BLINN_NETWORK" => {
                canvas.concat(&affine(v.get("transform")));
                canvas.draw_path(&network(v.get("network"), true), &fill(color(v.get("color")), true));
                true
            }
            "RENDER_INVERSE_FILL_REGION" => {
                canvas.concat(&affine(v.get("transform")));
                let mut path = PathBuilder::new_path(&network(v.get("network"), true));
                path.set_fill_type(PathFillType::EvenOdd);
                path.add_rect(rect(v.get("viewportBounds")), None, None);
                canvas.draw_path(&path.detach(), &fill(color(v.get("color")), true));
                true
            }
            "RENDER_SHADED_RECTANGLE" => {
                shade(canvas, &Path::rect(rect(v.get("rectangle")), None), v, self.place.size);
                true
            }
            "RENDER_SHADED_REGIONS" => {
                // Only the network's regions it lists
                let only: Option<Vec<usize>> = v.get("regions").map(|r| r.items().iter().filter_map(|i| i.num()).map(|i| i as usize).collect());
                shade(canvas, &network_of(v.get("network"), true, only.as_deref()), v, self.place.size);
                true
            }
            "RENDER_SHADING_NETWORK" => {
                shade(canvas, &network(v.get("vectorNetwork").or(v.get("network")), true), v, self.place.size);
                true
            }
            "RENDER_TLF_CANVAS_HIGHLIGHT_BOX" | "RENDER_CANVAS_GRID_CHILD_HOVER_BOX" => {
                let path = polygon(v.get("offsetPoints"), true);
                canvas.draw_path(&path, &fill(color(v.get("fillColor")), true));
                canvas.draw_path(&path, &stroke(color(v.get("strokeColor")), num(v, "lineWidth", 1.0).max(1.0), true));
                true
            }
            "RENDER_GRADIENT_COLOR_STOP" => {
                gradient_stop(v, canvas);
                true
            }
            "RENDER_HANDLES" => {
                // The others have commands of their own
                let gradient = v.get("handles").map(Value::str) == Some("GRADIENT_AND_PROGRESSIVE_MODE_TRANSFORM");
                if gradient {
                    let to = affine(v.get("transform"));
                    let (from, to) = (to.map_point((0.0, 0.0)), to.map_point((1.0, 0.0)));
                    handle_line(canvas, &Path::line(from, to));
                    handle_dot(canvas, from);
                    handle_dot(canvas, to);
                }
                gradient
            }
            "RENDER_SECTION_NAMES" => {
                let hash = v.get("snapshotHash").and_then(Value::num).map(|h| h as u64).unwrap_or(0);
                let elided = v.get("elided").and_then(Value::num).unwrap_or(0.0) != 0.0;
                if !elided {
                    self.sections = Some((hash, v.clone()));
                }
                if let Some((_, sections)) = self.sections.as_ref().filter(|(kept, _)| !elided || *kept == hash) {
                    section_names(sections, canvas);
                }
                true
            }
            "RENDER_ORIENTED_IMAGE" | "RENDER_ORIENTED_TINTED_IMAGE" | "RENDER_CIRCULAR_IMAGE" => {
                let image = v.get("image").map(Value::str).unwrap_or_default();
                let to = affine(v.get("transform"));
                match image {
                    "ANGULAR_GRADIENT_CENTER_HANDLE" => {
                        handle_dot(canvas, to.map_point((0.5, 0.5)));
                        canvas.restore();
                        return true;
                    }
                    "ANGULAR_GRADIENT_OUTER_HANDLE" => {
                        handle_line(canvas, &Path::oval(Rect::from_wh(1.0, 1.0), None).with_transform(&to));
                        canvas.restore();
                        return true;
                    }
                    _ => {}
                }
                canvas.concat(&to);
                let tint = v.get("tint").map(|tint| color(Some(tint)));
                let opacity = v.get("opacity").and_then(Value::num).unwrap_or(1.0) as f32;
                super::overlay_icons::draw(canvas, image, tint, opacity)
            }
            "RENDER_REGISTERED_IMAGE" => {
                let image = match v.get("imageId") {
                    Some(Value::Uint64(id)) => self.images.get(id),
                    _ => None,
                };
                canvas.concat(&affine(v.get("transform")));
                if let Some(image) = image {
                    draw_image(canvas, image, num(v, "opacity", 1.0));
                }
                image.is_some()
            }
            "RENDER_LAYOUT_GRIDS" => {
                // In device pixels, as edges are rounded to them
                canvas.reset_matrix();
                layout_guides(&self.guides, &self.place, canvas);
                true
            }
            "RENDER_GRID_CELL_OUTLINES" | "RENDER_GRID_DRAG_OVERLAY" => {
                if let Some(cells) = self.grids.get(&grid_id(v)).and_then(|outline| Cells::of(outline, v)) {
                    cells.outline(canvas);
                    if name == "RENDER_GRID_DRAG_OVERLAY" {
                        cells.drag(v, canvas);
                    }
                }
                true
            }
            "RENDER_RASTER_EDIT_MODE_IMAGE" => {
                self.crop(v, state.zoom, canvas);
                true
            }
            _ => false,
        };
        canvas.restore();
        drawn
    }

    /// The whole of an image being cropped, faint, around what's left of it
    /// in the scene. Wanted when it isn't here, or is much smaller than shown
    fn crop(&mut self, v: &Value, zoom: f32, canvas: &Canvas) {
        let Some(Value::Bytes(hash)) = v.get("fullResolutionImageHash") else { return };
        let mut key: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        if let Some(sent) = v.get("colorAdjust") {
            let adjust = Adjust::sent(|name| num(sent, name, 0.0));
            if adjust != Adjust::default() {
                key = format!("{key}#{}", adjust.key());
            }
        }
        // From the image's unit square to the pane
        let Some(to) = v.get("projection") else { return };
        let m = |name: &str| num(to, name, 0.0);
        let to = Matrix::new_all(m("m00"), m("m01"), m("m02"), m("m10"), m("m11"), m("m12"), m("m20"), m("m21"), m("m22"));
        let width = to.map_rect(Rect::from_wh(1.0, 1.0)).0.width() * zoom;
        let kept = self.cropped.take().filter(|kept| kept.key == key);
        let cropped = match kept {
            Some(kept) if width <= kept.width * 1.5 => kept,
            kept => Cropped { key, width, asked: false, image: kept.and_then(|kept| kept.image) },
        };
        if let Some(image) = &cropped.image {
            canvas.concat(&to);
            // Its tint is the same for each channel and alpha, so an opacity
            draw_image(canvas, image, v.get("tintColor").map_or(1.0, |tint| num(tint, "a", 1.0)));
        }
        self.cropped = Some(cropped);
    }
}

struct State {
    zoom: f32,
    offset: (f32, f32),
}

impl State {
    fn matrix(&self) -> Matrix {
        let mut m = Matrix::scale((self.zoom, self.zoom));
        m.pre_translate((-self.offset.0, -self.offset.1));
        m
    }
}

fn num(v: &Value, name: &str, default: f32) -> f32 {
    v.get(name).and_then(Value::num).map_or(default, |n| n as f32)
}

fn xy(v: &Value) -> (f32, f32) {
    (num(v, "x", 0.0), num(v, "y", 0.0))
}

fn vector(v: Option<&Value>) -> (f32, f32) {
    v.map(xy).unwrap_or_default()
}

fn rect(v: Option<&Value>) -> Rect {
    let Some(v) = v else { return Rect::new_empty() };
    Rect::from_xywh(num(v, "x", 0.0), num(v, "y", 0.0), num(v, "w", 0.0), num(v, "h", 0.0))
}

fn affine(v: Option<&Value>) -> Matrix {
    let Some(v) = v else { return Matrix::new_identity() };
    Matrix::new_all(num(v, "m00", 1.0), num(v, "m01", 0.0), num(v, "m02", 0.0), num(v, "m10", 0.0), num(v, "m11", 1.0), num(v, "m12", 0.0), 0.0, 0.0, 1.0)
}

/// A `Color` of floats, or a u32 of bytes R, G, B, A from the low byte up
fn color(v: Option<&Value>) -> Color4f {
    match v {
        Some(v @ Value::Record(_)) => Color4f::new(num(v, "r", 0.0), num(v, "g", 0.0), num(v, "b", 0.0), num(v, "a", 1.0)),
        Some(v) => bytes_color(v.num().unwrap_or(0.0) as u32),
        None => Color4f::new(0.0, 0.0, 0.0, 1.0),
    }
}

/// A layer's name's color in outline mode, over `cleared`, by what it is out of
/// it: that of a component is the one for a light page, and that of another
/// goes by what the canvas is cleared with, not by the page's color
fn name_over_outlines(had: Color4f, cleared: Color4f) -> Color4f {
    let [light, dark] = [0xffff_a8d1, 0xffd6_2e7a].map(bytes_color);
    if [had.r, had.g, had.b, had.a].iter().zip([light.r, light.g, light.b, light.a]).all(|(a, b)| (a - b).abs() < 0.003) {
        dark
    } else if had.a < 0.99 && had.r == had.g && had.g == had.b && (had.r == 0.0 || had.r == 1.0) {
        let bright = cleared.r * 0.299 + cleared.g * 0.587 + cleared.b * 0.114 > 0.5;
        bytes_color(if bright { 0x5b00_0000 } else { 0x7bff_ffff })
    } else {
        had
    }
}

/// Has a command's color as `new` makes it
fn recolor(v: &mut Value, new: impl FnOnce(Color4f) -> Color4f) {
    let Value::Record(fields) = v else { return };
    if let Some((_, had)) = fields.iter_mut().find(|(name, _)| &**name == "color") {
        let Color4f { r, g, b, a } = new(color(Some(had)));
        *had = Value::Record(vec![("r".into(), Value::Float(r)), ("g".into(), Value::Float(g)), ("b".into(), Value::Float(b)), ("a".into(), Value::Float(a))]);
    }
}

fn bytes_color(c: u32) -> Color4f {
    let byte = |shift: u32| ((c >> shift) & 0xff) as f32 / 255.0;
    Color4f::new(byte(0), byte(8), byte(16), byte(24))
}

/// The lines of a `RENDER_DASHED_LINES`, each from where to where and its
/// color, and how long the dashes and what's between them are. The colors are
/// times their alpha, as no other command's are
fn dashed_lines(v: &Value) -> (Vec<(Point, Point, Color4f)>, (f32, f32)) {
    let points = v.get("points").map(Value::items).unwrap_or_default();
    let lines = points.chunks_exact(2).map(|pair| {
        let Color4f { r, g, b, a } = color(pair[0].get("color"));
        let whole = |channel: f32| if a > 0.0 { (channel / a).min(1.0) } else { 0.0 };
        (Point::from(xy(&pair[0])), Point::from(xy(&pair[1])), Color4f::new(whole(r), whole(g), whole(b), a))
    });
    (lines.collect(), (num(v, "dash", 4.0), num(v, "gap", 4.0)))
}

/// Whether command `name` is packed as it is in `version` of the commands,
/// though the schema may still have a Kiwi message for it
fn packed(name: &str, version: u32) -> bool {
    match name {
        "BATCH_FILL_AND_STROKE_CIRCLES" => version >= 5,
        "BATCH_STROKES" | "BATCH_STROKE_CUBICS" => true,
        _ => false,
    }
}

fn fill(color: Color4f, aa: bool) -> Paint {
    let mut paint = Paint::new(color, None);
    paint.set_anti_alias(aa);
    paint
}

fn stroke(color: Color4f, width: f32, aa: bool) -> Paint {
    let mut paint = fill(color, aa);
    paint.set_style(paint::Style::Stroke);
    paint.set_stroke_width(width);
    paint
}

fn polygon(points: Option<&Value>, close: bool) -> Path {
    let points = points.map(Value::items).unwrap_or_default();
    let mut path = PathBuilder::new();
    for (i, point) in points.iter().enumerate() {
        if i == 0 {
            path.move_to(xy(point));
        } else {
            path.line_to(xy(point));
        }
    }
    if close && points.len() > 2 {
        path.close();
    }
    path.detach()
}

/// A vector network as a path: its regions' loops, closed, and to stroke,
/// or for one without regions, the rest of its segments
fn network(v: Option<&Value>, filled: bool) -> Path {
    network_of(v, filled, None)
}

/// A vector network as a path, with only the regions of indices `only`
/// when it's given
fn network_of(v: Option<&Value>, filled: bool, only: Option<&[usize]>) -> Path {
    let mut path = PathBuilder::new();
    let Some(v) = v else { return path.detach() };
    let vertices: Vec<Point> = v.get("vertices").map(Value::items).unwrap_or_default().iter().map(|vertex| fields(vertex).first().map(|p| xy(p).into()).unwrap_or_default()).collect();
    // Each segment: its start and end, a handle each of the tangent and the
    // vertex's index
    let segments: Vec<(usize, Point, usize, Point)> = v
        .get("segments")
        .map(Value::items)
        .unwrap_or_default()
        .iter()
        .map(|segment| {
            let parts = fields(segment);
            let handle = |i: usize| {
                let h = parts.get(i).map(|h| fields(h)).unwrap_or_default();
                let tangent: Point = h.first().map(|t| xy(t).into()).unwrap_or_default();
                let index = h.get(1).and_then(|i| i.num()).unwrap_or(0.0) as usize;
                (index, tangent)
            };
            let ((a, ta), (b, tb)) = (handle(0), handle(1));
            (a, ta, b, tb)
        })
        .collect();
    let at = |i: usize| vertices.get(i).copied().unwrap_or_default();
    // Adds a run of segments, each from where the last ended, as they may
    // run either way along it
    let run = |path: &mut PathBuilder, segments: &[(usize, Point, usize, Point)]| {
        let mut last = None;
        for (i, &(a, ta, b, tb)) in segments.iter().enumerate() {
            let forward = match (last, segments.get(i + 1)) {
                (Some(last), _) if a == last || b == last => a == last,
                (_, Some(next)) => b == next.0 || b == next.2 || !(a == next.0 || a == next.2),
                _ => true,
            };
            let (a, ta, b, tb) = if forward { (a, ta, b, tb) } else { (b, tb, a, ta) };
            if last != Some(a) {
                path.move_to(at(a));
            }
            if ta == Point::default() && tb == Point::default() {
                path.line_to(at(b));
            } else {
                path.cubic_to(at(a) + ta, at(b) + tb, at(b));
            }
            last = Some(b);
        }
    };
    let regions = v.get("regions").map(Value::items).unwrap_or_default();
    let mut around = vec![false; segments.len()];
    for (i, region) in regions.iter().enumerate() {
        if only.is_some_and(|only| !only.contains(&i)) {
            continue;
        }
        if region.get("windingRule").and_then(Value::num) == Some(1.0) {
            path.set_fill_type(PathFillType::EvenOdd);
        }
        for lp in region.get("loops").map(Value::items).unwrap_or_default() {
            let indices = lp.get("segments").map(Value::items).unwrap_or_default().iter().filter_map(|i| i.num()).map(|i| i as usize);
            let of_loop: Vec<_> = indices.filter(|&i| i < segments.len()).inspect(|&i| around[i] = true).map(|i| segments[i]).collect();
            if !of_loop.is_empty() {
                run(&mut path, &of_loop);
                path.close();
            }
        }
    }
    // What's around no region is only stroked, unless there are none, as
    // some networks to fill come without
    if only.is_none() && (!filled || regions.is_empty()) {
        let loose: Vec<_> = segments.iter().zip(around).filter(|(_, around)| !around).map(|(s, _)| *s).collect();
        run(&mut path, &loose);
        if filled && !loose.is_empty() {
            path.close();
        }
    }
    path.detach()
}

/// The values of a record, in wire order
fn fields(v: &Value) -> Vec<&Value> {
    match v {
        Value::Record(fields) => fields.iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    }
}

/// The wave under a misspelled word in text of `size`, from a trough on,
/// with room at both ends for how thick it is
fn squiggle(from: (f32, f32), to: (f32, f32), size: f32) -> Path {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = (dx * dx + dy * dy).sqrt();
    let mut path = PathBuilder::new();
    let inset = size * 0.0325;
    let span = length - inset * 2.0;
    if !(span > 0.0 && span.is_finite() && size > 0.0) {
        return path.detach();
    }
    let (ux, uy) = (dx / length, dy / length);
    let (wave, height) = (size * 0.326, size * 0.0455);
    // A few thousand waves at most
    let steps = (span / wave * 12.0).ceil().clamp(1.0, 49152.0) as u32;
    for step in 0..=steps {
        let t = span * step as f32 / steps as f32;
        let side = height * (t / wave * std::f32::consts::TAU).cos();
        let at = (from.0 + ux * (inset + t) - uy * side, from.1 + uy * (inset + t) + ux * side);
        if step == 0 {
            path.move_to(at);
        } else {
            path.line_to(at);
        }
    }
    path.detach()
}

/// How far a handle's shadow reaches, and how dark it is that far
const HANDLE_SHADOW: [(f32, f32); 3] = [(2.4, 0.03), (1.6, 0.05), (0.8, 0.07)];

/// The line of a gradient's handles, white with a soft shadow
fn handle_line(canvas: &Canvas, path: &Path) {
    for (reach, dark) in HANDLE_SHADOW {
        canvas.draw_path(path, &stroke(Color4f::new(0.0, 0.0, 0.0, dark), 1.0 + reach * 2.0, true));
    }
    canvas.draw_path(path, &stroke(Color4f::new(1.0, 1.0, 1.0, 1.0), 1.0, true));
}

fn handle_dot(canvas: &Canvas, at: impl Into<Point>) {
    let at = at.into();
    for (reach, dark) in HANDLE_SHADOW {
        canvas.draw_circle((at.x, at.y + 0.5), 4.0 + reach, &fill(Color4f::new(0.0, 0.0, 0.0, dark), true));
    }
    canvas.draw_circle(at, 4.0, &fill(Color4f::new(1.0, 1.0, 1.0, 1.0), true));
}

/// A gradient's stop: its color in a square beside where it is, off along
/// the normal, pointing at it
fn gradient_stop(v: &Value, canvas: &Canvas) {
    let Some(result) = v.get("result") else { return };
    let (x, y) = vector(result.get("location"));
    let (nx, ny) = vector(result.get("normal"));
    let selected = v.get("image").map(Value::str) == Some("SELECTED");
    let border = if selected { Color4f::new(0.094, 0.627, 0.984, 1.0) } else { Color4f::new(0.816, 0.816, 0.816, 1.0) };
    canvas.translate((x, y));
    // So the normal's up
    canvas.rotate(nx.atan2(-ny).to_degrees(), None);
    let square = |half: f32| Rect::from_ltrb(-half, -17.5 - half, half, -17.5 + half);
    let mut outline = PathBuilder::new();
    outline.add_rect(square(12.0), None, None);
    outline.move_to((-3.4, -6.0)).line_to((-0.9, -3.2)).quad_to((0.0, -2.3), (0.9, -3.2)).line_to((3.4, -6.0)).close();
    canvas.draw_path(&outline.detach(), &fill(border, true));
    canvas.draw_rect(square(10.0), &fill(Color4f::new(1.0, 1.0, 1.0, 1.0), true));
    canvas.draw_rect(square(9.0), &fill(color(v.get("color")), true));
}

/// Width of the lines regions are shaded with
const SHADING: f32 = 1.5;

/// Diagonal lines over `path`, once the command's transform has taken it
/// where it's shown. However much that scales it, the lines are as they are,
/// half `spacing` apart from where its origin goes
fn shade(canvas: &Canvas, path: &Path, v: &Value, shown: (f64, f64)) {
    let transform = affine(v.get("transform"));
    let path = path.with_transform(&transform);
    let (origin, mut bounds) = (transform.map_origin(), *path.bounds());
    // Zoomed far into, most of it's out of view, and lines enough for all of
    // it would be further apart than Figma's. The view and one more each way,
    // as it may move before the next frame's read
    let (w, h) = (shown.0 as f32, shown.1 as f32);
    if w > 0.0 && h > 0.0 && !bounds.intersect(Rect::from_xywh(-w, -h, w * 3.0, h * 3.0)) {
        return;
    }
    let size = bounds.width() + bounds.height();
    if !(size > 0.0 && size.is_finite()) {
        return;
    }
    // Up to the right, with x + y the same all along each, or down to the
    // right, with x - y
    let side = if num(v, "flipDirection", 0.0) != 0.0 { -1.0 } else { 1.0 };
    // From one to the next along x, a few thousand of them at most
    let step = (num(v, "spacing", 10.0) / std::f32::consts::SQRT_2).max(0.5).max(size / 4096.0);
    let ends = [(bounds.top - origin.y) * side, (bounds.bottom - origin.y) * side];
    let from = bounds.left - origin.x + ends[0].min(ends[1]) - SHADING;
    let to = bounds.right - origin.x + ends[0].max(ends[1]) + SHADING;
    canvas.save();
    canvas.clip_path(&path, None, true);
    // Figma's renderer applies its alpha twice
    let mut shown = color(v.get("color"));
    shown.a *= shown.a;
    let paint = stroke(shown, SHADING, true);
    for i in (from / step).floor() as i32..=(to / step).ceil() as i32 {
        let x = |y: f32| origin.x + i as f32 * step - (y - origin.y) * side;
        canvas.draw_line((x(bounds.top), bounds.top), (x(bounds.bottom), bounds.bottom), &paint);
    }
    canvas.restore();
}

/// `image` over the unit square
fn draw_image(canvas: &Canvas, image: &Image, opacity: f32) {
    let paint = fill(Color4f::new(0.0, 0.0, 0.0, opacity), true);
    canvas.draw_image_rect_with_sampling_options(image, None, Rect::from_wh(1.0, 1.0), SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear), &paint);
}

/// The id of the grid a command is of
fn grid_id(v: &Value) -> (u32, u32) {
    let part = |name: &str| v.get("gridId").and_then(|id| id.get(name)).and_then(Value::num).unwrap_or(0.0) as u32;
    (part("sessionID"), part("localID"))
}

/// The cells of a grid, by row
struct Cells<'a> {
    rows: Vec<Vec<Rect>>,
    /// From the grid to the pane
    to: Matrix,
    outline: &'a Value,
}

impl<'a> Cells<'a> {
    fn of(outline: &'a Value, v: &Value) -> Option<Self> {
        let cells = |row: &Value| row.get("cells").map(Value::items).unwrap_or_default().iter().map(|cell| rect(Some(cell))).collect();
        let rows = outline.get("cellRects")?.items().iter().map(cells).collect();
        let to = Matrix::concat(&affine(v.get("canvasSpaceToViewportSpace")), &affine(outline.get("gridAbsoluteTransform")));
        Some(Cells { rows, to, outline })
    }

    fn shown(&self, r: &Rect) -> Path {
        Path::rect(*r, None).with_transform(&self.to)
    }

    fn outline(&self, canvas: &Canvas) {
        let paint = stroke(color(self.outline.get("cellOutlineColor")), 1.0, true);
        for cell in self.rows.iter().flatten() {
            canvas.draw_path(&self.shown(cell), &paint);
        }
    }

    /// Where what's dragged over the grid would go: the cells it'd take, a
    /// line before each that's taken already, and one along the bottom for
    /// what would go in new rows
    fn drag(&self, v: &Value, canvas: &Canvas) {
        let cell = |v: Option<&Value>, row: &str, column: &str| v.map_or((0, 0), |v| (num(v, row, 0.0) as i32, num(v, column, 0.0) as i32));
        let items = |name: &str| v.get(name).map(Value::items).unwrap_or_default();
        let taken: Vec<_> = items("occupiedCellsNotInDragged").iter().map(|v| cell(Some(v), "row", "column")).collect();
        let (mouse, corner) = (cell(v.get("mouseGridCoordinate"), "row", "column"), cell(v.get("topLeftSelectedCoordinate"), "row", "column"));
        let columns = self.rows.first().map_or(0, Vec::len) as i32;
        if columns == 0 {
            return;
        }
        let would_take = fill(color(self.outline.get("cellSelectionColor")), true);
        let insertion = stroke(color(self.outline.get("insertionLineColor")), 2.0, true);
        let line = |from: (f32, f32), to: (f32, f32)| {
            canvas.draw_line(self.to.map_point(from), self.to.map_point(to), &insertion);
        };
        let mut new_rows = false;
        for (i, anchor) in items("draggedItemAnchors").iter().enumerate() {
            let (row, column) = cell(Some(anchor), "rowAnchor", "columnAnchor");
            let (down, across) = cell(Some(anchor), "rowSpan", "columnSpan");
            // Set out from each other as they are in the grid, or, as they
            // come from outside of it, one after another
            let (row, column) = match row >= 0 && column >= 0 {
                true => (mouse.0 + row - corner.0, mouse.1 + column - corner.1),
                false => (mouse.0 + (mouse.1 + i as i32) / columns, (mouse.1 + i as i32) % columns),
            };
            let (down, across) = (down.clamp(1, 1000), across.clamp(1, 1000));
            for (row, column) in (row..row + down).flat_map(|row| (column..column + across).map(move |column| (row, column))) {
                let Ok(at) = usize::try_from(row) else { continue };
                let Some(cells) = self.rows.get(at) else {
                    new_rows = true;
                    continue;
                };
                let Some((column, r)) = usize::try_from(column).ok().and_then(|column| Some((column, cells.get(column)?))) else { continue };
                if taken.contains(&(row, column as i32)) {
                    // In the middle of the gap before it
                    let x = if column > 0 { (cells[column - 1].right + r.left) / 2.0 } else { r.left };
                    line((x, r.top), (x, r.bottom));
                } else {
                    canvas.draw_path(&self.shown(r), &would_take);
                }
            }
        }
        if new_rows {
            let (width, height) = vector(self.outline.get("size"));
            line((0.0, height), (width, height));
        }
    }
}

/// Where the bands of `grid`, columns or rows, start along a side `length`
/// long, and how wide they are
fn bands(grid: &Grid, length: f64) -> impl Iterator<Item = (f64, f64)> {
    let (gap, offset) = (grid.gutter, grid.offset);
    // As many as there's room for where it's not set
    let fit = || ((length - offset) / (grid.size + gap).max(0.01)).ceil();
    let count = grid.count.unwrap_or_else(fit).clamp(0.0, 4096.0);
    let size = match grid.align {
        Align::Stretch => (length - 2.0 * offset - (count - 1.0) * gap) / count.max(1.0),
        _ => grid.size,
    };
    let whole = count * size + (count - 1.0) * gap;
    let start = match grid.align {
        Align::Min | Align::Stretch => offset,
        Align::Max => length - offset - whole,
        Align::Center => (length - whole) / 2.0,
    };
    (0..count as u32).map(move |i| (start + i as f64 * (size + gap), size))
}

/// Layout guides: rectangles with their edges rounded to whole pixels, all
/// drawn at once
fn layout_guides(guides: &[Guides], place: &Place, canvas: &Canvas) {
    let (mut points, mut colors) = (Vec::new(), Vec::new());
    for shown in guides {
        let [left, top, width, height] = shown.frame;
        let [clip_left, clip_top, clip_width, clip_height] = shown.clip;
        let x = |v: f64| (v * place.scale + place.origin.0).round();
        let y = |v: f64| (v * place.scale + place.origin.1).round();
        // What's in view of the frame, in pixels
        let (l, r) = (x(left.max(clip_left)).max(0.0), x((left + width).min(clip_left + clip_width)).min(place.size.0));
        let (t, b) = (y(top.max(clip_top)).max(0.0), y((top + height).min(clip_top + clip_height)).min(place.size.1));
        if !(r > l && b > t) {
            continue;
        }
        for grid in &shown.grids {
            let [red, green, blue, alpha] = grid.color;
            let color = Color4f::new(red, green, blue, alpha).to_color();
            let mut add = |l: f64, t: f64, r: f64, b: f64| {
                if r > l && b > t {
                    let [l, t, r, b] = [l, t, r, b].map(|v| v as f32);
                    points.extend([(l, t), (r, t), (r, b), (l, t), (r, b), (l, b)].map(Point::from));
                    colors.extend([color; 6]);
                }
            };
            if grid.kind != Kind::Rows {
                for (from, to) in edges(grid, width, (left * place.scale + place.origin.0, place.scale, place.dpr), (l, r)) {
                    add(from, t, to, b);
                }
            }
            if grid.kind != Kind::Columns {
                for (from, to) in edges(grid, height, (top * place.scale + place.origin.1, place.scale, place.dpr), (t, b)) {
                    add(l, from, r, to);
                }
            }
        }
    }
    if !points.is_empty() {
        let vertices = Vertices::new_copy(VertexMode::Triangles, &points, &vec![Point::default(); points.len()], &colors, None);
        canvas.draw_vertices(&vertices, BlendMode::Dst, &Paint::default());
    }
}

/// The edges in pixels of what `grid` draws across a side `length` long,
/// within `view`, with where the side starts in pixels, the pixels a unit,
/// and a CSS pixel
fn edges(grid: &Grid, length: f64, (start, scale, dpr): (f64, f64, f64), view: (f64, f64)) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut add = |from: f64, to: f64| {
        let (from, to) = ((start + from).round().max(view.0), (start + to).round().min(view.1));
        if to > from {
            out.push((from, to));
        }
    };
    // Figma rounds where each is in the frame to whole units too
    if grid.kind != Kind::Grid {
        for (at, size) in bands(grid, length) {
            add(at.round() * scale, (at + size).round() * scale);
        }
        return out;
    }
    // Lines a CSS pixel wide, only those in view
    let step = grid.size * scale;
    if step < 0.25 || !step.is_finite() {
        return out;
    }
    let first = ((view.0 - start - dpr - scale) / step).floor().max(0.0);
    let last = ((view.1 - start + scale) / step).ceil().min((length / grid.size).floor());
    let mut i = first;
    while i <= last {
        let at = (i * grid.size).round() * scale;
        add(at, at + dpr);
        i += 1.0;
    }
    out
}

/// How far a text's baseline is below its top, and how high it is, of its
/// size, as Figma's renderer places its interface's font
const TEXT_DROP: f32 = 0.836;
const TEXT_HEIGHT: f32 = 1.0855;

/// Text with a rounded box behind it, as Figma's size labels: the text is
/// placed at `point` by `alignX` and `alignY`, and its box hugs it, padded,
/// with more room above it than below
fn text_with_box(v: &Value, canvas: &Canvas) {
    let Some(font) = font_of(v, "font") else { return };
    let text = v.get("text").map(Value::str).unwrap_or_default();
    let (x, y) = vector(v.get("point"));
    let (width, _) = font.measure_str(text, None);
    let height = font.size() * TEXT_HEIGHT;
    let (px, py) = vector(v.get("padding"));
    let px = if px > 0.0 { px } else { 4.0 };
    let bw = width + px * 2.0;
    // By its text, unless it says by its box
    let out = if v.get("textBoxAlignTo").and_then(Value::num).unwrap_or(0.0) == 0.0 { px } else { 0.0 };
    let left = match v.get("alignX").and_then(Value::num).unwrap_or(0.0) as u32 {
        1 => x - bw / 2.0,
        2 => x - bw + out,
        _ => x - out,
    };
    let top = match v.get("alignY").and_then(Value::num).unwrap_or(0.0) as u32 {
        1 => y - height / 2.0,
        2 => y - height,
        _ => y,
    };
    let angle = num(v, "angleInRadians", 0.0);
    if angle != 0.0 {
        canvas.rotate(angle.to_degrees(), Some(Point::new(x, y)));
    }
    let r = Rect::from_ltrb(left, top - font.size() * 0.352 - py, left + bw, top + height + font.size() * 0.123 + py);
    let radius = num(v, "borderRadius", 2.0);
    canvas.draw_rrect(RRect::new_rect_xy(r, radius, radius), &fill(color(v.get("bkColor")), true));
    draw_text(canvas, text, (left + px, top + font.size() * TEXT_DROP), &font, &fill(color(v.get("color")), true));
}

/// Figma's section name pills, a level at a time
fn section_names(v: &Value, canvas: &Canvas) {
    for level in v.get("levels").map(Value::items).unwrap_or_default() {
        for s in level.get("sections").map(Value::items).unwrap_or_default() {
            let alpha = num(s, "alpha", 255.0) / 255.0;
            let with = |c: Color4f| Color4f::new(c.r, c.g, c.b, c.a * alpha);
            let pill = rect(s.get("pillRect"));
            let radius = num(s, "cornerRadius", 0.0);
            canvas.draw_rrect(RRect::new_rect_xy(pill, radius, radius), &fill(with(color(s.get("pillBackgroundColor"))), true));
            let border = num(s, "borderThickness", 0.0);
            if border > 0.0 {
                canvas.draw_rrect(RRect::new_rect_xy(pill, radius, radius), &stroke(with(color(s.get("pillBorderColor"))), border, true));
            }
            let font = font_named(
                s.get("fontName").map(Value::str).unwrap_or("Inter"),
                num(s, "fontPixelSize", 11.0),
                num(s, "fontAttributes", 0.0) as u32,
            );
            let Some(font) = font else { continue };
            // Figma's renderer draws the name with its capitals centered in
            // the pill, a little above `textOrigin`'s baseline
            let cap = font.metrics().1.cap_height;
            let centered = |origin: Option<&Value>, within: Rect| {
                let (x, y) = vector(origin);
                (x, if cap > 0.0 && !within.is_empty() { within.center_y() + cap / 2.0 } else { y })
            };
            let lift = centered(s.get("textOrigin"), pill).1 - vector(s.get("textOrigin")).1;
            let text_paint = fill(with(color(s.get("textColor"))), true);
            let runs = s.get("highlightNormalTextRuns").map(Value::items).unwrap_or_default();
            if num(s, "useSearchHighlights", 0.0) != 0.0 && !runs.is_empty() {
                for h in s.get("highlightRects").map(Value::items).unwrap_or_default() {
                    let r = num(h, "cornerRadius", 0.0);
                    canvas.draw_rrect(RRect::new_rect_xy(rect(h.get("rect")), r, r), &fill(with(color(h.get("fill"))), true));
                }
                for run in runs.iter().chain(s.get("highlightMatchedTextRuns").map(Value::items).unwrap_or_default()) {
                    let (x, y) = vector(run.get("origin"));
                    draw_text(canvas, run.get("text").map(Value::str).unwrap_or_default(), (x, y + lift), &font, &fill(with(color(run.get("color"))), true));
                }
            } else {
                draw_text(canvas, s.get("text").map(Value::str).unwrap_or_default(), centered(s.get("textOrigin"), pill), &font, &text_paint);
            }
            if num(s, "renderStatus", 0.0) != 0.0 {
                let r = rect(s.get("statusPillRect"));
                let text = with(color(s.get("statusTextColor")));
                canvas.draw_rrect(RRect::new_rect_xy(r, radius, radius), &fill(with(color(s.get("statusPillBackgroundColor"))), true));
                if border > 0.0 {
                    canvas.draw_rrect(RRect::new_rect_xy(r, radius, radius), &stroke(with(color(s.get("statusPillBorderColor"))), border, true));
                }
                if num(s, "hasStatusIconBg", 0.0) != 0.0 {
                    canvas.draw_rrect(RRect::new_rect_xy(rect(s.get("statusIconBgRect")), 2.0, 2.0), &fill(with(color(s.get("statusIconBgColor"))), true));
                }
                let icon = |name: &str, at: &str, color: Color4f| {
                    let Some(at) = s.get(at) else { return };
                    canvas.save();
                    canvas.translate(xy(at));
                    canvas.scale((16.0, 16.0));
                    super::overlay_icons::draw(canvas, name, Some(color), 1.0);
                    canvas.restore();
                };
                icon(s.get("statusIconLeft").map(Value::str).unwrap_or_default(), "statusIconOriginLeft", with(color(s.get("statusIconColor"))));
                draw_text(canvas, s.get("statusText").map(Value::str).unwrap_or_default(), centered(s.get("statusTextOrigin"), r), &font, &fill(text, true));
                icon("STATUS_PILL_CHEVRON", "statusIconOriginRight", text);
            }
        }
    }
}

// ---------------------------------------------------------------- fonts

/// Figma's interface fonts, as its render worker loads them (`fonts` of the
/// worker's `init`): Inter, a variable font
static FONTS: LazyLock<Mutex<HashMap<String, Faces>>> = LazyLock::new(Default::default);

struct Faces {
    /// The length and hash of the file it's from
    file: (usize, u64),
    base: skia_safe::Typeface,
    by_weight: HashMap<u32, skia_safe::Typeface>,
}

/// Takes a font file, WOFF2 or not, for `family`. Each tab opened hands over the
/// same one, and Skia's caches keep every typeface text was drawn with, its
/// whole file too, so the one there is stays
pub fn add_font(family: &str, bytes: &[u8]) -> Result<(), String> {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hasher::write(&mut hasher, bytes);
    let file = (bytes.len(), std::hash::Hasher::finish(&hasher));
    if FONTS.lock().unwrap().get(family).is_some_and(|faces| faces.file == file) {
        return Ok(());
    }
    let bytes = if bytes.starts_with(b"wOF2") { wuff::decompress_woff2(bytes).map_err(|error| format!("{error:?}"))? } else { bytes.to_vec() };
    let typeface = FontMgr::new().new_from_data(skia_safe::Data::new_copy(&bytes), None).ok_or("not a font")?;
    FONTS.lock().unwrap().insert(family.to_string(), Faces { file, base: typeface, by_weight: HashMap::default() });
    Ok(())
}

/// Tests: has `text` drawn in each weight of `family` there is
#[cfg(test)]
pub fn draw_in(family: &str, text: &str) {
    for attributes in [0, 1, 4] {
        outlines(text, &font_named(family, 11.0, attributes).expect("the font's there"));
    }
}

/// Figma's text attributes: bold, italic, medium
fn weight(attributes: u32) -> u32 {
    if attributes & 4 != 0 {
        500
    } else if attributes & 1 != 0 {
        700
    } else {
        400
    }
}

fn font_named(family: &str, size: f32, attributes: u32) -> Option<Font> {
    let weight = weight(attributes);
    let mut fonts = FONTS.lock().unwrap();
    let faces = fonts.get_mut(family).or(None)?;
    let typeface = match faces.by_weight.get(&weight) {
        Some(typeface) => typeface.clone(),
        None => {
            let coordinates = [Coordinate { axis: FourByteTag::from_chars('w', 'g', 'h', 't'), value: weight as f32 }];
            let arguments = FontArguments::new().set_variation_design_position(VariationPosition { coordinates: &coordinates });
            let typeface = faces.base.clone_with_arguments(&arguments).unwrap_or_else(|| faces.base.clone());
            faces.by_weight.insert(weight, typeface.clone());
            typeface
        }
    };
    drop(fonts);
    let mut font = Font::from_typeface(typeface, size);
    font.set_edging(skia_safe::font::Edging::AntiAlias);
    font.set_subpixel(true);
    font.set_hinting(FontHinting::None);
    if attributes & 2 != 0 {
        font.set_skew_x(-0.2);
    }
    Some(font)
}

/// Text as its glyphs' outlines, filled. Skia's glyph masks add contrast to
/// small text, so light text on dark comes out bolder and brighter than
/// Figma's renderer draws it
fn draw_text(canvas: &Canvas, text: &str, origin: impl Into<Point>, font: &Font, paint: &Paint) {
    let path = outlines(text, font);
    canvas.save();
    canvas.translate(origin.into());
    canvas.draw_path(&path, paint);
    canvas.restore();
}

/// `text`'s outlines from its origin, the same path each time it's drawn, as
/// Skia keeps the mask it makes of a path only for that same one, and made
/// every label's again on the CPU each frame of a pan
fn outlines(text: &str, font: &Font) -> Path {
    type Key = (String, u32, u32, u32);
    /// Those drawn, and when each last was, counting the texts drawn
    static DRAWN: LazyLock<Mutex<(HashMap<Key, (Path, u64)>, u64)>> = LazyLock::new(Default::default);
    let key = (text.to_string(), font.typeface().unique_id(), font.size().to_bits(), font.skew_x().to_bits());
    let mut drawn = DRAWN.lock().unwrap();
    let (paths, now) = &mut *drawn;
    *now += 1;
    if let Some((path, used)) = paths.get_mut(&key) {
        *used = *now;
        return path.clone();
    }
    let glyphs = font.str_to_glyphs_vec(text);
    let mut at = vec![Point::default(); glyphs.len()];
    font.get_pos(&glyphs, &mut at, None);
    let mut path = PathBuilder::new();
    for (glyph, at) in glyphs.iter().zip(at) {
        if let Some(outline) = font.get_path(*glyph) {
            path.add_path_with_offset(&outline, at, None);
        }
    }
    let path = path.detach();
    // A zoom draws each at another size every frame
    if paths.len() >= TEXTS_KEPT {
        let since = *now - TEXTS_KEPT as u64 / 2;
        paths.retain(|_, (_, used)| *used > since);
    }
    paths.insert(key, (path.clone(), *now));
    path
}

/// Texts' outlines kept
const TEXTS_KEPT: usize = 512;

fn font_of(v: &Value, field: &str) -> Option<Font> {
    let family = v.get(field).map(Value::str).filter(|f| !f.is_empty()).unwrap_or("Inter");
    font_named(family, num(v, "fontPixelSize", 11.0), num(v, "fontAttributes", 0.0) as u32).or_else(|| font_named("Inter", num(v, "fontPixelSize", 11.0), num(v, "fontAttributes", 0.0) as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLUSH: u8 = 38;
    const CIRCLES: u8 = 0;
    const CUBICS: u8 = 50;
    const STROKES: u8 = 51;
    /// Opaque black, as a varint
    const BLACK: [u8; 5] = [0x80, 0x80, 0x80, 0xf8, 0x0f];

    /// A frame of `commands`, each its type and the bytes after
    fn frame(version: u8, bounds: &[u8], images: &[(u8, &[u8])], commands: &[Vec<u8>]) -> Vec<u8> {
        let (count, registered) = (commands.len() as u8, images.len() as u8);
        let mut out = vec![version, 0, count, registered, !bounds.is_empty() as u8];
        out.extend(bounds);
        out.extend([2, registered]);
        for (id, bytes) in images {
            out.extend([*id, bytes.len() as u8]);
            out.extend(*bytes);
        }
        out.extend([3, count]);
        out.extend(commands.iter().flatten());
        out
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A line and a cubic from x `at`, kept from the last frame or whole
    fn strokes(version: u8, kept: bool, at: f32) -> Vec<u8> {
        let mut out = vec![STROKES];
        if version >= 7 {
            out.push(kept as u8);
        }
        out.extend(BLACK);
        out.extend(floats(&[2.0]));
        if !kept {
            out.extend([2, 6, 2, 4]);
            out.extend(floats(&[at, 10.0, at + 50.0, 10.0, at, 30.0, at + 10.0, 40.0, at + 40.0, 40.0, at + 50.0, 30.0]));
        }
        out
    }

    /// Where a frame's drawn, from the pictures each of its commands made
    fn drawn(decoder: &mut Decoder, bytes: &[u8]) -> Result<Vec<Rect>, String> {
        let mut items = Vec::new();
        decoder.draw(bytes, &mut items)?;
        Ok(items.iter().map(|item| item.picture.cull_rect()).collect())
    }

    #[test]
    fn reads_each_version_of_the_header() {
        let mut decoder = Decoder::new().unwrap();
        let flush = vec![vec![FLUSH, 0]];
        for version in [3, 4, 6, 7, 8] {
            assert_eq!(drawn(&mut decoder, &frame(version, &[], &[], &flush)), Ok(vec![]));
        }
        // A rectangle of Kiwi floats, 0, 0, 1554 by 1122, and an image
        let bounds = [0, 0, 0x89, 0, 0x80, 0x84, 0x89, 0, 0x80, 0x18];
        assert_eq!(drawn(&mut decoder, &frame(7, &bounds, &[(5, &[1, 2, 3])], &flush)), Ok(vec![]));
        let mut wrong = frame(7, &[], &[], &flush);
        wrong[5] = 9;
        assert!(drawn(&mut decoder, &wrong).is_err());
    }

    #[test]
    fn draws_packed_commands() {
        let mut decoder = Decoder::new().unwrap();
        let mut circles = vec![CIRCLES, 2];
        circles.extend(floats(&[4.0]));
        circles.extend(BLACK);
        circles.extend(floats(&[2.0]));
        circles.extend(BLACK);
        circles.extend(floats(&[100.0, 100.0, 200.0, 100.0]));
        let mut cubics = vec![CUBICS];
        cubics.extend(BLACK);
        cubics.extend(floats(&[2.0]));
        cubics.push(4);
        cubics.extend(floats(&[300.0, 10.0, 310.0, 10.0, 320.0, 10.0, 330.0, 10.0]));
        let rects = drawn(&mut decoder, &frame(6, &[], &[], &[circles, cubics, strokes(6, false, 400.0)])).unwrap();
        let within = |r: &Rect, l: f32, t: f32, right: f32, b: f32| r.left >= l - 6.0 && r.top >= t - 6.0 && r.right <= right + 6.0 && r.bottom <= b + 6.0 && r.width() > (right - l) * 0.8;
        assert_eq!(rects.len(), 3);
        assert!(within(&rects[0], 95.0, 95.0, 205.0, 105.0), "{:?}", rects[0]);
        assert!(within(&rects[1], 300.0, 10.0, 330.0, 10.0), "{:?}", rects[1]);
        assert!(within(&rects[2], 400.0, 10.0, 450.0, 40.0), "{:?}", rects[2]);
    }

    #[test]
    fn keeps_strokes_between_frames() {
        let mut decoder = Decoder::new().unwrap();
        let first = frame(7, &[], &[], &[strokes(7, false, 0.0), strokes(7, false, 500.0)]);
        let whole = drawn(&mut decoder, &first).unwrap();
        // Kept by their place, from frame to frame
        let same = frame(7, &[], &[], &[strokes(7, true, 0.0), strokes(7, true, 0.0)]);
        assert_eq!(drawn(&mut decoder, &same).as_ref(), Ok(&whole));
        assert_eq!(drawn(&mut decoder, &same).as_ref(), Ok(&whole));
        // One sent ahead of one missing leaves what's kept as it was
        decoder.decode(&first, Place::default(), None);
        decoder.decode_ahead(&frame(7, &[], &[], &[strokes(7, false, 900.0)]), Place::default(), None);
        assert_eq!(drawn(&mut decoder, &same).as_ref(), Ok(&whole));
        // Ones never sent here are left out, not read wrong
        let mut fresh = Decoder::new().unwrap();
        assert_eq!(drawn(&mut fresh, &same), Ok(vec![]));
    }

    #[test]
    fn unreadable_frames_hand_the_tab_back() {
        let mut decoder = Decoder::new().unwrap();
        let good = frame(7, &[], &[], &[strokes(7, false, 0.0)]);
        for i in 0..LOST as u8 + 2 {
            assert!(!decoder.lost());
            decoder.decode(&[7, 1, i], Place::default(), None);
        }
        // Nor at once, as the schema of a new Figma build comes after its
        // first frames
        assert!(!decoder.lost());
        decoder.failing = decoder.failing.and_then(|at| at.checked_sub(LOST_FOR));
        assert!(decoder.lost());
        assert!(decoder.decode(&good, Place::default(), None).is_some());
        assert!(!decoder.lost());
    }

    fn record(fields: Vec<(&str, Value)>) -> Value {
        Value::Record(fields.into_iter().map(|(name, value)| (Arc::from(name), value)).collect())
    }

    fn array(values: impl IntoIterator<Item = Value>) -> Value {
        Value::Array(values.into_iter().collect())
    }

    fn at(x: f32, y: f32) -> Value {
        record(vec![("x", Value::Float(x)), ("y", Value::Float(y))])
    }

    /// Where `v` is drawn by command `name`, on its own
    fn bounds(decoder: &mut Decoder, name: &str, v: &Value) -> Rect {
        let mut recorder = PictureRecorder::new();
        let canvas = recorder.begin_recording(Rect::from_xywh(-1e5, -1e5, 2e5, 2e5), true);
        assert!(decoder.command(name, v, &mut State { zoom: 1.0, offset: (0.0, 0.0) }, canvas));
        recorder.finish_recording_as_picture(None).unwrap().cull_rect()
    }

    /// As Figma had them in and out of outline mode, by the page's color
    #[test]
    fn names_are_colored_as_in_outline_mode() {
        let [dark, light] = [0xff2d_2835, 0xffe5_e5e5].map(bytes_color);
        for (had, over, wanted) in [
            (0xffff_a8d1, dark, 0xffd6_2e7a),
            (0xffd6_2e7a, dark, 0xffd6_2e7a),
            (0x4d00_0000, dark, 0x7bff_ffff),
            (0x5b00_0000, light, 0x5b00_0000),
            // As selected
            (0xffff_990d, dark, 0xffff_990d),
        ] {
            let mut value = record(vec![("text", Value::String("Frame 1".into())), ("color", Value::Int(0))]);
            recolor(&mut value, |_| name_over_outlines(bytes_color(had), over));
            assert_eq!(color(value.get("color")), bytes_color(wanted), "{had:x}");
        }
    }

    /// A square whose sides run either way along its loop, as a turned
    /// rectangle's do, and a line of its own
    #[test]
    fn follows_loops_either_way() {
        let side = |a: i32, b: i32| {
            let end = |i: i32| record(vec![("tangent", at(0.0, 0.0)), ("metadata", Value::Int(i))]);
            record(vec![("startVertexIndex", end(a)), ("endVertexIndex", end(b)), ("metadata", Value::Int(0))])
        };
        let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (30.0, 0.0)];
        let network = record(vec![
            ("vertices", array(corners.map(|(x, y)| record(vec![("position", at(x, y)), ("metadata", Value::Int(0))])))),
            ("segments", array([side(1, 0), side(1, 2), side(3, 2), side(3, 0), side(1, 4)])),
            ("regions", array([record(vec![("windingRule", Value::Enum { value: 0, name: None }), ("loops", array([record(vec![("segments", array((0..4).map(Value::Int)))])]))])])),
        ]);
        let filled = network_of(Some(&network), true, None);
        let square = Path::polygon(&corners[..4].iter().map(|&p| Point::from(p)).collect::<Vec<_>>(), true, None, None);
        assert_eq!(filled.bounds(), square.bounds());
        assert!(filled.contains((5.0, 5.0)) && filled.is_last_contour_closed());
        // One loop of four sides, with none moved to
        assert_eq!(filled.count_verbs(), 6);
        // The line only where it's stroked
        assert_eq!(network_of(Some(&network), false, None).bounds().right, 30.0);
    }

    #[test]
    fn keeps_grids_while_frames_have_them() {
        let mut decoder = Decoder::new().unwrap();
        let cell = |x: f32| record(vec![("x", Value::Float(x)), ("y", Value::Float(0.0)), ("w", Value::Float(40.0)), ("h", Value::Float(50.0))]);
        let outline = record(vec![
            ("cellRects", array([record(vec![("cells", array([cell(0.0), cell(50.0)]))])])),
            ("cellOutlineColor", Value::Uint(u32::MAX)),
            ("cellSelectionColor", Value::Uint(u32::MAX)),
            ("insertionLineColor", Value::Uint(u32::MAX)),
            ("size", at(90.0, 50.0)),
        ]);
        let id = record(vec![("sessionID", Value::Uint(1)), ("localID", Value::Uint(2))]);
        decoder.grids.insert(grid_id(&record(vec![("gridId", id.clone())])), outline);
        let cells = bounds(&mut decoder, "RENDER_GRID_CELL_OUTLINES", &record(vec![("gridId", id.clone())]));
        assert!(cells.left > -3.0 && cells.right > 89.0 && cells.right < 93.0, "{cells:?}");
        // Two from outside over the last cell: one goes in it, the other in
        // a new row, so there's a line along the bottom
        let cell = |row: i32, column: i32| record(vec![("row", Value::Int(row)), ("column", Value::Int(column))]);
        let outside = || record(vec![("rowAnchor", Value::Int(-1)), ("columnAnchor", Value::Int(-1)), ("rowSpan", Value::Int(1)), ("columnSpan", Value::Int(1))]);
        let drag = record(vec![("gridId", id), ("mouseGridCoordinate", cell(0, 1)), ("topLeftSelectedCoordinate", cell(0, 0)), ("draggedItemAnchors", array([outside(), outside()]))]);
        let before = cells.bottom;
        assert!(bounds(&mut decoder, "RENDER_GRID_DRAG_OVERLAY", &drag).bottom >= before);
        // None of it left once a frame comes without it
        decoder.decode(&frame(7, &[], &[], &[strokes(7, false, 0.0)]), Place::default(), None);
        assert!(decoder.grids.is_empty());
    }

    /// How far apart a region's lines are is what Figma says, however far it's
    /// zoomed into
    #[test]
    fn hatches_alike_at_any_zoom() {
        let mut decoder = Decoder::new().unwrap();
        decoder.place.size = (200.0, 100.0);
        let across = |decoder: &mut Decoder, side: f32| {
            let square = |x: f32, y: f32| record(vec![("x", Value::Float(x)), ("y", Value::Float(y)), ("w", Value::Float(side)), ("h", Value::Float(side))]);
            let shaded = record(vec![("rectangle", square(-side / 2.0, -side / 2.0)), ("spacing", Value::Float(10.0)), ("color", Value::Uint(u32::MAX))]);
            let mut surface = skia_safe::surfaces::raster_n32_premul((200, 100)).unwrap();
            assert!(decoder.command("RENDER_SHADED_RECTANGLE", &shaded, &mut State { zoom: 1.0, offset: (0.0, 0.0) }, surface.canvas()));
            let mut row = vec![0u8; 200 * 4];
            let info = skia_safe::ImageInfo::new((200, 1), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
            assert!(surface.read_pixels(&info, &mut row, 200 * 4, (0, 50)));
            row.chunks(4).map(|pixel| pixel[3] > 100).collect::<Vec<_>>().windows(2).filter(|pair| !pair[0] && pair[1]).count()
        };
        let near = across(&mut decoder, 1000.0);
        assert!((25..=30).contains(&near), "{near} lines");
        assert!(across(&mut decoder, 90_000.0).abs_diff(near) <= 1);
    }

    #[test]
    fn lays_out_guides() {
        let grid = |kind: Kind, align: Align, count: Option<f64>| Grid { kind, align, count, gutter: 10.0, offset: 5.0, size: 20.0, color: [1.0, 0.0, 0.0, 0.1] };
        let at = |grid: &Grid, length: f64| bands(grid, length).collect::<Vec<_>>();
        assert_eq!(at(&grid(Kind::Columns, Align::Stretch, Some(3.0)), 120.0), [(5.0, 30.0), (45.0, 30.0), (85.0, 30.0)]);
        assert_eq!(at(&grid(Kind::Columns, Align::Min, Some(2.0)), 120.0), [(5.0, 20.0), (35.0, 20.0)]);
        assert_eq!(at(&grid(Kind::Rows, Align::Max, Some(2.0)), 120.0), [(65.0, 20.0), (95.0, 20.0)]);
        assert_eq!(at(&grid(Kind::Rows, Align::Center, Some(2.0)), 120.0), [(35.0, 20.0), (65.0, 20.0)]);
        assert_eq!(at(&grid(Kind::Columns, Align::Min, None), 120.0).len(), 4);
        // Lines of whole pixels, those in view
        let squares = grid(Kind::Grid, Align::Min, None);
        assert_eq!(edges(&squares, 100.0, (0.4, 1.2, 1.2), (0.0, 60.0)), [(0.0, 2.0), (24.0, 26.0), (48.0, 50.0)]);
        // Set out in whole units first
        let halves = Grid { size: 8.5, ..squares.clone() };
        assert_eq!(edges(&halves, 30.0, (867.2, 1.2, 1.2), (0.0, 2000.0)), [(867.0, 868.0), (878.0, 879.0), (888.0, 889.0), (898.0, 900.0)]);
        // All of a page's at once, however far out
        let many: Vec<_> = (0..2000).map(|i| Guides { frame: [i as f64 * 100.0, 0.0, 100.0, 4000.0], clip: [0.0, 0.0, 1e6, 1e6], grids: vec![squares.clone()] }).collect();
        let mut recorder = PictureRecorder::new();
        let canvas = recorder.begin_recording(Rect::from_wh(4000.0, 2000.0), false);
        let started = Instant::now();
        layout_guides(&many, &Place { scale: 0.02, origin: (0.0, 0.0), size: (4000.0, 2000.0), dpr: 1.0 }, canvas);
        assert!(started.elapsed() < Duration::from_millis(500), "{:?}", started.elapsed());
    }
}
