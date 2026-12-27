//! Figma's render tree, the "forest": the scene Figma's main thread sends
//! its render worker every frame, as the `renderTreeForest` bytes of
//! `sendCanvasFrameToRenderWorker`. It's one Kiwi `Resources` message in the
//! schema `render.bkiwi`, which Figma's wasm carries
//!
//! - `Schema` parses a binary Kiwi schema and binds its fields to the types
//!   below by name, so a schema taken from a newer Figma build still decodes
//!   when fields are added, renumbered or reordered. Fields this module
//!   doesn't know are kept as raw `Value`s in each type's `extra`
//! - `Forest` keeps the scene resident across frames. Figma sends a full
//!   scene, then only new nodes, referring to untouched subtrees by id
//! - `schema_from_wasm` takes the schema out of Figma's wasm, as
//!   `rt_schema.js` does in the page
//!
//! Transforms are `[m00, m01, m02, m10, m11, m12]`, row-major 2×3 matrices
//! that map (x, y) to (m00·x + m01·y + m02, m10·x + m11·y + m12), as Figma's
//! plugin API writes them. A drawable's absolute transform is the product of
//! its STATIC_TRANSFORM_BINDING ancestors' transforms, outermost first, then
//! its own: `concat(&concat(&stb1, &stb2), &node)`
//!
//! Optional fields are `None` when the frame doesn't carry them. Figma's
//! defaults for those: paint and node opacity 1, blend mode NORMAL, paint
//! transform identity, NaN floats for unset effect parameters

// Not wired into the renderer yet
#![allow(dead_code)]

use std::collections::HashMap;
use std::fmt::Write;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::{Arc, LazyLock};

use skia_safe::{PathVerb, Point};

type R<T> = Result<T, String>;

// ---------------------------------------------------------------- schema

/// A field's wire type
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Bool,
    Byte,
    Int,
    Uint,
    Float,
    String,
    Int64,
    Uint64,
    /// An enum, struct or message: index into `Schema::defs`
    Def(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefKind {
    Enum,
    Struct,
    Message,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: Arc<str>,
    pub ty: Type,
    pub array: bool,
    /// Field id for messages, value for enums, unused for structs
    pub value: u32,
}

#[derive(Clone, Debug)]
pub struct Def {
    pub name: Arc<str>,
    pub kind: DefKind,
    pub fields: Vec<Field>,
    index: Index,
}

impl Def {
    /// The message field with this id, or the enum member with this value
    pub fn field(&self, value: u32) -> Option<&Field> {
        self.index.get(value).map(|i| &self.fields[i])
    }

    pub fn field_named(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| &*f.name == name)
    }
}

const NO: u16 = u16::MAX;

#[derive(Clone, Debug)]
enum Index {
    Dense(Vec<u16>),
    Sparse(HashMap<u32, u16>),
}

impl Index {
    fn new(fields: &[Field]) -> Self {
        let max = fields.iter().map(|f| f.value).max().unwrap_or(0);
        if max < 4096 {
            let mut v = vec![NO; max as usize + 1];
            for (i, f) in fields.iter().enumerate() {
                v[f.value as usize] = i as u16;
            }
            Index::Dense(v)
        } else {
            Index::Sparse(fields.iter().enumerate().map(|(i, f)| (f.value, i as u16)).collect())
        }
    }

    #[inline]
    fn get(&self, value: u32) -> Option<usize> {
        match self {
            Index::Dense(v) => match v.get(value as usize) {
                Some(&i) if i != NO => Some(i as usize),
                _ => None,
            },
            Index::Sparse(m) => m.get(&value).map(|&i| i as usize),
        }
    }
}

/// The schemas tabs have handed over, kept for good as trees hold on to
/// them, one per Figma build, and which is current, None for the bundled
struct Live {
    kept: Vec<(Vec<u8>, &'static Schema)>,
    current: Option<usize>,
}

static LIVE: std::sync::Mutex<Live> = std::sync::Mutex::new(Live { kept: Vec::new(), current: None });

/// A binary Kiwi schema, with its fields bound to this module's types
pub struct Schema {
    pub defs: Vec<Def>,
    names: HashMap<Arc<str>, u32>,
    bind: Bind,
}

impl Schema {
    pub fn parse(bytes: &[u8]) -> Result<Schema, String> {
        let defs = parse_defs(bytes)?;
        let names = defs.iter().enumerate().map(|(i, d)| (d.name.clone(), i as u32)).collect();
        let bind = Bind::new(&defs, &names)?;
        Ok(Schema { defs, names, bind })
    }

    /// The schema of the Figma build these decoders were written against
    pub fn bundled() -> &'static Schema {
        static BUNDLED: LazyLock<Schema> =
            LazyLock::new(|| Schema::parse(include_bytes!("render.bkiwi")).expect("the bundled render.bkiwi parses"));
        &BUNDLED
    }

    /// The schema of the Figma build running, once a tab's handed it over
    /// (see `use_live`), else the bundled one
    pub fn current() -> &'static Schema {
        let live = LIVE.lock().unwrap();
        live.current.map_or_else(Schema::bundled, |i| live.kept[i].1)
    }

    /// Takes `bytes`, the `render.bkiwi` of the Figma build a tab runs, for
    /// the whole scenes from now on: Figma adds fields between builds, and
    /// a field the schema doesn't have can't be read past, so a frame with
    /// one fails. Whether that's another schema than before, None if it
    /// doesn't parse
    pub fn use_live(bytes: &[u8]) -> Option<bool> {
        let mut live = LIVE.lock().unwrap();
        let had = live.current.map_or(&include_bytes!("render.bkiwi")[..], |i| &live.kept[i].0[..]);
        if had == bytes {
            return Some(false);
        }
        if bytes == include_bytes!("render.bkiwi") {
            live.current = None;
            return Some(true);
        }
        if let Some(i) = live.kept.iter().position(|(kept, _)| kept == bytes) {
            live.current = Some(i);
            return Some(true);
        }
        match Schema::parse(bytes) {
            Ok(schema) => {
                let lost = schema.unbound_core();
                if !lost.is_empty() {
                    log::warn!("native renderer: Figma's render tree schema has no node fields {} as they're read, so it isn't used", lost.join(", "));
                    return None;
                }
                let bundled = Schema::bundled().unbound_fields();
                let unknown: Vec<String> = schema.unbound_fields().into_iter().filter(|f| !bundled.contains(f)).collect();
                if !unknown.is_empty() {
                    log::info!("native renderer: Figma's render tree has fields read as unknown: {}", unknown.join(", "));
                }
                live.kept.push((bytes.to_vec(), Box::leak(Box::new(schema))));
                live.current = Some(live.kept.len() - 1);
                Some(true)
            }
            Err(error) => {
                log::warn!("native renderer: Figma's render tree schema couldn't be read: {error}");
                None
            }
        }
    }

    pub fn def(&self, name: &str) -> Option<&Def> {
        self.names.get(name).map(|&i| &self.defs[i as usize])
    }

    /// Fields of the definitions the forest uses that no type here takes,
    /// as `Def.field`. They're decoded into `extra`
    pub fn unbound_fields(&self) -> Vec<String> {
        let mut out = Vec::new();
        for plan in &self.bind.plans {
            let def = &self.defs[plan.def as usize];
            for m in &plan.members {
                if m.slot == NONE {
                    out.push(format!("{}.{}", def.name, def.fields[m.field as usize].name));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The node fields a scene can't be drawn without that no field of
    /// this schema's binds to, as one renamed or with another type
    fn unbound_core(&self) -> Vec<&'static str> {
        const CORE: [NodeS; 4] = [NodeS::Op, NodeS::NodeId, NodeS::ChildIndices, NodeS::Transform];
        let plans = &self.bind.plans;
        let sub = |plan: u32, slot: u8| plans[plan as usize].members.iter().find(|m| m.slot == slot).map(|m| m.sub);
        let node = sub(self.bind.root, ResourcesS::Resources as u8).and_then(|resource| sub(resource, ResourceS::Node as u8));
        CORE.iter()
            .filter(|&&core| node.and_then(|node| sub(node, core as u8)).is_none())
            .map(|&core| NodeS::SPECS[core as usize].name)
            .collect()
    }
}

fn parse_defs(bytes: &[u8]) -> R<Vec<Def>> {
    let mut rd = Reader::new(bytes);
    let count = rd.uint()? as usize;
    let mut defs = Vec::with_capacity(reserve::<Def>(count, bytes.len()));
    for _ in 0..count {
        let name = schema_string(&mut rd)?;
        let kind = match rd.byte()? {
            0 => DefKind::Enum,
            1 => DefKind::Struct,
            2 => DefKind::Message,
            k => return Err(format!("definition {name} has unknown kind {k}")),
        };
        let field_count = rd.uint()? as usize;
        if field_count >= NO as usize {
            return Err(format!("definition {name} has too many fields"));
        }
        let mut fields = Vec::with_capacity(reserve::<Field>(field_count, rd.remaining()));
        for _ in 0..field_count {
            let field_name = schema_string(&mut rd)?;
            let ty = match rd.int()? {
                -1 => Type::Bool,
                -2 => Type::Byte,
                -3 => Type::Int,
                -4 => Type::Uint,
                -5 => Type::Float,
                -6 => Type::String,
                -7 => Type::Int64,
                -8 => Type::Uint64,
                t if t >= 0 => Type::Def(t as u32),
                t => return Err(format!("field {name}.{field_name} has unknown type {t}")),
            };
            let array = rd.byte()? & 1 != 0;
            let value = rd.uint()?;
            fields.push(Field { name: field_name, ty, array, value });
        }
        defs.push(Def { name, kind, index: Index::new(&fields), fields });
    }
    if rd.p != bytes.len() {
        return Err(format!("the schema has {} trailing bytes", bytes.len() - rd.p));
    }
    for def in &defs {
        if def.kind == DefKind::Enum {
            continue;
        }
        for f in &def.fields {
            if let Type::Def(t) = f.ty {
                if t as usize >= defs.len() {
                    return Err(format!("field {}.{} refers to definition {t}, which doesn't exist", def.name, f.name));
                }
            }
            if def.kind == DefKind::Message && f.value == 0 {
                return Err(format!("field {}.{} has id 0", def.name, f.name));
            }
        }
    }
    Ok(defs)
}

/// Room to make for an array said to have `n` items with `remaining` bytes
/// left: at most a byte each, and a MiB in all, so a bad count can't take
/// much memory before the data runs out
fn reserve<T>(n: usize, remaining: usize) -> usize {
    n.min(remaining).min((1 << 20) / std::mem::size_of::<T>().max(1))
}

fn schema_string(rd: &mut Reader) -> R<Arc<str>> {
    let at = rd.p;
    std::str::from_utf8(rd.string_bytes()?).map(Arc::from).map_err(|_| format!("the schema has invalid UTF-8 at byte {at}"))
}

// ---------------------------------------------------------------- wire reading

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b, p: 0 }
    }

    fn remaining(&self) -> usize {
        self.b.len() - self.p
    }

    #[cold]
    fn eof(&self) -> String {
        format!("the data ends early, at byte {}", self.p)
    }

    #[inline]
    fn byte(&mut self) -> R<u8> {
        match self.b.get(self.p) {
            Some(&x) => {
                self.p += 1;
                Ok(x)
            }
            None => Err(self.eof()),
        }
    }

    #[inline]
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        if n > self.remaining() {
            return Err(self.eof());
        }
        let s = &self.b[self.p..self.p + n];
        self.p += n;
        Ok(s)
    }

    /// Kiwi's varuint: at most 5 bytes, the last one's high bits dropped
    #[inline]
    fn uint(&mut self) -> R<u32> {
        let first = self.byte()?;
        if first < 128 {
            return Ok(first as u32);
        }
        let mut v = (first & 127) as u32;
        let mut shift = 7;
        loop {
            let b = self.byte()?;
            v |= ((b & 127) as u32).wrapping_shl(shift);
            shift += 7;
            if b & 128 == 0 || shift >= 35 {
                return Ok(v);
            }
        }
    }

    #[inline]
    fn int(&mut self) -> R<i32> {
        let v = self.uint()?;
        Ok(((v >> 1) as i32) ^ -((v & 1) as i32))
    }

    /// Kiwi's uint64: LEB128 for 8 bytes, then a 9th byte, if reached,
    /// carries 8 full bits
    fn uint64(&mut self) -> R<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift == 56 {
                return Ok(v | (b as u64) << 56);
            }
            v |= ((b & 127) as u64) << shift;
            if b & 128 == 0 {
                return Ok(v);
            }
            shift += 7;
        }
    }

    fn int64(&mut self) -> R<i64> {
        let v = self.uint64()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    /// Kiwi's varfloat: one zero byte for 0, otherwise the f32 bits rotated
    /// so the exponent comes first, in 4 little-endian bytes
    #[inline]
    fn float(&mut self) -> R<f32> {
        match self.b.get(self.p) {
            Some(0) => {
                self.p += 1;
                Ok(0.0)
            }
            Some(_) => {
                let b = self.take(4)?;
                let bits = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                Ok(f32::from_bits(bits.rotate_left(23)))
            }
            None => Err(self.eof()),
        }
    }

    fn string_bytes(&mut self) -> R<&'a [u8]> {
        let rest = &self.b[self.p..];
        let end = rest.iter().position(|&c| c == 0).ok_or_else(|| format!("unterminated string at byte {}", self.p))?;
        self.p += end + 1;
        Ok(&rest[..end])
    }
}

/// A value of a field no type here takes, kept as decoded
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Byte(u8),
    Int(i32),
    Uint(u32),
    Float(f32),
    Int64(i64),
    Uint64(u64),
    String(String),
    Enum { value: u32, name: Option<Arc<str>> },
    /// A struct or message, as (field name, value) pairs in wire order
    Record(Vec<(Arc<str>, Value)>),
    Array(Vec<Value>),
    Bytes(Vec<u8>),
}

/// Fields a type here doesn't know, by name
#[derive(Clone, Default, PartialEq)]
pub struct Extra(Option<Box<Vec<(Arc<str>, Value)>>>);

impl Extra {
    fn push(&mut self, field: (Arc<str>, Value)) {
        self.0.get_or_insert_default().push(field);
    }
}

impl std::ops::Deref for Extra {
    type Target = [(Arc<str>, Value)];

    fn deref(&self) -> &Self::Target {
        self.0.as_deref().map_or(&[], |fields| fields)
    }
}

impl std::fmt::Debug for Extra {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

// Bytes of text written out to be hashed
#[cfg(test)]
thread_local!(pub(super) static WRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// Numbers to be hashed by their bits, as writing them out as text takes
/// many times as long
pub(super) fn bits<const N: usize>(values: Option<[f32; N]>) -> Option<[u32; N]> {
    values.map(|values| values.map(f32::to_bits))
}

/// Feeds what's written to a hasher
struct HashWrite<'a>(&'a mut Mixer);

impl std::fmt::Write for HashWrite<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        #[cfg(test)]
        WRITTEN.set(WRITTEN.get() + s.len());
        self.0.write(s.as_bytes());
        Ok(())
    }
}

fn hash_floats(hasher: &mut Mixer, values: &[f32]) {
    // SAFETY: any f32's bytes are 4 u8s
    hasher.write(unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) });
}

pub(super) fn hash_extra(hasher: &mut Mixer, extra: &Extra) {
    if !extra.is_empty() {
        let _ = write!(HashWrite(hasher), "{extra:?}");
    }
}

// ---------------------------------------------------------------- binding fields by name

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Rec {
    Resources,
    Resource,
    Path,
    PathMetadata,
    Paint,
    Image,
    EmojiId,
    EffectTexture,
    ChainEntry,
    Glyph,
    GlyphMetadata,
    GlyphBatch,
    Geometry,
    GlyphGeometry,
    StrokeRecipe,
    Node,
    Gradient,
    ColorStop,
    GlassCorner,
    Affine,
    Color,
    Vector,
    Rect,
    RoundedRect,
    ColorAdjust,
    Guid,
}

/// What a field must look like on the wire to be read into its slot
#[derive(Clone, Copy)]
enum Expect {
    /// Any number or bool, converted
    Num,
    Str,
    Bytes,
    Enum(&'static [&'static str]),
    /// A struct or message, read by name with that record's slots
    Rec(Rec),
}

#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    array: bool,
    expect: Expect,
}

const NONE: u8 = u8::MAX;

#[derive(Clone, Copy, Debug)]
struct Member {
    /// Index into the record's slots, or NONE
    slot: u8,
    array: bool,
    field: u16,
    def: u32,
    ty: Type,
    /// The plan of a record field, or the value table of an enum field
    sub: u32,
}

struct Plan {
    def: u32,
    /// In the definition's field order
    members: Vec<Member>,
}

struct Bind {
    plans: Vec<Plan>,
    /// Wire value to index in the Rust enum's names, NO when unknown
    enums: Vec<Vec<u16>>,
    root: u32,
}

impl Bind {
    fn new(defs: &[Def], names: &HashMap<Arc<str>, u32>) -> R<Bind> {
        let root = *names.get("Resources").ok_or("the schema has no Resources message")?;
        if defs[root as usize].kind == DefKind::Enum {
            return Err("Resources is an enum".into());
        }
        let mut b = Binder { defs, plans: Vec::new(), enums: Vec::new(), plan_ids: HashMap::new(), enum_ids: HashMap::new() };
        let root = b.plan(root, Rec::Resources);
        Ok(Bind { plans: b.plans, enums: b.enums, root })
    }
}

struct Binder<'a> {
    defs: &'a [Def],
    plans: Vec<Plan>,
    enums: Vec<Vec<u16>>,
    plan_ids: HashMap<(u32, Rec), u32>,
    enum_ids: HashMap<(u32, usize), u32>,
}

impl Binder<'_> {
    fn plan(&mut self, def: u32, rec: Rec) -> u32 {
        if let Some(&i) = self.plan_ids.get(&(def, rec)) {
            return i;
        }
        let id = self.plans.len() as u32;
        self.plan_ids.insert((def, rec), id);
        self.plans.push(Plan { def, members: Vec::new() });
        let defs = self.defs;
        let specs = rec.specs();
        let mut members = Vec::with_capacity(defs[def as usize].fields.len());
        for (i, f) in defs[def as usize].fields.iter().enumerate() {
            let mut m = Member { slot: NONE, array: f.array, field: i as u16, def, ty: f.ty, sub: 0 };
            if let Some(slot) = specs.iter().position(|s| s.name == &*f.name) {
                if let Some(sub) = self.compatible(specs[slot], f) {
                    m.slot = slot as u8;
                    m.sub = sub;
                }
            }
            members.push(m);
        }
        self.plans[id as usize].members = members;
        id
    }

    fn compatible(&mut self, spec: Spec, f: &Field) -> Option<u32> {
        if spec.array != f.array {
            return None;
        }
        let defs = self.defs;
        let kind = |t: u32| defs[t as usize].kind;
        match (spec.expect, f.ty) {
            (Expect::Num, Type::Bool | Type::Byte | Type::Int | Type::Uint | Type::Float | Type::Int64 | Type::Uint64) => Some(0),
            (Expect::Str, Type::String) | (Expect::Bytes, Type::Byte) => Some(0),
            (Expect::Enum(names), Type::Def(t)) if kind(t) == DefKind::Enum => Some(self.enum_table(t, names)),
            (Expect::Rec(rec), Type::Def(t)) if kind(t) != DefKind::Enum => Some(self.plan(t, rec)),
            _ => None,
        }
    }

    fn enum_table(&mut self, def: u32, names: &'static [&'static str]) -> u32 {
        let key = (def, names.as_ptr() as usize);
        if let Some(&i) = self.enum_ids.get(&key) {
            return i;
        }
        let fields = &self.defs[def as usize].fields;
        let max = fields.iter().map(|f| f.value).max().unwrap_or(0).min(4095);
        let mut table = vec![NO; max as usize + 1];
        for f in fields.iter().filter(|f| f.value <= max) {
            if let Some(i) = names.iter().position(|n| *n == &*f.name) {
                table[f.value as usize] = i as u16;
            }
        }
        let id = self.enums.len() as u32;
        self.enums.push(table);
        self.enum_ids.insert(key, id);
        id
    }
}

macro_rules! slots {
    ($name:ident { $($var:ident: $field:literal, $array:literal, $expect:expr;)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum $name { $($var),* }
        impl $name {
            const SPECS: &'static [Spec] = &[$(Spec { name: $field, array: $array, expect: $expect }),*];
            const ALL: &'static [$name] = &[$($name::$var),*];
            #[inline]
            fn of(m: &Member) -> Option<$name> {
                Self::ALL.get(m.slot as usize).copied()
            }
        }
    };
}

macro_rules! nums {
    ($($field:literal),*) => { &[$(Spec { name: $field, array: false, expect: Expect::Num }),*] };
}

use Expect::{Bytes as B, Num as N, Rec as Rc, Str as St};

slots!(ResourcesS {
    Paths: "paths", true, Rc(Rec::Path);
    Resources: "resources", true, Rc(Rec::Resource);
});

slots!(ResourceS {
    Paint: "paint", false, Rc(Rec::Paint);
    Node: "node", false, Rc(Rec::Node);
});

slots!(PathS {
    WindingRule: "windingRule", false, Expect::Enum(WindingRule::NAMES);
    Commands: "commands", true, B;
    Metadata: "metadata", false, Rc(Rec::PathMetadata);
    ContentHash: "contentHash", false, N;
});

slots!(PathMetadataS {
    Type: "type", false, Expect::Enum(PathType::NAMES);
    Values: "values", true, N;
    Bounds: "bounds", false, Rc(Rec::Rect);
});

slots!(PaintS {
    Type: "type", false, Expect::Enum(PaintType::NAMES);
    BlendMode: "blendMode", false, Expect::Enum(BlendMode::NAMES);
    Opacity: "opacity", false, N;
    Color: "color", false, Rc(Rec::Color);
    Transform: "transform", false, Rc(Rec::Affine);
    Gradient: "gradient", false, Rc(Rec::Gradient);
    Thumbnail: "thumbnail", false, Rc(Rec::Image);
    Image: "image", false, Rc(Rec::Image);
    FilterColorAdjust: "filterColorAdjust", false, Rc(Rec::ColorAdjust);
    ImageScaleMode: "imageScaleMode", false, Expect::Enum(ImageScaleMode::NAMES);
    ImageRotationDeg: "imageRotationDeg", false, N;
    ImageScalingFactor: "imageScalingFactor", false, N;
    OriginalImageWidth: "originalImageWidth", false, N;
    OriginalImageHeight: "originalImageHeight", false, N;
    ColorspaceConversion: "colorspaceConversion", false, Expect::Enum(ColorspaceConversion::NAMES);
    EmojiId: "emojiId", false, Rc(Rec::EmojiId);
    PatternSourceNodeId: "patternSourceNodeId", false, N;
    PatternTileType: "patternTileType", false, Expect::Enum(PatternTileType::NAMES);
    PatternHorizontalAlignment: "patternHorizontalAlignment", false, Expect::Enum(PatternAlignment::NAMES);
    PatternVerticalAlignment: "patternVerticalAlignment", false, Expect::Enum(PatternAlignment::NAMES);
    PatternScale: "patternScale", false, N;
    PatternSpacing: "patternSpacing", false, Rc(Rec::Vector);
    PatternSourceAbsoluteBounds: "patternSourceAbsoluteBounds", false, Rc(Rec::Rect);
    CustomEffectTexture: "customEffectTexture", false, Rc(Rec::EffectTexture);
    VideoNodeId: "videoNodeId", false, Rc(Rec::Guid);
    InterpolationColorSpace: "interpolationColorSpace", false, Expect::Enum(InterpolationColorSpace::NAMES);
    InterpolationHueMethod: "interpolationHueMethod", false, Expect::Enum(InterpolationHueMethod::NAMES);
    GradientColorProfile: "gradientColorProfile", false, Expect::Enum(ColorProfile::NAMES);
    MediaGeneration: "mediaGeneration", false, N;
    VideoFillPaintId: "videoFillPaintId", false, Rc(Rec::Guid);
    HtmlCanvasEpoch: "htmlCanvasEpoch", false, N;
    HtmlCanvasRegistrationId: "htmlCanvasRegistrationId", false, N;
});

slots!(ImageS {
    Hash: "hash", true, B;
});

slots!(EmojiIdS {
    CodePoints: "codePoints", true, N;
    ImageSet: "imageSet", false, Expect::Enum(EmojiImageSet::NAMES);
});

slots!(ChainEntryS {
    CodeComponentId: "codeComponentId", false, St;
    ParamsJson: "paramsJson", false, St;
    OccurrenceId: "occurrenceId", false, St;
    TimelineOffsetUs: "timelineOffsetUs", false, N;
    PlaybackDurationUs: "playbackDurationUs", false, N;
    StartTimeUs: "startTimeUs", false, N;
    UseBackdropInput: "useBackdropInput", false, N;
});

slots!(EffectTextureS {
    InstanceId: "instanceId", false, N;
    IntraLayerChain: "intraLayerChain", true, Rc(Rec::ChainEntry);
    DispatchRevision: "dispatchRevision", false, N;
    NodeGuid: "nodeGuid", false, Rc(Rec::Guid);
    InitialTextureFallbackInstanceId: "initialTextureFallbackInstanceId", false, N;
});

slots!(GlyphS {
    PathIndex: "pathIndex", false, N;
    Position: "position", false, Rc(Rec::Vector);
    FontSize: "fontSize", false, N;
    Rotation: "rotation", false, N;
    StyleId: "styleID", false, N;
    EmojiPaintIndices: "emojiPaintIndices", true, N;
    PreserveFractionalY: "preserveFractionalY", false, N;
});

slots!(GlyphMetadataS {
    Advance: "advance", false, N;
    Rotation: "rotation", false, N;
});

slots!(GlyphBatchS {
    Glyphs: "glyphs", true, Rc(Rec::Glyph);
    DecorationGeometryPathIndices: "decorationGeometryPathIndices", true, N;
    ShouldRoundY: "shouldRoundY", false, N;
});

slots!(GeometryS {
    PathIndex: "pathIndex", false, N;
    PaintIndices: "paintIndices", true, N;
    GlyphBatch: "glyphBatch", false, Rc(Rec::GlyphBatch);
    GlyphMetadata: "glyphMetadata", true, Rc(Rec::GlyphMetadata);
});

slots!(GlyphGeometryS {
    Glyphs: "glyphs", true, Rc(Rec::Glyph);
    PaintIndices: "paintIndices", true, N;
});

slots!(StrokeRecipeS {
    Tags: "tags", true, B;
    Data: "data", true, N;
    HalfWidth: "halfWidth", false, N;
    MiterLimit: "miterLimit", false, N;
    CapExtent: "capExtent", false, N;
    CapBreadth: "capBreadth", false, N;
    Cap: "cap", false, N;
    Join: "join", false, N;
});

slots!(GradientS {
    Type: "type", false, Expect::Enum(GradientType::NAMES);
    Stops: "stops", true, Rc(Rec::ColorStop);
});

slots!(ColorStopS {
    Color: "color", false, Rc(Rec::Color);
    Position: "position", false, N;
});

slots!(GlassCornerS {
    RectSize: "rectSize", false, Rc(Rec::Vector);
    CornerRadii: "cornerRadii", true, N;
    CornerSmoothings: "cornerSmoothings", true, N;
    CornerRadiiIndependent: "cornerRadiiIndependent", false, N;
});

slots!(NodeS {
    Op: "op", false, Expect::Enum(Op::NAMES);
    ChildIndices: "childIndices", true, N;
    ChildIndex: "childIndex", false, N;
    Radius: "radius", false, N;
    Clamp: "clamp", false, Rc(Rec::Rect);
    BlendMode: "blendMode", false, Expect::Enum(BlendMode::NAMES);
    Opacity: "opacity", false, N;
    Offset: "offset", false, Rc(Rec::Vector);
    Transform: "transform", false, Rc(Rec::Affine);
    PaintSize: "paintSize", false, Rc(Rec::Vector);
    Geometry: "geometry", false, Rc(Rec::Geometry);
    RoundedRectInfo: "roundedRectInfo", false, Rc(Rec::RoundedRect);
    BgBlurExpansionForFrameFill: "bgBlurExpansionForFrameFill", false, N;
    IsEllipse: "isEllipse", false, N;
    IsCreatedFromBrush: "isCreatedFromBrush", false, N;
    FillGeometries: "fillGeometries", true, Rc(Rec::Geometry);
    StrokeGeometries: "strokeGeometries", true, Rc(Rec::Geometry);
    StrokeMode: "strokeMode", false, Expect::Enum(StrokeMask::NAMES);
    PaintedGlyphGeometry: "paintedGlyphGeometry", false, Rc(Rec::GlyphGeometry);
    AlphaNodeIndex: "alphaNodeIndex", false, N;
    ColorNodeIndex: "colorNodeIndex", false, N;
    MaskOpType: "maskOpType", false, Expect::Enum(MaskOpType::NAMES);
    InnerShadowFill: "innerShadowFill", false, Rc(Rec::Color);
    InnerShadowAlphaRequiresHardMask: "innerShadowAlphaRequiresHardMask", false, N;
    Color: "color", false, Rc(Rec::Color);
    BlurOpType: "blurOpType", false, Expect::Enum(BlurOpType::NAMES);
    StartOffset: "startOffset", false, Rc(Rec::Vector);
    EndOffset: "endOffset", false, Rc(Rec::Vector);
    StartRadius: "startRadius", false, N;
    InstanceTransforms: "instanceTransforms", true, Rc(Rec::Affine);
    NoiseSize: "noiseSize", false, Rc(Rec::Vector);
    ClipToShape: "clipToShape", false, N;
    CenterPoint: "centerPoint", false, Rc(Rec::Vector);
    Seed: "seed", false, N;
    NoiseType: "noiseType", false, Expect::Enum(NoiseType::NAMES);
    Density: "density", false, N;
    NoiseColor: "noiseColor", false, Rc(Rec::Color);
    SecondaryNoiseColor: "secondaryNoiseColor", false, Rc(Rec::Color);
    BlurRadius: "blurRadius", false, N;
    Splay: "splay", false, N;
    RefractionIntensity: "refractionIntensity", false, N;
    RefractionDistance: "refractionDistance", false, N;
    TintColor: "tintColor", false, Rc(Rec::Color);
    LightIntensity: "lightIntensity", false, N;
    LightAngle: "lightAngle", false, N;
    BevelSize: "bevelSize", false, N;
    ChromaticAberration: "chromaticAberration", false, N;
    GlassRectCornerInfo: "glassRectCornerInfo", false, Rc(Rec::GlassCorner);
    RectCenterPoint: "rectCenterPoint", false, Rc(Rec::Vector);
    NodeToCanvasSpaceTransform: "nodeToCanvasSpaceTransform", false, Rc(Rec::Affine);
    FillIndex: "fillIndex", false, N;
    MetadataType: "metadataType", false, Expect::Enum(MetadataType::NAMES);
    ExpandedBounds: "expandedBounds", false, Rc(Rec::Rect);
    PatternSourceNodeId: "patternSourceNodeId", false, N;
    CustomEffectTextures: "customEffectTextures", true, Rc(Rec::EffectTexture);
    CustomEffectRenderTargetLocalBounds: "customEffectRenderTargetLocalBounds", false, Rc(Rec::Rect);
    NodeId: "nodeId", false, N;
    IsExternalRef: "isExternalRef", false, N;
    UsesCompositedBackdrop: "usesCompositedBackdrop", false, N;
    CompositeTileGridTransformHandling: "compositeTileGridTransformHandling", false, Expect::Enum(TransformHandling::NAMES);
    CompositeTileGridEnableSpatialReuseGate: "compositeTileGridEnableSpatialReuseGate", false, N;
    CompositeTileGridExpandBounds: "compositeTileGridExpandBounds", false, N;
    GpuStrokeRecipe: "gpuStrokeRecipe", false, Rc(Rec::StrokeRecipe);
    SpatialPlaneContentId: "spatialPlaneContentId", false, N;
    SpatialPlaneResetsFacing: "spatialPlaneResetsFacing", false, N;
    SpatialPlaneBlendMode: "spatialPlaneBlendMode", false, Expect::Enum(BlendMode::NAMES);
    SpatialPlaneUsesParentDensity: "spatialPlaneUsesParentDensity", false, N;
    SpatialTransformChildId: "spatialTransformChildId", false, N;
    SpatialTransform: "spatialTransform", true, N;
    SpatialCompositionChildIds: "spatialCompositionChildIds", true, N;
    VolatileMaxTransformScale: "volatileMaxTransformScale", false, N;
    LocalBackdropIndex: "localBackdropIndex", false, N;
    CustomEffectBackdropLocalBounds: "customEffectBackdropLocalBounds", false, Rc(Rec::Rect);
});

const AFFINE: &[Spec] = nums!("m00", "m01", "m02", "m10", "m11", "m12");
const COLOR: &[Spec] = nums!("r", "g", "b", "a");
const VECTOR: &[Spec] = nums!("x", "y");
const RECT: &[Spec] = nums!("x", "y", "w", "h");
const ROUNDED_RECT: &[Spec] =
    nums!("topLeftCornerRadius", "topRightCornerRadius", "bottomLeftCornerRadius", "bottomRightCornerRadius", "cornerSmoothing");
const COLOR_ADJUST: &[Spec] = nums!("tint", "vibrance", "shadows", "highlights", "exposure", "temperature", "contrast");
const GUID: &[Spec] = nums!("sessionID", "localID");

impl Rec {
    fn specs(self) -> &'static [Spec] {
        match self {
            Rec::Resources => ResourcesS::SPECS,
            Rec::Resource => ResourceS::SPECS,
            Rec::Path => PathS::SPECS,
            Rec::PathMetadata => PathMetadataS::SPECS,
            Rec::Paint => PaintS::SPECS,
            Rec::Image => ImageS::SPECS,
            Rec::EmojiId => EmojiIdS::SPECS,
            Rec::EffectTexture => EffectTextureS::SPECS,
            Rec::ChainEntry => ChainEntryS::SPECS,
            Rec::Glyph => GlyphS::SPECS,
            Rec::GlyphMetadata => GlyphMetadataS::SPECS,
            Rec::GlyphBatch => GlyphBatchS::SPECS,
            Rec::Geometry => GeometryS::SPECS,
            Rec::GlyphGeometry => GlyphGeometryS::SPECS,
            Rec::StrokeRecipe => StrokeRecipeS::SPECS,
            Rec::Node => NodeS::SPECS,
            Rec::Gradient => GradientS::SPECS,
            Rec::ColorStop => ColorStopS::SPECS,
            Rec::GlassCorner => GlassCornerS::SPECS,
            Rec::Affine => AFFINE,
            Rec::Color => COLOR,
            Rec::Vector => VECTOR,
            Rec::Rect => RECT,
            Rec::RoundedRect => ROUNDED_RECT,
            Rec::ColorAdjust => COLOR_ADJUST,
            Rec::Guid => GUID,
        }
    }
}

// ---------------------------------------------------------------- enums

trait KiwiEnum: Copy {
    /// Member names as the schema spells them
    const NAMES: &'static [&'static str];
    fn from_index(i: usize) -> Self;
    fn unknown(value: u32) -> Self;
}

macro_rules! kiwi_enum {
    ($(#[$meta:meta])* $name:ident { $($var:ident = $wire:literal),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($var,)*
            /// A member this module doesn't know, by wire value
            Unknown(u32),
        }
        impl KiwiEnum for $name {
            const NAMES: &'static [&'static str] = &[$($wire),*];
            fn from_index(i: usize) -> Self {
                const ALL: &[$name] = &[$($name::$var),*];
                ALL[i]
            }
            fn unknown(value: u32) -> Self {
                $name::Unknown(value)
            }
        }
        impl Mix for $name {
            #[inline]
            fn mix(&self, to: &mut Mixer) {
                self.hash(to);
            }
        }
    };
}

kiwi_enum!(
    /// Wire `NONE` means NORMAL. Layer blend modes keep PASS_THROUGH
    BlendMode {
        None = "NONE", PassThrough = "PASS_THROUGH", Normal = "NORMAL", Darken = "DARKEN", Multiply = "MULTIPLY",
        LinearBurn = "LINEAR_BURN", ColorBurn = "COLOR_BURN", Lighten = "LIGHTEN", Screen = "SCREEN",
        LinearDodge = "LINEAR_DODGE", ColorDodge = "COLOR_DODGE", Overlay = "OVERLAY", SoftLight = "SOFT_LIGHT",
        HardLight = "HARD_LIGHT", Difference = "DIFFERENCE", Exclusion = "EXCLUSION", Hue = "HUE",
        Saturation = "SATURATION", Color = "COLOR", Luminosity = "LUMINOSITY",
    }
);
kiwi_enum!(BlurOpType { Normal = "NORMAL", Progressive = "PROGRESSIVE" });
kiwi_enum!(ColorspaceConversion {
    NoConversion = "NO_CONVERSION", SrgbToDisplayP3 = "SRGB_TO_DISPLAY_P3", DisplayP3ToSrgb = "DISPLAY_P3_TO_SRGB",
    HlgBt2020ToSrgb = "HLG_BT2020_TO_SRGB", HlgBt2020ToDisplayP3 = "HLG_BT2020_TO_DISPLAY_P3",
    PqBt2020ToSrgb = "PQ_BT2020_TO_SRGB", PqBt2020ToDisplayP3 = "PQ_BT2020_TO_DISPLAY_P3",
});
kiwi_enum!(EmojiImageSet { Apple = "APPLE", Noto = "NOTO" });
kiwi_enum!(
    /// STRETCH is the plugin API's CROP
    ImageScaleMode { Stretch = "STRETCH", Fit = "FIT", Fill = "FILL", Tile = "TILE" }
);
kiwi_enum!(WindingRule { NonZero = "NONZERO", Odd = "ODD" });
kiwi_enum!(PaintType {
    Solid = "SOLID", GradientLinear = "GRADIENT_LINEAR", GradientRadial = "GRADIENT_RADIAL",
    GradientAngular = "GRADIENT_ANGULAR", GradientDiamond = "GRADIENT_DIAMOND", Image = "IMAGE", Emoji = "EMOJI",
    Video = "VIDEO", Pattern = "PATTERN", CustomEffect = "CUSTOM_EFFECT",
});
kiwi_enum!(PathType { Bezier = "BEZIER", Rect = "RECT", RoundedRect = "ROUNDED_RECT", Ellipse = "ELLIPSE", ArcSweep = "ARC_SWEEP" });
kiwi_enum!(
    /// The schema's `RenderNodeOp`, which differs from the op enum in
    /// Figma's JS from TRANSLATE on
    Op {
        Metadata = "METADATA", Group = "GROUP", Fill = "FILL", FillStroke = "FILL_STROKE", FillGlyphs = "FILL_GLYPHS",
        Mask = "MASK", Blur = "BLUR", Blend = "BLEND", Translate = "TRANSLATE", CompositeTile = "COMPOSITE_TILE",
        HardMaskWithColor = "HARD_MASK_WITH_COLOR", StaticTransformBinding = "STATIC_TRANSFORM_BINDING",
        ScatterBrushFill = "SCATTER_BRUSH_FILL", ScatterBrushFillStroke = "SCATTER_BRUSH_FILL_STROKE",
        VolatilePropertyBinding = "VOLATILE_PROPERTY_BINDING", VolatileRenderEffect = "VOLATILE_RENDER_EFFECT",
        Dissolve = "DISSOLVE", CompositeTileGrid = "COMPOSITE_TILE_GRID", SupersampleGroup = "SUPERSAMPLE_GROUP",
        Grain = "GRAIN", Noise = "NOISE", Glass = "GLASS", OcclusionScope = "OCCLUSION_SCOPE",
        CustomEffect = "CUSTOM_EFFECT", CustomEffectFill = "CUSTOM_EFFECT_FILL", SpatialPlane = "SPATIAL_PLANE",
        SpatialTransform = "SPATIAL_TRANSFORM", SpatialComposition = "SPATIAL_COMPOSITION",
    }
);
kiwi_enum!(MaskOpType {
    Normal = "NORMAL", Luminance = "LUMINANCE", InnerShadow = "INNER_SHADOW", BackgroundBlur = "BACKGROUND_BLUR",
    KnockoutShadow = "KNOCKOUT_SHADOW", Glass = "GLASS", Pattern = "PATTERN",
});
kiwi_enum!(
    /// Which side of the fill path a FILL_STROKE's strokes are kept on
    StrokeMask { Inside = "INSIDE", Outside = "OUTSIDE" }
);
kiwi_enum!(MetadataType {
    BackgroundBlur = "BACKGROUND_BLUR", Glass = "GLASS", RadialRepetition = "RADIAL_REPETITION",
    BackfaceHidden = "BACKFACE_HIDDEN",
});
kiwi_enum!(TransformHandling { Deferred = "DEFERRED", Baked = "BAKED" });
kiwi_enum!(GradientType { Clamp = "CLAMP", Wrap = "WRAP" });
kiwi_enum!(PatternTileType {
    Rectangular = "RECTANGULAR", HorizontalHexagonal = "HORIZONTAL_HEXAGONAL", VerticalHexagonal = "VERTICAL_HEXAGONAL",
});
kiwi_enum!(PatternAlignment { Start = "START", Center = "CENTER", End = "END" });
kiwi_enum!(NoiseType { Multitone = "MULTITONE", Monotone = "MONOTONE", Duotone = "DUOTONE" });
kiwi_enum!(InterpolationColorSpace {
    Default = "DEFAULT", Oklab = "OKLAB", Oklch = "OKLCH", Hsl = "HSL", SrgbLinear = "SRGB_LINEAR",
});
kiwi_enum!(InterpolationHueMethod { Shorter = "SHORTER", Longer = "LONGER", Increasing = "INCREASING", Decreasing = "DECREASING" });
kiwi_enum!(ColorProfile { Srgb = "SRGB", DisplayP3 = "DISPLAY_P3" });

// ---------------------------------------------------------------- model

/// `[m00, m01, m02, m10, m11, m12]`, see the module docs
pub type Transform = [f32; 6];

pub const IDENTITY: Transform = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// `a · b`: `b` applied first, then `a`
pub fn concat(a: &Transform, b: &Transform) -> Transform {
    [
        a[0] * b[0] + a[1] * b[3],
        a[0] * b[1] + a[1] * b[4],
        a[0] * b[2] + a[1] * b[5] + a[2],
        a[3] * b[0] + a[4] * b[3],
        a[3] * b[1] + a[4] * b[4],
        a[3] * b[2] + a[4] * b[5] + a[5],
    ]
}

pub fn to_matrix(t: &Transform) -> skia_safe::Matrix {
    skia_safe::Matrix::new_all(t[0], t[1], t[2], t[3], t[4], t[5], 0.0, 0.0, 1.0)
}

pub type Vector = [f32; 2];

/// A color's `channel`, a little under it where it's halfway between two of
/// the 256 levels, as 10%, 30%, 50%, 70% and 90% are: Figma shows the lower
fn halves_down(channel: f32) -> f32 {
    let level = channel * 255.0;
    if (level.fract() - 0.5).abs() < 1e-3 { (level.floor() + 0.498) / 255.0 } else { channel }
}

/// Straight (not premultiplied) RGBA, 0 to 1, sRGB unless a color profile
/// says otherwise. Figma's own decoder clamps paint colors to 0..1 and
/// turns NaN into 0, these are as sent
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub fn to_skia(self) -> skia_safe::Color4f {
        skia_safe::Color4f::new(self.r, self.g, self.b, self.a)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn to_skia(self) -> skia_safe::Rect {
        skia_safe::Rect::from_xywh(self.x, self.y, self.w, self.h)
    }
}

/// A Figma node id, `session_id:local_id`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Guid {
    pub session_id: u32,
    pub local_id: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoundedRectInfo {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_left: f32,
    pub bottom_right: f32,
    pub corner_smoothing: f32,
}

/// An image paint's filters. `vibrance` is the plugin API's saturation and
/// `contrast` is the plugin's contrast × 0.3
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorAdjust {
    pub tint: f32,
    pub vibrance: f32,
    pub shadows: f32,
    pub highlights: f32,
    pub exposure: f32,
    pub temperature: f32,
    pub contrast: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorStop {
    pub color: Color,
    pub position: f32,
}

/// Angular gradients already carry the two seam stops at 0 and 1
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gradient {
    pub kind: Option<GradientType>,
    pub stops: Vec<ColorStop>,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    /// SHA-1, the plugin API's `imageHash`
    pub hash: Vec<u8>,
    pub extra: Extra,
}

impl Image {
    pub fn hex(&self) -> String {
        self.hash.iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EmojiId {
    pub code_points: Vec<u32>,
    pub image_set: Option<EmojiImageSet>,
    pub extra: Extra,
}

impl EmojiId {
    /// What its picture is known by, as an image fill's is by its hash: the
    /// set it's of and its file's name there
    pub fn key(&self) -> String {
        let set = match self.image_set {
            Some(EmojiImageSet::Noto) => "noto",
            _ => "apple",
        };
        self.code_points.iter().fold(set.to_string(), |key, point| format!("{key}-{point:x}"))
    }
}

/// One custom effect in a layer's effect stack
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChainEntry {
    /// `CodeComponentId:<sha1>/<version>`
    pub code_component_id: Option<String>,
    pub params_json: Option<String>,
    pub occurrence_id: Option<String>,
    /// When it plays on the file's timeline, in microseconds
    pub timeline_offset_us: Option<i64>,
    pub playback_duration_us: Option<i64>,
    pub start_time_us: Option<i64>,
    /// Whether it reads what's behind the layer, behind Figma's
    /// `genie_backdrop` flag as of December 2026
    pub use_backdrop_input: bool,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectTexture {
    pub instance_id: Option<u32>,
    pub intra_layer_chain: Vec<ChainEntry>,
    pub dispatch_revision: Option<u64>,
    /// The Figma node the effect is on
    pub node_guid: Option<Guid>,
    pub initial_texture_fallback_instance_id: Option<u32>,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paint {
    pub kind: Option<PaintType>,
    pub blend_mode: Option<BlendMode>,
    /// Effective alpha is `color.a × opacity`
    pub opacity: Option<f32>,
    pub color: Option<Color>,
    /// Gradients: the plugin API's `gradientTransform`, applied to node
    /// space normalized by the node's `paint_size`. STRETCH images: the
    /// plugin's `imageTransform`
    pub transform: Option<Transform>,
    pub gradient: Option<Gradient>,
    pub thumbnail: Option<Image>,
    pub image: Option<Image>,
    pub filter_color_adjust: Option<ColorAdjust>,
    pub image_scale_mode: Option<ImageScaleMode>,
    pub image_rotation_deg: Option<f32>,
    pub image_scaling_factor: Option<f32>,
    pub original_image_width: Option<i32>,
    pub original_image_height: Option<i32>,
    pub colorspace_conversion: Option<ColorspaceConversion>,
    pub emoji_id: Option<EmojiId>,
    /// Node id of the pattern's source subtree
    pub pattern_source_node_id: Option<u32>,
    pub pattern_tile_type: Option<PatternTileType>,
    pub pattern_horizontal_alignment: Option<PatternAlignment>,
    pub pattern_vertical_alignment: Option<PatternAlignment>,
    pub pattern_scale: Option<f32>,
    pub pattern_spacing: Option<Vector>,
    pub pattern_source_absolute_bounds: Option<Rect>,
    pub custom_effect_texture: Option<EffectTexture>,
    pub video_node_id: Option<Guid>,
    pub interpolation_color_space: Option<InterpolationColorSpace>,
    pub interpolation_hue_method: Option<InterpolationHueMethod>,
    pub gradient_color_profile: Option<ColorProfile>,
    pub media_generation: Option<u64>,
    pub video_fill_paint_id: Option<Guid>,
    pub html_canvas_epoch: Option<u64>,
    pub html_canvas_registration_id: Option<u64>,
    pub extra: Extra,
}

/// Skia's path of an outline, the one copy of it there is, which Vello and
/// the tree read too
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline(skia_safe::Path);

// SAFETY: a path's only read once it's made, its bounds are worked out by
// then (see `Outline::new`), and what else Skia works out of it as it's
// asked for it keeps atomically
unsafe impl Sync for Outline {}

impl Outline {
    pub fn new(path: skia_safe::Path) -> Self {
        path.bounds();
        Outline(path)
    }
}

impl std::ops::Deref for Outline {
    type Target = skia_safe::Path;

    fn deref(&self) -> &skia_safe::Path {
        &self.0
    }
}

/// The analytic shape Figma sends with some paths for fast paths
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathMetadata {
    pub kind: Option<PathType>,
    pub values: Vec<f32>,
    pub bounds: Option<Rect>,
    pub extra: Extra,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape<'a> {
    Bezier,
    Rect(Rect),
    /// Radii already clamped to half the shorter side, clockwise from the top
    /// left, as Skia has them. `more` holds any values after the four radii
    RoundedRect { bounds: Rect, radii: [f32; 4], more: &'a [f32] },
    Ellipse { bounds: Rect, rx: f32, ry: f32 },
    /// Never seen in captures, its values are unknown
    ArcSweep { bounds: Option<Rect>, values: &'a [f32] },
    /// A kind this module doesn't know, or a known one without its bounds
    Unknown { kind: PathType, bounds: Option<Rect>, values: &'a [f32] },
}

impl PathMetadata {
    pub fn shape(&self) -> Shape<'_> {
        let v = &self.values[..];
        let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
        match (self.kind, self.bounds) {
            (None | Some(PathType::Bezier), _) => Shape::Bezier,
            (Some(PathType::Rect), Some(bounds)) => Shape::Rect(bounds),
            (Some(PathType::RoundedRect), Some(bounds)) => {
                Shape::RoundedRect { bounds, radii: [at(0), at(1), at(2), at(3)], more: v.get(4..).unwrap_or(&[]) }
            }
            (Some(PathType::Ellipse), Some(bounds)) => Shape::Ellipse {
                bounds,
                rx: v.first().copied().unwrap_or(bounds.w / 2.0),
                ry: v.get(1).copied().unwrap_or(bounds.h / 2.0),
            },
            (Some(PathType::ArcSweep), bounds) => Shape::ArcSweep { bounds, values: v },
            (Some(kind), bounds) => Shape::Unknown { kind, bounds, values: v },
        }
    }
}

/// An outline in its node's local space, the shape within
/// `[0, paint_size]`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub fill_rule: Option<WindingRule>,
    /// The commands, or of a path that came with only its analytic shape,
    /// that
    pub outline: Outline,
    pub metadata: Option<PathMetadata>,
    /// Key of the worker's path cache. Later frames send only the hash
    pub content_hash: Option<u64>,
    pub extra: Extra,
}

impl Path {
    /// A hash of its outline: Figma's own, when it sends one
    pub fn content(&self) -> u64 {
        if let Some(hash) = self.content_hash {
            return hash;
        }
        let Path { fill_rule, outline, metadata, content_hash: _, extra } = self;
        let mut hasher = Mixer::new();
        (fill_rule, metadata.is_some(), extra.len()).hash(&mut hasher);
        if let Some(PathMetadata { kind, values, bounds, extra }) = metadata {
            (kind, values.len(), bits(bounds.map(|at| [at.x, at.y, at.w, at.h])), extra.len()).hash(&mut hasher);
            hash_floats(&mut hasher, values);
            hash_extra(&mut hasher, extra);
        }
        hash_extra(&mut hasher, extra);
        for verb in outline.verbs() {
            hasher.write_u8(*verb as u8);
        }
        let points = outline.points();
        // SAFETY: a `Point` is two f32s
        hash_floats(&mut hasher, unsafe { std::slice::from_raw_parts(points.as_ptr().cast::<f32>(), points.len() * 2) });
        hasher.finish()
    }

    fn fill_type(&self) -> skia_safe::PathFillType {
        match self.fill_rule {
            Some(WindingRule::Odd) => skia_safe::PathFillType::EvenOdd,
            _ => skia_safe::PathFillType::Winding,
        }
    }

    /// Makes `outline` of the analytic shape
    fn shape_outline(&mut self) {
        let mut b = skia_safe::PathBuilder::new_with_fill_type(self.fill_type());
        match self.metadata.as_ref().map(PathMetadata::shape) {
            Some(Shape::Rect(r)) => {
                b.add_rect(r.to_skia(), None, None);
            }
            Some(Shape::RoundedRect { bounds, radii, .. }) => {
                let radii = radii.map(|r| skia_safe::Vector::new(r, r));
                b.add_rrect(skia_safe::RRect::new_rect_radii(bounds.to_skia(), &radii), None, None);
            }
            Some(Shape::Ellipse { bounds, .. }) => {
                b.add_oval(bounds.to_skia(), None, None);
            }
            _ => {}
        }
        self.outline = Outline::new(b.detach());
    }
}

/// A path's commands while it's read, kept for the next
#[derive(Default)]
struct Commands {
    verbs: Vec<PathVerb>,
    points: Vec<Point>,
}

impl Commands {
    /// Reads Figma's path blob: an opcode byte, then little-endian f32
    /// coordinates. 0 close, 1 move, 2 line, 3 quad, 4 cubic
    fn read(&mut self, b: &[u8]) -> R<()> {
        self.verbs.clear();
        self.points.clear();
        let f = |at: usize| f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let mut q = 0;
        while q < b.len() {
            let (verb, n) = match b[q] {
                0 => (PathVerb::Close, 0),
                1 => (PathVerb::Move, 1),
                2 => (PathVerb::Line, 1),
                3 => (PathVerb::Quad, 2),
                4 => (PathVerb::Cubic, 3),
                op => return Err(format!("unknown path opcode {op} at offset {q} of a path")),
            };
            q += 1;
            if q + n * 8 > b.len() {
                return Err("a path's commands end in the middle of a command".into());
            }
            for _ in 0..n {
                self.points.push(Point::new(f(q), f(q + 4)));
                q += 8;
            }
            self.verbs.push(verb);
        }
        Ok(())
    }

    fn path(&self, fill: skia_safe::PathFillType) -> skia_safe::Path {
        // Each contour starts with one move, as Skia takes them as they are
        let mut last = PathVerb::Close;
        let whole = self.verbs.iter().all(|&verb| {
            let follows = (verb == PathVerb::Move) == (last == PathVerb::Close);
            last = verb;
            follows
        });
        if whole && last != PathVerb::Move {
            let path = skia_safe::Path::raw(&self.points, &self.verbs, &[], fill, None);
            if path.count_verbs() == self.verbs.len() {
                return path;
            }
        }
        self.built(fill)
    }

    fn built(&self, fill: skia_safe::PathFillType) -> skia_safe::Path {
        let mut b = skia_safe::PathBuilder::new_with_fill_type(fill);
        b.inc_reserve(self.points.len(), self.verbs.len(), 0);
        let mut points = &self.points[..];
        for verb in &self.verbs {
            let used = match verb {
                PathVerb::Close => {
                    b.close();
                    0
                }
                PathVerb::Move => {
                    b.move_to(points[0]);
                    1
                }
                PathVerb::Quad => {
                    b.quad_to(points[0], points[1]);
                    2
                }
                PathVerb::Cubic => {
                    b.cubic_to(points[0], points[1], points[2]);
                    3
                }
                _ => {
                    b.line_to(points[0]);
                    1
                }
            };
            points = &points[used..];
        }
        b.detach()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glyph {
    /// Unit-em outline, y up. Placed by `translate(position) ·
    /// scale(font_size, -font_size) · rotate(rotation)` in node space
    pub path: Option<Arc<Path>>,
    /// Baseline origin in node space
    pub position: Option<Vector>,
    pub font_size: Option<f32>,
    pub rotation: Option<f32>,
    pub style_id: Option<i32>,
    pub emoji_paints: Vec<Arc<Paint>>,
    pub preserve_fractional_y: bool,
    pub extra: Extra,
}

impl Mix for Glyph {
    fn mix(&self, hasher: &mut Mixer) {
        let Glyph { path, position, font_size, rotation, style_id, emoji_paints, preserve_fractional_y, extra } = self;
        path.as_deref().map(Path::content).hash(hasher);
        let [x, y] = position.unwrap_or([f32::NAN; 2]);
        hash_floats(hasher, &[x, y, font_size.unwrap_or(f32::NAN), rotation.unwrap_or(f32::NAN)]);
        (style_id, preserve_fractional_y).hash(hasher);
        emoji_paints.mix(hasher);
        hash_extra(hasher, extra);
    }
}

/// A path and the paints filling it, bottom first
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    pub path: Option<Arc<Path>>,
    pub paints: Box<[Arc<Paint>]>,
    /// A hash of a text fill's glyphs, 0 for none, which only say whether
    /// it changed: its path already holds the laid out outline
    pub glyphs: u64,
    pub extra: Extra,
}

impl Geometry {
    /// Makes emoji image fills of a node `size` big: each comes as the box of
    /// its glyph, from the bottom left along the bottom, turned with the text
    fn fill_with_emoji(&mut self, size: Vector) {
        if !self.paints.iter().any(|paint| paint.kind == Some(PaintType::Emoji)) {
            return;
        }
        let Some(&[from, right, _, top, ..]) = self.path.as_ref().map(|path| path.outline.points()) else { return };
        let mut unit = skia_safe::Matrix::scale((1.0 / size[0].max(1e-3), 1.0 / size[1].max(1e-3)));
        unit.pre_concat(&skia_safe::Matrix::new_all(right.x - from.x, from.x - top.x, top.x, right.y - from.y, from.y - top.y, top.y, 0.0, 0.0, 1.0));
        let Some(unit) = unit.invert() else { return };
        let transform = [unit.scale_x(), unit.skew_x(), unit.translate_x(), unit.skew_y(), unit.scale_y(), unit.translate_y()];
        for paint in self.paints.iter_mut().filter(|paint| paint.kind == Some(PaintType::Emoji)) {
            *paint = Arc::new(Paint { kind: Some(PaintType::Image), image_scale_mode: Some(ImageScaleMode::Stretch), transform: Some(transform), ..Paint::clone(paint) });
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlyphGeometry {
    pub glyphs: Vec<Glyph>,
    pub paints: Vec<Arc<Paint>>,
    pub extra: Extra,
}

/// A stroke for the GPU to expand, used instead of an outlined path when
/// `tags`, `data` and `half_width` are all set
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrokeRecipe {
    pub tags: Vec<u8>,
    pub data: Vec<f32>,
    pub half_width: Option<f32>,
    pub miter_limit: Option<f32>,
    pub cap_extent: Option<f32>,
    pub cap_breadth: Option<f32>,
    pub cap: Option<u8>,
    pub join: Option<u8>,
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlassCorner {
    pub rect_size: Vector,
    pub corner_radii: Vec<f32>,
    pub corner_smoothings: Vec<f32>,
    pub corner_radii_independent: bool,
    pub extra: Extra,
}

/// A render node. Nodes are immutable: a change to one arrives as new
/// nodes for it and its ancestors. References to other nodes are node ids,
/// looked up with `Forest::get`
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: u32,
    pub op: Op,
    /// GROUP: drawn in order, first at the bottom
    pub children: Box<[u32]>,
    /// The single child of STATIC_TRANSFORM_BINDING, BLEND, BLUR, METADATA
    /// and the effect ops
    pub child: Option<u32>,
    /// STATIC_TRANSFORM_BINDING: concatenated for the child. Drawables: the
    /// node's own transform
    pub transform: Option<Transform>,
    /// The node size paints are normalized by
    pub paint_size: Option<Vector>,
    /// FILL: the path and its paints
    pub geometry: Option<Geometry>,
    /// FILL_STROKE and SCATTER_BRUSH_FILL
    pub fill_geometries: Box<[Geometry]>,
    /// FILL_STROKE: widened outlines, kept inside or outside the fill path
    /// per `stroke_mode`
    pub stroke_geometries: Box<[Geometry]>,
    pub stroke_mode: Option<StrokeMask>,
    pub bg_blur_expansion_for_frame_fill: Option<f32>,
    pub is_created_from_brush: bool,
    pub blend_mode: Option<BlendMode>,
    pub opacity: Option<f32>,
    /// MASK and HARD_MASK_WITH_COLOR: the coverage subtree
    pub alpha_node: Option<u32>,
    /// MASK: the content subtree
    pub color_node: Option<u32>,
    pub mask_op: Option<MaskOpType>,
    /// HARD_MASK_WITH_COLOR: the silhouette's color
    pub color: Option<Color>,
    /// BLUR and GRAIN
    pub radius: Option<f32>,
    /// The fields only effects and rarer ops use
    pub ext: Option<Box<NodeExt>>,
    pub extra: Extra,
}

impl Default for Node {
    fn default() -> Self {
        Node {
            id: 0,
            op: Op::Unknown(0),
            children: Default::default(),
            child: None,
            transform: None,
            paint_size: None,
            geometry: None,
            fill_geometries: Default::default(),
            stroke_geometries: Default::default(),
            stroke_mode: None,
            bg_blur_expansion_for_frame_fill: None,
            is_created_from_brush: false,
            blend_mode: None,
            opacity: None,
            alpha_node: None,
            color_node: None,
            mask_op: None,
            color: None,
            radius: None,
            ext: None,
            extra: Extra::default(),
        }
    }
}

static NO_EXT: LazyLock<NodeExt> = LazyLock::new(NodeExt::default);

impl Node {
    /// `ext`, or all its fields unset
    pub fn ext(&self) -> &NodeExt {
        self.ext.as_deref().unwrap_or(&NO_EXT)
    }

    /// Every node id this node refers to
    pub fn refs(&self) -> impl Iterator<Item = u32> + '_ {
        let ext = self.ext.as_deref().into_iter().flat_map(|e| {
            e.pattern_source_node_id
                .into_iter()
                .chain(e.local_backdrop)
                .chain(e.fill_index)
                .chain(e.spatial_plane_content_id)
                .chain(e.spatial_transform_child_id)
                .chain(e.spatial_composition_child_ids.iter().copied())
        });
        self.children.iter().copied().chain(self.child).chain(self.alpha_node).chain(self.color_node).chain(ext)
    }

    /// The box a background blur stays in. A flat one, as a level line's, is
    /// none to Figma
    pub fn clamped(&self) -> Option<skia_safe::Rect> {
        self.ext().clamp.map(|clamp| clamp.to_skia()).filter(|clamp| !clamp.is_empty())
    }

    fn ext_mut(&mut self) -> &mut NodeExt {
        self.ext.get_or_insert_with(Box::default)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeExt {
    /// BLUR: background blurs sample with edges clamped to this rect
    pub clamp: Option<Rect>,
    pub offset: Option<Vector>,
    pub rounded_rect_info: Option<RoundedRectInfo>,
    pub is_ellipse: bool,
    /// FILL_GLYPHS
    pub painted_glyph_geometry: Option<GlyphGeometry>,
    /// MASK(INNER_SHADOW): the shadow color
    pub inner_shadow_fill: Option<Color>,
    pub inner_shadow_alpha_requires_hard_mask: bool,
    pub blur_op_type: Option<BlurOpType>,
    /// PROGRESSIVE blurs ramp from `start_radius` at `start_offset` to
    /// `radius` at `end_offset`, in node space
    pub start_offset: Option<Vector>,
    pub end_offset: Option<Vector>,
    pub start_radius: Option<f32>,
    /// SCATTER_BRUSH_FILL and RADIAL_REPETITION metadata
    pub instance_transforms: Vec<Transform>,
    pub noise_size: Option<Vector>,
    pub clip_to_shape: bool,
    pub center_point: Option<Vector>,
    pub seed: Option<u32>,
    pub noise_type: Option<NoiseType>,
    pub density: Option<f32>,
    pub noise_color: Option<Color>,
    pub secondary_noise_color: Option<Color>,
    pub blur_radius: Option<f32>,
    pub splay: Option<f32>,
    pub refraction_intensity: Option<f32>,
    pub refraction_distance: Option<f32>,
    pub tint_color: Option<Color>,
    pub light_intensity: Option<f32>,
    pub light_angle: Option<f32>,
    pub bevel_size: Option<f32>,
    pub chromatic_aberration: Option<f32>,
    pub glass_rect_corner_info: Option<GlassCorner>,
    pub rect_center_point: Option<Vector>,
    /// Despite the name, the effect's source transform in the effect
    /// node's own space. All NaN for shadow blurs
    pub node_to_canvas_space_transform: Option<Transform>,
    /// GLASS: node id of its fill
    pub fill_index: Option<u32>,
    pub metadata_type: Option<MetadataType>,
    pub expanded_bounds: Option<Rect>,
    /// MASK(PATTERN): node id of the pattern's source
    pub pattern_source_node_id: Option<u32>,
    pub custom_effect_textures: Vec<EffectTexture>,
    pub custom_effect_render_target_local_bounds: Option<Rect>,
    pub uses_composited_backdrop: bool,
    pub composite_tile_grid_transform_handling: Option<TransformHandling>,
    pub composite_tile_grid_enable_spatial_reuse_gate: bool,
    pub composite_tile_grid_expand_bounds: bool,
    pub gpu_stroke_recipe: Option<StrokeRecipe>,
    pub spatial_plane_content_id: Option<u32>,
    pub spatial_plane_resets_facing: bool,
    pub spatial_plane_blend_mode: Option<BlendMode>,
    pub spatial_plane_uses_parent_density: bool,
    pub spatial_transform_child_id: Option<u32>,
    /// A 4×4 matrix, 16 values
    pub spatial_transform: Vec<f32>,
    pub spatial_composition_child_ids: Vec<u32>,
    pub volatile_max_transform_scale: Option<f32>,
    /// Node id, despite the name
    pub local_backdrop: Option<u32>,
    pub custom_effect_backdrop_local_bounds: Option<Rect>,
}

// ---------------------------------------------------------------- hashing by bits

/// Hashes all a value holds, numbers by their bits: what a paint or a rare
/// field was written out as text was a kilobyte, and most of the time
/// taking in a change took
pub(super) trait Mix: Sized {
    fn mix(&self, to: &mut Mixer);

    fn mix_all(all: &[Self], to: &mut Mixer) {
        to.write_usize(all.len());
        all.iter().for_each(|one| one.mix(to));
    }
}

macro_rules! mixed_as {
    ($($what:ty: |$it:ident| $of:expr;)*) => {
        $(impl Mix for $what {
            #[inline]
            fn mix(&self, to: &mut Mixer) {
                let $it = self;
                $of.hash(to);
            }
        })*
    };
}

mixed_as! {
    bool: |it| it;
    i32: |it| it;
    u32: |it| it;
    i64: |it| it;
    u64: |it| it;
    f32: |it| it.to_bits();
    String: |it| it;
    Path: |it| it.content();
}

impl Mix for u8 {
    fn mix(&self, to: &mut Mixer) {
        to.write_u8(*self);
    }

    fn mix_all(all: &[Self], to: &mut Mixer) {
        to.write(all);
    }
}

impl Mix for Extra {
    fn mix(&self, to: &mut Mixer) {
        to.write_usize(self.len());
        hash_extra(to, self);
    }
}

impl<T: Mix> Mix for Option<T> {
    #[inline]
    fn mix(&self, to: &mut Mixer) {
        to.write_u8(self.is_some() as u8);
        if let Some(one) = self {
            one.mix(to);
        }
    }
}

impl<T: Mix, const N: usize> Mix for [T; N] {
    #[inline]
    fn mix(&self, to: &mut Mixer) {
        self.iter().for_each(|one| one.mix(to));
    }
}

impl<T: Mix> Mix for Vec<T> {
    fn mix(&self, to: &mut Mixer) {
        T::mix_all(self, to);
    }
}

impl<T: Mix> Mix for Arc<T> {
    fn mix(&self, to: &mut Mixer) {
        (**self).mix(to);
    }
}

/// With every field, as one left out doesn't compile
macro_rules! mixed {
    ($name:ident { $($field:ident),* $(,)? }) => {
        impl Mix for $name {
            fn mix(&self, to: &mut Mixer) {
                let $name { $($field),* } = self;
                $($field.mix(to);)*
            }
        }
    };
}

mixed!(Color { r, g, b, a });
mixed!(Rect { x, y, w, h });
mixed!(Guid { session_id, local_id });
mixed!(RoundedRectInfo { top_left, top_right, bottom_left, bottom_right, corner_smoothing });
mixed!(ColorAdjust { tint, vibrance, shadows, highlights, exposure, temperature, contrast });
mixed!(ColorStop { color, position });
mixed!(Gradient { kind, stops, extra });
mixed!(Image { hash, extra });
mixed!(EmojiId { code_points, image_set, extra });
mixed!(ChainEntry { code_component_id, params_json, occurrence_id, timeline_offset_us, playback_duration_us, start_time_us, use_backdrop_input, extra });
mixed!(EffectTexture { instance_id, intra_layer_chain, dispatch_revision, node_guid, initial_texture_fallback_instance_id, extra });
mixed!(Paint {
    kind, blend_mode, opacity, color, transform, gradient, thumbnail, image, filter_color_adjust, image_scale_mode, image_rotation_deg,
    image_scaling_factor, original_image_width, original_image_height, colorspace_conversion, emoji_id, pattern_source_node_id, pattern_tile_type,
    pattern_horizontal_alignment, pattern_vertical_alignment, pattern_scale, pattern_spacing, pattern_source_absolute_bounds, custom_effect_texture,
    video_node_id, interpolation_color_space, interpolation_hue_method, gradient_color_profile, media_generation, video_fill_paint_id,
    html_canvas_epoch, html_canvas_registration_id, extra,
});
mixed!(GlyphGeometry { glyphs, paints, extra });
mixed!(StrokeRecipe { tags, data, half_width, miter_limit, cap_extent, cap_breadth, cap, join, extra });
mixed!(GlassCorner { rect_size, corner_radii, corner_smoothings, corner_radii_independent, extra });
mixed!(NodeExt {
    clamp, offset, rounded_rect_info, is_ellipse, painted_glyph_geometry, inner_shadow_fill, inner_shadow_alpha_requires_hard_mask, blur_op_type,
    start_offset, end_offset, start_radius, instance_transforms, noise_size, clip_to_shape, center_point, seed, noise_type, density, noise_color,
    secondary_noise_color, blur_radius, splay, refraction_intensity, refraction_distance, tint_color, light_intensity, light_angle, bevel_size,
    chromatic_aberration, glass_rect_corner_info, rect_center_point, node_to_canvas_space_transform, fill_index, metadata_type, expanded_bounds,
    pattern_source_node_id, custom_effect_textures, custom_effect_render_target_local_bounds, uses_composited_backdrop,
    composite_tile_grid_transform_handling, composite_tile_grid_enable_spatial_reuse_gate, composite_tile_grid_expand_bounds, gpu_stroke_recipe,
    spatial_plane_content_id, spatial_plane_resets_facing, spatial_plane_blend_mode, spatial_plane_uses_parent_density, spatial_transform_child_id,
    spatial_transform, spatial_composition_child_ids, volatile_max_transform_scale, local_backdrop, custom_effect_backdrop_local_bounds,
});

// ---------------------------------------------------------------- resident scene

/// A map keyed by numbers: node ids, path hashes or tiles. They need no protection from
/// crafted keys, and SipHash was a fifth of a large frame's decode time
pub type IdMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;
pub type IdSet<K> = std::collections::HashSet<K, BuildHasherDefault<IdHasher>>;

#[derive(Clone, Copy, Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_u16(&mut self, n: u16) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// Hashes what nodes draw. What's hashed is mostly numbers a few bytes long,
/// which SipHash takes many times as long over, and needs no protection from
/// crafted ones either
#[derive(Clone, Copy)]
pub struct Mixer(u64);

impl Default for Mixer {
    fn default() -> Self {
        Mixer(0x9e37_79b9_7f4a_7c15)
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Hasher for Mixer {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, left) = bytes.as_chunks::<8>();
        for word in words {
            self.write_u64(u64::from_le_bytes(*word));
        }
        let mut last = [0; 8];
        last[..left.len()].copy_from_slice(left);
        self.write_u64(u64::from_le_bytes(last));
        self.write_u64(bytes.len() as u64);
    }

    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_u16(&mut self, n: u16) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    /// Both halves of the product, so every bit in counts in every one out
    #[inline]
    fn write_u64(&mut self, n: u64) {
        let product = u128::from(self.0 ^ n) * 0xa076_1d64_78bd_642f_u128;
        self.0 = (product as u64 ^ (product >> 64) as u64).wrapping_add(0xe703_7ed1_a0b4_28db);
    }
}

/// The scene a render worker holds: every node it has been sent and not
/// told to release, and the paths of those, by content hash
#[derive(Default)]
pub struct Forest {
    pub nodes: IdMap<u32, Arc<Node>>,
    pub paths: IdMap<u64, Arc<Path>>,
    /// Those that text has, whose nodes here hold only the outline laid out
    /// of them. Kept as long as the page, as there are few
    glyphs: IdSet<u64>,
    /// How many paths there were once those no node has were last let go of
    swept: usize,
    /// Figma sent only the hash of one let go of, so none are anymore, with
    /// another whole scene neither
    relied: bool,
}

const NOT_THERE: &str = "sent as its hash only and isn't cached";

/// Paths there may be more of, and a quarter of all, before those no node
/// has anymore are looked for
const PATHS_MORE: usize = 1 << 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Ids of the nodes this frame added, in the order they came
    pub new_nodes: Vec<u32>,
    pub consumed: usize,
    /// The last node in the frame, the root it draws from
    pub root: Option<u32>,
    pub paths: usize,
    /// Paths sent as only their hash and taken from the cache
    pub path_stubs: usize,
    pub paints: usize,
    pub external_refs: usize,
    /// Released ids that were resident
    pub released: usize,
}

impl Forest {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: u32) -> Option<&Arc<Node>> {
        self.nodes.get(&id)
    }

    pub fn relied(&self) -> bool {
        self.relied
    }

    /// Lets go of paths no node has anymore
    pub fn sweep(&mut self) {
        if !self.relied {
            self.paths.retain(|hash, path| Arc::strong_count(path) > 1 || self.glyphs.contains(hash));
        }
        self.swept = self.paths.len();
    }

    /// Drops everything, the path cache too, as for a new render worker
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.paths.clear();
    }

    /// Applies one frame's forest. `update_mode` 0 is a full scene and
    /// replaces the resident nodes, and the paths, as in every recording
    /// Figma sent all of those again with it. In other frames none of the
    /// 2,367 it sent only the hash of was one no node had anymore, and all 55
    /// that came back after, up to 70 s later, came whole. Should one ever
    /// not, see `Forest::relied`. `released` is the
    /// frame's `releasedNodeIds`, applied after the frame. On an error
    /// nothing changes but the path cache
    pub fn apply(&mut self, bytes: &[u8], update_mode: u32, released: &[u32], schema: &Schema) -> Result<Applied, String> {
        let previous = (update_mode == 0).then(|| std::mem::take(&mut self.nodes));
        if let Some(previous) = &previous {
            self.nodes.reserve(previous.len());
        }
        let mut paths = (update_mode == 0 && !self.relied).then(|| std::mem::take(&mut self.paths));
        let mut frame = Frame {
            rd: Reader::new(bytes),
            s: schema,
            nodes: &mut self.nodes,
            cache: &mut self.paths,
            before: paths.as_ref(),
            paths: Vec::new(),
            glyphs: Vec::new(),
            paints: Vec::new(),
            new_nodes: Vec::new(),
            pattern_refs: Vec::new(),
            commands: Commands::default(),
            root: None,
            stubs: 0,
            external: 0,
        };
        let result = frame.run();
        let glyphs = std::mem::take(&mut frame.glyphs);
        let glyphs = frame.paths.iter().zip(glyphs).filter(|(_, of)| *of).filter_map(|(path, _)| path.content_hash);
        if paths.is_some() && result.is_ok() {
            self.glyphs.clear();
        }
        self.glyphs.extend(glyphs);
        let mut applied = Applied {
            consumed: frame.rd.p,
            root: frame.root,
            paths: frame.paths.len(),
            path_stubs: frame.stubs,
            paints: frame.paints.len(),
            external_refs: frame.external,
            new_nodes: std::mem::take(&mut frame.new_nodes),
            released: 0,
        };
        drop(frame);
        if let Err(e) = result {
            if let Some(paths) = paths.take() {
                paths.into_iter().for_each(|(hash, path)| _ = self.paths.entry(hash).or_insert(path));
            }
            match previous {
                Some(previous) => self.nodes = previous,
                None => {
                    self.relied |= e.contains(NOT_THERE);
                    for id in &applied.new_nodes {
                        self.nodes.remove(id);
                    }
                }
            }
            return Err(e);
        }
        for id in released {
            if self.nodes.remove(id).is_some() {
                applied.released += 1;
            }
        }
        // Every page looked at and every step of a shape resized left its
        // paths behind for as long as the file was open
        if update_mode == 0 {
            self.swept = self.paths.len();
        } else if self.paths.len() > self.swept + self.swept / 4 + PATHS_MORE {
            self.sweep();
        }
        Ok(applied)
    }
}

struct Frame<'a> {
    rd: Reader<'a>,
    s: &'a Schema,
    nodes: &'a mut IdMap<u32, Arc<Node>>,
    cache: &'a mut IdMap<u64, Arc<Path>>,
    /// Those there were before a full scene, should it have only the hash
    /// of one
    before: Option<&'a IdMap<u64, Arc<Path>>>,
    paths: Vec<Arc<Path>>,
    /// Which of those are glyphs' of text
    glyphs: Vec<bool>,
    paints: Vec<Arc<Paint>>,
    new_nodes: Vec<u32>,
    pattern_refs: Vec<u32>,
    commands: Commands,
    root: Option<u32>,
    stubs: usize,
    external: usize,
}

impl<'a> Frame<'a> {
    fn run(&mut self) -> R<()> {
        // Nothing on the page, or nothing new
        if self.rd.b.is_empty() {
            return Ok(());
        }
        self.resources(self.s.bind.root)?;
        if self.rd.p != self.rd.b.len() {
            return Err(format!("{} bytes left over after the forest", self.rd.b.len() - self.rd.p));
        }
        for id in &self.pattern_refs {
            if !self.nodes.contains_key(id) {
                return Err(format!("a paint's pattern source node {id} isn't resident"));
            }
        }
        Ok(())
    }

    // Generic Kiwi

    fn skip(&mut self, ty: Type, array: bool) -> R<()> {
        if array {
            let n = self.rd.uint()? as usize;
            if ty == Type::Byte {
                self.rd.take(n)?;
            } else {
                for _ in 0..n {
                    self.skip(ty, false)?;
                }
            }
            return Ok(());
        }
        match ty {
            Type::Bool | Type::Byte => {
                self.rd.take(1)?;
            }
            Type::Int | Type::Uint => {
                self.rd.uint()?;
            }
            Type::Float => {
                self.rd.float()?;
            }
            Type::String => {
                self.rd.string_bytes()?;
            }
            Type::Int64 | Type::Uint64 => {
                self.rd.uint64()?;
            }
            Type::Def(d) => {
                let s = self.s;
                let def = &s.defs[d as usize];
                match def.kind {
                    DefKind::Enum => {
                        self.rd.uint()?;
                    }
                    DefKind::Struct => {
                        for f in &def.fields {
                            self.skip(f.ty, f.array)?;
                        }
                    }
                    DefKind::Message => loop {
                        let at = self.rd.p;
                        let id = self.rd.uint()?;
                        if id == 0 {
                            break;
                        }
                        let f = def.field(id).ok_or_else(|| unknown_field(def, id, at))?;
                        self.skip(f.ty, f.array)?;
                    },
                }
            }
        }
        Ok(())
    }

    fn value(&mut self, ty: Type, array: bool) -> R<Value> {
        if array {
            let n = self.rd.uint()? as usize;
            if ty == Type::Byte {
                return Ok(Value::Bytes(self.rd.take(n)?.to_vec()));
            }
            let mut v = Vec::with_capacity(reserve::<Value>(n, self.rd.remaining()));
            for _ in 0..n {
                v.push(self.value(ty, false)?);
            }
            return Ok(Value::Array(v));
        }
        Ok(match ty {
            Type::Bool => Value::Bool(self.rd.byte()? != 0),
            Type::Byte => Value::Byte(self.rd.byte()?),
            Type::Int => Value::Int(self.rd.int()?),
            Type::Uint => Value::Uint(self.rd.uint()?),
            Type::Float => Value::Float(self.rd.float()?),
            Type::String => Value::String(String::from_utf8_lossy(self.rd.string_bytes()?).into_owned()),
            Type::Int64 => Value::Int64(self.rd.int64()?),
            Type::Uint64 => Value::Uint64(self.rd.uint64()?),
            Type::Def(d) => {
                let s = self.s;
                let def = &s.defs[d as usize];
                match def.kind {
                    DefKind::Enum => {
                        let value = self.rd.uint()?;
                        Value::Enum { value, name: def.field(value).map(|f| f.name.clone()) }
                    }
                    DefKind::Struct => {
                        let mut fields = Vec::with_capacity(def.fields.len());
                        for f in &def.fields {
                            fields.push((f.name.clone(), self.value(f.ty, f.array)?));
                        }
                        Value::Record(fields)
                    }
                    DefKind::Message => {
                        let mut fields = Vec::new();
                        loop {
                            let at = self.rd.p;
                            let id = self.rd.uint()?;
                            if id == 0 {
                                break;
                            }
                            let f = def.field(id).ok_or_else(|| unknown_field(def, id, at))?;
                            fields.push((f.name.clone(), self.value(f.ty, f.array)?));
                        }
                        Value::Record(fields)
                    }
                }
            }
        })
    }

    /// Calls `f` for each field of a struct or message, with its binding
    #[inline]
    fn record(&mut self, plan: u32, mut f: impl FnMut(&mut Self, &'a Member) -> R<()>) -> R<()> {
        let s = self.s;
        let plan = &s.bind.plans[plan as usize];
        let def = &s.defs[plan.def as usize];
        if def.kind == DefKind::Message {
            loop {
                let at = self.rd.p;
                let id = self.rd.uint()?;
                if id == 0 {
                    return Ok(());
                }
                let i = def.index.get(id).ok_or_else(|| unknown_field(def, id, at))?;
                f(self, &plan.members[i])?;
            }
        }
        for m in &plan.members {
            f(self, m)?;
        }
        Ok(())
    }

    fn keep(&mut self, m: &Member, extra: &mut Extra) -> R<()> {
        let s = self.s;
        let name = s.defs[m.def as usize].fields[m.field as usize].name.clone();
        let v = self.value(m.ty, m.array)?;
        extra.push((name, v));
        Ok(())
    }

    fn array<T>(&mut self, mut f: impl FnMut(&mut Self) -> R<T>) -> R<Vec<T>> {
        let n = self.rd.uint()? as usize;
        let mut v = Vec::with_capacity(reserve::<T>(n, self.rd.remaining()));
        for _ in 0..n {
            v.push(f(self)?);
        }
        Ok(v)
    }

    // Numbers, converted from whatever numeric type the schema has

    fn u64_of(&mut self, ty: Type) -> R<u64> {
        Ok(match ty {
            Type::Uint => self.rd.uint()? as u64,
            Type::Uint64 => self.rd.uint64()?,
            Type::Int => self.rd.int()? as u64,
            Type::Int64 => self.rd.int64()? as u64,
            Type::Bool | Type::Byte => self.rd.byte()? as u64,
            Type::Float => self.rd.float()? as u64,
            _ => return Err(format!("{ty:?} isn't a number")),
        })
    }

    #[inline]
    fn u32_of(&mut self, ty: Type) -> R<u32> {
        match ty {
            Type::Uint => self.rd.uint(),
            _ => self.u64_of(ty).map(|v| v as u32),
        }
    }

    fn i32_of(&mut self, ty: Type) -> R<i32> {
        match ty {
            Type::Int => self.rd.int(),
            Type::Float => Ok(self.rd.float()? as i32),
            _ => self.u64_of(ty).map(|v| v as i32),
        }
    }

    #[inline]
    fn f32_of(&mut self, ty: Type) -> R<f32> {
        match ty {
            Type::Float => self.rd.float(),
            Type::Int => Ok(self.rd.int()? as f32),
            Type::Int64 => Ok(self.rd.int64()? as f32),
            _ => self.u64_of(ty).map(|v| v as f32),
        }
    }

    fn bool_of(&mut self, ty: Type) -> R<bool> {
        match ty {
            Type::Float => Ok(self.rd.float()? != 0.0),
            _ => self.u64_of(ty).map(|v| v != 0),
        }
    }

    fn en<E: KiwiEnum>(&mut self, m: &Member) -> R<E> {
        let v = self.rd.uint()?;
        Ok(enum_of(&self.s.bind.enums[m.sub as usize], v))
    }

    fn f32s(&mut self, ty: Type) -> R<Vec<f32>> {
        self.array(|fr| fr.f32_of(ty))
    }

    fn u32s(&mut self, ty: Type) -> R<Vec<u32>> {
        self.array(|fr| fr.u32_of(ty))
    }

    fn string(&mut self) -> R<String> {
        Ok(String::from_utf8_lossy(self.rd.string_bytes()?).into_owned())
    }

    /// A struct of numbers into an array, by member name, unset members
    /// keeping `out`'s values
    fn nums<T, const K: usize>(&mut self, plan: u32, mut out: [T; K], read: fn(&mut Self, Type) -> R<T>) -> R<[T; K]> {
        self.record(plan, |fr, m| match out.get_mut(m.slot as usize) {
            Some(slot) => {
                *slot = read(fr, m.ty)?;
                Ok(())
            }
            None => fr.skip(m.ty, m.array),
        })?;
        Ok(out)
    }

    fn affine(&mut self, m: &Member) -> R<Transform> {
        self.nums(m.sub, IDENTITY, Self::f32_of)
    }

    fn vector(&mut self, m: &Member) -> R<Vector> {
        self.nums(m.sub, [0.0; 2], Self::f32_of)
    }

    fn color(&mut self, m: &Member) -> R<Color> {
        let [r, g, b, a] = self.nums(m.sub, [0.0; 4], Self::f32_of)?;
        let [r, g, b] = [r, g, b].map(halves_down);
        Ok(Color { r, g, b, a })
    }

    fn rect(&mut self, m: &Member) -> R<Rect> {
        let [x, y, w, h] = self.nums(m.sub, [0.0; 4], Self::f32_of)?;
        Ok(Rect { x, y, w, h })
    }

    fn guid(&mut self, m: &Member) -> R<Guid> {
        let [session_id, local_id] = self.nums(m.sub, [0; 2], Self::u32_of)?;
        Ok(Guid { session_id, local_id })
    }

    fn rounded_rect(&mut self, m: &Member) -> R<RoundedRectInfo> {
        let [top_left, top_right, bottom_left, bottom_right, corner_smoothing] = self.nums(m.sub, [0.0; 5], Self::f32_of)?;
        Ok(RoundedRectInfo { top_left, top_right, bottom_left, bottom_right, corner_smoothing })
    }

    fn color_adjust(&mut self, m: &Member) -> R<ColorAdjust> {
        let [tint, vibrance, shadows, highlights, exposure, temperature, contrast] = self.nums(m.sub, [0.0; 7], Self::f32_of)?;
        Ok(ColorAdjust { tint, vibrance, shadows, highlights, exposure, temperature, contrast })
    }

    fn path_ref(&self, i: u32) -> R<Arc<Path>> {
        self.paths.get(i as usize).cloned().ok_or_else(|| format!("path index {i} is out of range, the frame has {} paths", self.paths.len()))
    }

    /// A path of text, see `Forest::glyphs`
    fn glyph_ref(&mut self, i: u32) -> R<Arc<Path>> {
        let path = self.path_ref(i)?;
        self.glyphs.resize(self.paths.len(), false);
        self.glyphs[i as usize] = true;
        Ok(path)
    }

    fn paint_ref(&self, i: u32) -> R<Arc<Paint>> {
        self.paints.get(i as usize).cloned().ok_or_else(|| format!("paint index {i} isn't decoded yet, {} paints so far", self.paints.len()))
    }

    fn paths_of(&mut self, ty: Type) -> R<Vec<Arc<Path>>> {
        self.array(|fr| {
            let i = fr.u32_of(ty)?;
            fr.path_ref(i)
        })
    }

    fn paints_of(&mut self, ty: Type) -> R<Vec<Arc<Paint>>> {
        self.array(|fr| {
            let i = fr.u32_of(ty)?;
            fr.paint_ref(i)
        })
    }

    // The forest

    fn resources(&mut self, plan: u32) -> R<()> {
        // Nodes resolve path indices as they're decoded, so if resources
        // come before paths they're decoded once paths have been
        let mut paths_seen = false;
        let mut deferred: Option<(usize, &'a Member)> = None;
        self.record(plan, |fr, m| match ResourcesS::of(m) {
            Some(ResourcesS::Paths) => {
                fr.path_table(m.sub)?;
                paths_seen = true;
                Ok(())
            }
            Some(ResourcesS::Resources) if !paths_seen => {
                deferred = Some((fr.rd.p, m));
                fr.skip(m.ty, m.array)
            }
            Some(ResourcesS::Resources) => fr.resource_list(m.sub),
            None => fr.skip(m.ty, m.array),
        })?;
        if let Some((at, m)) = deferred {
            let end = self.rd.p;
            self.rd.p = at;
            self.resource_list(m.sub)?;
            self.rd.p = end;
        }
        Ok(())
    }

    fn path_table(&mut self, plan: u32) -> R<()> {
        let n = self.rd.uint()? as usize;
        self.paths.reserve(reserve::<Arc<Path>>(n, self.rd.remaining()));
        for _ in 0..n {
            let at = self.rd.p;
            let (path, has_commands) = self.path(plan)?;
            // A path with neither commands nor metadata is a stub if the cache
            // has its hash, whatever else a newer build sends with it, so an
            // empty path never takes a cached one's place
            let bare = !has_commands && path.metadata.is_none();
            let cached = path.content_hash.filter(|_| bare).and_then(|hash| {
                if let Some(path) = self.before.and_then(|before| before.get(&hash)) {
                    self.cache.entry(hash).or_insert_with(|| path.clone());
                }
                self.cache.get(&hash).cloned()
            });
            let stub = bare && path.fill_rule.is_none() && path.extra.is_empty();
            let path = match (cached, stub, path.content_hash) {
                (Some(cached), _, _) => {
                    self.stubs += 1;
                    cached
                }
                (None, true, Some(hash)) => return Err(format!("path {hash:016x} at byte {at} was {NOT_THERE}")),
                // One that's there already stays the one, or a node could have
                // a path that's let go of here, being another's as well
                (None, _, Some(hash)) => match self.cache.get(&hash) {
                    Some(same) if **same == path => same.clone(),
                    _ => {
                        let path = Arc::new(path);
                        self.cache.insert(hash, path.clone());
                        path
                    }
                },
                (None, _, None) => Arc::new(path),
            };
            self.paths.push(path);
        }
        Ok(())
    }

    fn resource_list(&mut self, plan: u32) -> R<()> {
        let n = self.rd.uint()?;
        for _ in 0..n {
            self.record(plan, |fr, m| match ResourceS::of(m) {
                Some(ResourceS::Paint) => {
                    let paint = fr.paint(m.sub)?;
                    if let Some(id) = paint.pattern_source_node_id {
                        fr.pattern_refs.push(id);
                    }
                    fr.paints.push(Arc::new(paint));
                    Ok(())
                }
                Some(ResourceS::Node) => fr.node_resource(m.sub),
                None => fr.skip(m.ty, m.array),
            })?;
        }
        Ok(())
    }

    fn node_resource(&mut self, plan: u32) -> R<()> {
        let at = self.rd.p;
        let (node, external) = self.node(plan)?;
        let id = node.id;
        if external {
            if !self.nodes.contains_key(&id) {
                return Err(format!("node {id} at byte {at} refers to a resident node that isn't there"));
            }
            self.external += 1;
        } else {
            if self.nodes.contains_key(&id) {
                return Err(format!("node {id} at byte {at} reuses the id of a resident node"));
            }
            if let Some(r) = node.refs().find(|r| !self.nodes.contains_key(r)) {
                return Err(format!("node {id} at byte {at} refers to node {r}, which isn't resident or earlier in the frame"));
            }
            self.nodes.insert(id, Arc::new(node));
            self.new_nodes.push(id);
        }
        self.root = Some(id);
        Ok(())
    }

    fn path(&mut self, plan: u32) -> R<(Path, bool)> {
        let mut p = Path::default();
        let mut has_commands = false;
        self.record(plan, |fr, m| {
            match PathS::of(m) {
                Some(PathS::WindingRule) => p.fill_rule = Some(fr.en(m)?),
                Some(PathS::Commands) => {
                    let n = fr.rd.uint()? as usize;
                    let at = fr.rd.p;
                    let bytes = fr.rd.take(n)?;
                    fr.commands.read(bytes).map_err(|e| format!("{e}, at byte {at}"))?;
                    has_commands = true;
                }
                Some(PathS::Metadata) => p.metadata = Some(fr.path_metadata(m.sub)?),
                Some(PathS::ContentHash) => p.content_hash = Some(fr.u64_of(m.ty)?),
                None => fr.keep(m, &mut p.extra)?,
            }
            Ok(())
        })?;
        match has_commands && !self.commands.verbs.is_empty() {
            true => p.outline = Outline::new(self.commands.path(p.fill_type())),
            false if p.metadata.is_some() => p.shape_outline(),
            false => {}
        }
        Ok((p, has_commands))
    }

    fn path_metadata(&mut self, plan: u32) -> R<PathMetadata> {
        let mut out = PathMetadata::default();
        self.record(plan, |fr, m| {
            match PathMetadataS::of(m) {
                Some(PathMetadataS::Type) => out.kind = Some(fr.en(m)?),
                Some(PathMetadataS::Values) => out.values = fr.f32s(m.ty)?,
                Some(PathMetadataS::Bounds) => out.bounds = Some(fr.rect(m)?),
                None => fr.keep(m, &mut out.extra)?,
            }
            Ok(())
        })?;
        Ok(out)
    }

    fn paint(&mut self, plan: u32) -> R<Paint> {
        let mut p = Paint::default();
        self.record(plan, |fr, m| {
            use PaintS as S;
            let Some(slot) = S::of(m) else { return fr.keep(m, &mut p.extra) };
            match slot {
                S::Type => p.kind = Some(fr.en(m)?),
                S::BlendMode => p.blend_mode = Some(fr.en(m)?),
                S::Opacity => p.opacity = Some(fr.f32_of(m.ty)?),
                S::Color => p.color = Some(fr.color(m)?),
                S::Transform => p.transform = Some(fr.affine(m)?),
                S::Gradient => p.gradient = Some(fr.gradient(m.sub)?),
                S::Thumbnail => p.thumbnail = Some(fr.image(m.sub)?),
                S::Image => p.image = Some(fr.image(m.sub)?),
                S::FilterColorAdjust => p.filter_color_adjust = Some(fr.color_adjust(m)?),
                S::ImageScaleMode => p.image_scale_mode = Some(fr.en(m)?),
                S::ImageRotationDeg => p.image_rotation_deg = Some(fr.f32_of(m.ty)?),
                S::ImageScalingFactor => p.image_scaling_factor = Some(fr.f32_of(m.ty)?),
                S::OriginalImageWidth => p.original_image_width = Some(fr.i32_of(m.ty)?),
                S::OriginalImageHeight => p.original_image_height = Some(fr.i32_of(m.ty)?),
                S::ColorspaceConversion => p.colorspace_conversion = Some(fr.en(m)?),
                S::EmojiId => p.emoji_id = Some(fr.emoji_id(m.sub)?),
                S::PatternSourceNodeId => p.pattern_source_node_id = Some(fr.u32_of(m.ty)?),
                S::PatternTileType => p.pattern_tile_type = Some(fr.en(m)?),
                S::PatternHorizontalAlignment => p.pattern_horizontal_alignment = Some(fr.en(m)?),
                S::PatternVerticalAlignment => p.pattern_vertical_alignment = Some(fr.en(m)?),
                S::PatternScale => p.pattern_scale = Some(fr.f32_of(m.ty)?),
                S::PatternSpacing => p.pattern_spacing = Some(fr.vector(m)?),
                S::PatternSourceAbsoluteBounds => p.pattern_source_absolute_bounds = Some(fr.rect(m)?),
                S::CustomEffectTexture => p.custom_effect_texture = Some(fr.effect_texture(m.sub)?),
                S::VideoNodeId => p.video_node_id = Some(fr.guid(m)?),
                S::InterpolationColorSpace => p.interpolation_color_space = Some(fr.en(m)?),
                S::InterpolationHueMethod => p.interpolation_hue_method = Some(fr.en(m)?),
                S::GradientColorProfile => p.gradient_color_profile = Some(fr.en(m)?),
                S::MediaGeneration => p.media_generation = Some(fr.u64_of(m.ty)?),
                S::VideoFillPaintId => p.video_fill_paint_id = Some(fr.guid(m)?),
                S::HtmlCanvasEpoch => p.html_canvas_epoch = Some(fr.u64_of(m.ty)?),
                S::HtmlCanvasRegistrationId => p.html_canvas_registration_id = Some(fr.u64_of(m.ty)?),
            }
            Ok(())
        })?;
        Ok(p)
    }

    fn gradient(&mut self, plan: u32) -> R<Gradient> {
        let mut g = Gradient::default();
        self.record(plan, |fr, m| {
            match GradientS::of(m) {
                Some(GradientS::Type) => g.kind = Some(fr.en(m)?),
                Some(GradientS::Stops) => g.stops = fr.array(|fr| fr.color_stop(m.sub))?,
                None => fr.keep(m, &mut g.extra)?,
            }
            Ok(())
        })?;
        Ok(g)
    }

    fn color_stop(&mut self, plan: u32) -> R<ColorStop> {
        let mut stop = ColorStop::default();
        self.record(plan, |fr, m| {
            match ColorStopS::of(m) {
                Some(ColorStopS::Color) => stop.color = fr.color(m)?,
                Some(ColorStopS::Position) => stop.position = fr.f32_of(m.ty)?,
                None => fr.skip(m.ty, m.array)?,
            }
            Ok(())
        })?;
        Ok(stop)
    }

    fn image(&mut self, plan: u32) -> R<Image> {
        let mut image = Image::default();
        self.record(plan, |fr, m| {
            match ImageS::of(m) {
                Some(ImageS::Hash) => {
                    let n = fr.rd.uint()? as usize;
                    image.hash = fr.rd.take(n)?.to_vec();
                }
                None => fr.keep(m, &mut image.extra)?,
            }
            Ok(())
        })?;
        Ok(image)
    }

    fn emoji_id(&mut self, plan: u32) -> R<EmojiId> {
        let mut e = EmojiId::default();
        self.record(plan, |fr, m| {
            match EmojiIdS::of(m) {
                Some(EmojiIdS::CodePoints) => e.code_points = fr.u32s(m.ty)?,
                Some(EmojiIdS::ImageSet) => e.image_set = Some(fr.en(m)?),
                None => fr.keep(m, &mut e.extra)?,
            }
            Ok(())
        })?;
        Ok(e)
    }

    fn effect_texture(&mut self, plan: u32) -> R<EffectTexture> {
        let mut t = EffectTexture::default();
        self.record(plan, |fr, m| {
            match EffectTextureS::of(m) {
                Some(EffectTextureS::InstanceId) => t.instance_id = Some(fr.u32_of(m.ty)?),
                Some(EffectTextureS::IntraLayerChain) => t.intra_layer_chain = fr.array(|fr| fr.chain_entry(m.sub))?,
                Some(EffectTextureS::DispatchRevision) => t.dispatch_revision = Some(fr.u64_of(m.ty)?),
                Some(EffectTextureS::NodeGuid) => t.node_guid = Some(fr.guid(m)?),
                Some(EffectTextureS::InitialTextureFallbackInstanceId) => {
                    t.initial_texture_fallback_instance_id = Some(fr.u32_of(m.ty)?)
                }
                None => fr.keep(m, &mut t.extra)?,
            }
            Ok(())
        })?;
        Ok(t)
    }

    fn chain_entry(&mut self, plan: u32) -> R<ChainEntry> {
        let mut e = ChainEntry::default();
        self.record(plan, |fr, m| {
            match ChainEntryS::of(m) {
                Some(ChainEntryS::CodeComponentId) => e.code_component_id = Some(fr.string()?),
                Some(ChainEntryS::ParamsJson) => e.params_json = Some(fr.string()?),
                Some(ChainEntryS::OccurrenceId) => e.occurrence_id = Some(fr.string()?),
                Some(ChainEntryS::TimelineOffsetUs) => e.timeline_offset_us = Some(fr.u64_of(m.ty)? as i64),
                Some(ChainEntryS::PlaybackDurationUs) => e.playback_duration_us = Some(fr.u64_of(m.ty)? as i64),
                Some(ChainEntryS::StartTimeUs) => e.start_time_us = Some(fr.u64_of(m.ty)? as i64),
                Some(ChainEntryS::UseBackdropInput) => e.use_backdrop_input = fr.bool_of(m.ty)?,
                None => fr.keep(m, &mut e.extra)?,
            }
            Ok(())
        })?;
        Ok(e)
    }

    fn glyph(&mut self, plan: u32) -> R<Glyph> {
        let mut g = Glyph::default();
        self.record(plan, |fr, m| {
            match GlyphS::of(m) {
                Some(GlyphS::PathIndex) => {
                    let i = fr.u32_of(m.ty)?;
                    g.path = Some(fr.glyph_ref(i)?);
                }
                Some(GlyphS::Position) => g.position = Some(fr.vector(m)?),
                Some(GlyphS::FontSize) => g.font_size = Some(fr.f32_of(m.ty)?),
                Some(GlyphS::Rotation) => g.rotation = Some(fr.f32_of(m.ty)?),
                Some(GlyphS::StyleId) => g.style_id = Some(fr.i32_of(m.ty)?),
                Some(GlyphS::EmojiPaintIndices) => g.emoji_paints = fr.paints_of(m.ty)?,
                Some(GlyphS::PreserveFractionalY) => g.preserve_fractional_y = fr.bool_of(m.ty)?,
                None => fr.keep(m, &mut g.extra)?,
            }
            Ok(())
        })?;
        Ok(g)
    }

    /// Hashes a list, each by `f`, with how many there are
    fn hashed(&mut self, mut f: impl FnMut(&mut Self, &mut Mixer) -> R<()>) -> R<u64> {
        let mut hasher = Mixer::new();
        let n = self.rd.uint()?;
        n.hash(&mut hasher);
        for _ in 0..n {
            f(self, &mut hasher)?;
        }
        Ok(hasher.finish())
    }

    fn glyph_metadata(&mut self, plan: u32, hasher: &mut Mixer) -> R<()> {
        let (mut of, mut extra) = ([f32::NAN; 2], Extra::default());
        self.record(plan, |fr, m| {
            match GlyphMetadataS::of(m) {
                Some(GlyphMetadataS::Advance) => of[0] = fr.f32_of(m.ty)?,
                Some(GlyphMetadataS::Rotation) => of[1] = fr.f32_of(m.ty)?,
                None => fr.keep(m, &mut extra)?,
            }
            Ok(())
        })?;
        hash_floats(hasher, &of);
        hash_extra(hasher, &extra);
        Ok(())
    }

    fn glyph_batch(&mut self, plan: u32) -> R<u64> {
        let (mut glyphs, mut decorations, mut rounds, mut extra) = (0, 0, false, Extra::default());
        self.record(plan, |fr, m| {
            match GlyphBatchS::of(m) {
                Some(GlyphBatchS::Glyphs) => {
                    glyphs = fr.hashed(|fr, hasher| {
                        fr.glyph(m.sub)?.mix(hasher);
                        Ok(())
                    })?
                }
                Some(GlyphBatchS::DecorationGeometryPathIndices) => {
                    decorations = fr.hashed(|fr, hasher| {
                        let index = fr.u32_of(m.ty)?;
                        fr.glyph_ref(index)?.content().hash(hasher);
                        Ok(())
                    })?
                }
                Some(GlyphBatchS::ShouldRoundY) => rounds = fr.bool_of(m.ty)?,
                None => fr.keep(m, &mut extra)?,
            }
            Ok(())
        })?;
        let mut hasher = Mixer::new();
        (glyphs, decorations, rounds).hash(&mut hasher);
        hash_extra(&mut hasher, &extra);
        Ok(hasher.finish())
    }

    fn geometry(&mut self, plan: u32) -> R<Geometry> {
        let mut g = Geometry::default();
        let mut glyphs = [0; 2];
        self.record(plan, |fr, m| {
            match GeometryS::of(m) {
                Some(GeometryS::PathIndex) => {
                    let i = fr.u32_of(m.ty)?;
                    g.path = Some(fr.path_ref(i)?);
                }
                Some(GeometryS::PaintIndices) => g.paints = fr.paints_of(m.ty)?.into(),
                Some(GeometryS::GlyphBatch) => glyphs[0] = fr.glyph_batch(m.sub)?,
                Some(GeometryS::GlyphMetadata) => glyphs[1] = fr.hashed(|fr, hasher| fr.glyph_metadata(m.sub, hasher))?,
                None => fr.keep(m, &mut g.extra)?,
            }
            Ok(())
        })?;
        if glyphs != [0; 2] {
            let mut hasher = Mixer::new();
            glyphs.hash(&mut hasher);
            g.glyphs = hasher.finish();
        }
        Ok(g)
    }

    fn glyph_geometry(&mut self, plan: u32) -> R<GlyphGeometry> {
        let mut g = GlyphGeometry::default();
        self.record(plan, |fr, m| {
            match GlyphGeometryS::of(m) {
                Some(GlyphGeometryS::Glyphs) => g.glyphs = fr.array(|fr| fr.glyph(m.sub))?,
                Some(GlyphGeometryS::PaintIndices) => g.paints = fr.paints_of(m.ty)?,
                None => fr.keep(m, &mut g.extra)?,
            }
            Ok(())
        })?;
        Ok(g)
    }

    fn stroke_recipe(&mut self, plan: u32) -> R<StrokeRecipe> {
        let mut r = StrokeRecipe::default();
        self.record(plan, |fr, m| {
            use StrokeRecipeS as S;
            match S::of(m) {
                Some(S::Tags) => {
                    let n = fr.rd.uint()? as usize;
                    r.tags = fr.rd.take(n)?.to_vec();
                }
                Some(S::Data) => r.data = fr.f32s(m.ty)?,
                Some(S::HalfWidth) => r.half_width = Some(fr.f32_of(m.ty)?),
                Some(S::MiterLimit) => r.miter_limit = Some(fr.f32_of(m.ty)?),
                Some(S::CapExtent) => r.cap_extent = Some(fr.f32_of(m.ty)?),
                Some(S::CapBreadth) => r.cap_breadth = Some(fr.f32_of(m.ty)?),
                Some(S::Cap) => r.cap = Some(fr.u32_of(m.ty)? as u8),
                Some(S::Join) => r.join = Some(fr.u32_of(m.ty)? as u8),
                None => fr.keep(m, &mut r.extra)?,
            }
            Ok(())
        })?;
        Ok(r)
    }

    fn glass_corner(&mut self, plan: u32) -> R<GlassCorner> {
        let mut g = GlassCorner::default();
        self.record(plan, |fr, m| {
            match GlassCornerS::of(m) {
                Some(GlassCornerS::RectSize) => g.rect_size = fr.vector(m)?,
                Some(GlassCornerS::CornerRadii) => g.corner_radii = fr.f32s(m.ty)?,
                Some(GlassCornerS::CornerSmoothings) => g.corner_smoothings = fr.f32s(m.ty)?,
                Some(GlassCornerS::CornerRadiiIndependent) => g.corner_radii_independent = fr.bool_of(m.ty)?,
                None => fr.keep(m, &mut g.extra)?,
            }
            Ok(())
        })?;
        Ok(g)
    }

    fn node(&mut self, plan: u32) -> R<(Node, bool)> {
        let mut n = Node::default();
        let mut op: Option<Op> = None;
        let mut id = None;
        let mut external = false;
        self.record(plan, |fr, m| {
            use NodeS as S;
            let Some(slot) = S::of(m) else { return fr.keep(m, &mut n.extra) };
            match slot {
                S::Op => op = Some(fr.en(m)?),
                S::ChildIndices => n.children = fr.u32s(m.ty)?.into(),
                S::ChildIndex => n.child = Some(fr.u32_of(m.ty)?),
                S::Radius => n.radius = Some(fr.f32_of(m.ty)?),
                S::Clamp => n.ext_mut().clamp = Some(fr.rect(m)?),
                S::BlendMode => n.blend_mode = Some(fr.en(m)?),
                S::Opacity => n.opacity = Some(fr.f32_of(m.ty)?),
                S::Offset => n.ext_mut().offset = Some(fr.vector(m)?),
                S::Transform => n.transform = Some(fr.affine(m)?),
                S::PaintSize => n.paint_size = Some(fr.vector(m)?),
                S::Geometry => n.geometry = Some(fr.geometry(m.sub)?),
                S::RoundedRectInfo => n.ext_mut().rounded_rect_info = Some(fr.rounded_rect(m)?),
                S::BgBlurExpansionForFrameFill => n.bg_blur_expansion_for_frame_fill = Some(fr.f32_of(m.ty)?),
                S::IsEllipse => n.ext_mut().is_ellipse = fr.bool_of(m.ty)?,
                S::IsCreatedFromBrush => n.is_created_from_brush = fr.bool_of(m.ty)?,
                S::FillGeometries => n.fill_geometries = fr.array(|fr| fr.geometry(m.sub))?.into(),
                S::StrokeGeometries => n.stroke_geometries = fr.array(|fr| fr.geometry(m.sub))?.into(),
                S::StrokeMode => n.stroke_mode = Some(fr.en(m)?),
                S::PaintedGlyphGeometry => n.ext_mut().painted_glyph_geometry = Some(fr.glyph_geometry(m.sub)?),
                S::AlphaNodeIndex => n.alpha_node = Some(fr.u32_of(m.ty)?),
                S::ColorNodeIndex => n.color_node = Some(fr.u32_of(m.ty)?),
                S::MaskOpType => n.mask_op = Some(fr.en(m)?),
                S::InnerShadowFill => n.ext_mut().inner_shadow_fill = Some(fr.color(m)?),
                S::InnerShadowAlphaRequiresHardMask => n.ext_mut().inner_shadow_alpha_requires_hard_mask = fr.bool_of(m.ty)?,
                S::Color => n.color = Some(fr.color(m)?),
                S::BlurOpType => n.ext_mut().blur_op_type = Some(fr.en(m)?),
                S::StartOffset => n.ext_mut().start_offset = Some(fr.vector(m)?),
                S::EndOffset => n.ext_mut().end_offset = Some(fr.vector(m)?),
                S::StartRadius => n.ext_mut().start_radius = Some(fr.f32_of(m.ty)?),
                S::InstanceTransforms => n.ext_mut().instance_transforms = fr.array(|fr| fr.affine(m))?,
                S::NoiseSize => n.ext_mut().noise_size = Some(fr.vector(m)?),
                S::ClipToShape => n.ext_mut().clip_to_shape = fr.bool_of(m.ty)?,
                S::CenterPoint => n.ext_mut().center_point = Some(fr.vector(m)?),
                S::Seed => n.ext_mut().seed = Some(fr.u32_of(m.ty)?),
                S::NoiseType => n.ext_mut().noise_type = Some(fr.en(m)?),
                S::Density => n.ext_mut().density = Some(fr.f32_of(m.ty)?),
                S::NoiseColor => n.ext_mut().noise_color = Some(fr.color(m)?),
                S::SecondaryNoiseColor => n.ext_mut().secondary_noise_color = Some(fr.color(m)?),
                S::BlurRadius => n.ext_mut().blur_radius = Some(fr.f32_of(m.ty)?),
                S::Splay => n.ext_mut().splay = Some(fr.f32_of(m.ty)?),
                S::RefractionIntensity => n.ext_mut().refraction_intensity = Some(fr.f32_of(m.ty)?),
                S::RefractionDistance => n.ext_mut().refraction_distance = Some(fr.f32_of(m.ty)?),
                S::TintColor => n.ext_mut().tint_color = Some(fr.color(m)?),
                S::LightIntensity => n.ext_mut().light_intensity = Some(fr.f32_of(m.ty)?),
                S::LightAngle => n.ext_mut().light_angle = Some(fr.f32_of(m.ty)?),
                S::BevelSize => n.ext_mut().bevel_size = Some(fr.f32_of(m.ty)?),
                S::ChromaticAberration => n.ext_mut().chromatic_aberration = Some(fr.f32_of(m.ty)?),
                S::GlassRectCornerInfo => n.ext_mut().glass_rect_corner_info = Some(fr.glass_corner(m.sub)?),
                S::RectCenterPoint => n.ext_mut().rect_center_point = Some(fr.vector(m)?),
                S::NodeToCanvasSpaceTransform => n.ext_mut().node_to_canvas_space_transform = Some(fr.affine(m)?),
                S::FillIndex => n.ext_mut().fill_index = Some(fr.u32_of(m.ty)?),
                S::MetadataType => n.ext_mut().metadata_type = Some(fr.en(m)?),
                S::ExpandedBounds => n.ext_mut().expanded_bounds = Some(fr.rect(m)?),
                S::PatternSourceNodeId => n.ext_mut().pattern_source_node_id = Some(fr.u32_of(m.ty)?),
                S::CustomEffectTextures => n.ext_mut().custom_effect_textures = fr.array(|fr| fr.effect_texture(m.sub))?,
                S::CustomEffectRenderTargetLocalBounds => {
                    n.ext_mut().custom_effect_render_target_local_bounds = Some(fr.rect(m)?)
                }
                S::NodeId => id = Some(fr.u32_of(m.ty)?),
                S::IsExternalRef => external = fr.bool_of(m.ty)?,
                S::UsesCompositedBackdrop => n.ext_mut().uses_composited_backdrop = fr.bool_of(m.ty)?,
                S::CompositeTileGridTransformHandling => {
                    n.ext_mut().composite_tile_grid_transform_handling = Some(fr.en(m)?)
                }
                S::CompositeTileGridEnableSpatialReuseGate => {
                    n.ext_mut().composite_tile_grid_enable_spatial_reuse_gate = fr.bool_of(m.ty)?
                }
                S::CompositeTileGridExpandBounds => n.ext_mut().composite_tile_grid_expand_bounds = fr.bool_of(m.ty)?,
                S::GpuStrokeRecipe => n.ext_mut().gpu_stroke_recipe = Some(fr.stroke_recipe(m.sub)?),
                S::SpatialPlaneContentId => n.ext_mut().spatial_plane_content_id = Some(fr.u32_of(m.ty)?),
                S::SpatialPlaneResetsFacing => n.ext_mut().spatial_plane_resets_facing = fr.bool_of(m.ty)?,
                S::SpatialPlaneBlendMode => n.ext_mut().spatial_plane_blend_mode = Some(fr.en(m)?),
                S::SpatialPlaneUsesParentDensity => n.ext_mut().spatial_plane_uses_parent_density = fr.bool_of(m.ty)?,
                S::SpatialTransformChildId => n.ext_mut().spatial_transform_child_id = Some(fr.u32_of(m.ty)?),
                S::SpatialTransform => n.ext_mut().spatial_transform = fr.f32s(m.ty)?,
                S::SpatialCompositionChildIds => n.ext_mut().spatial_composition_child_ids = fr.u32s(m.ty)?,
                S::VolatileMaxTransformScale => n.ext_mut().volatile_max_transform_scale = Some(fr.f32_of(m.ty)?),
                S::LocalBackdropIndex => n.ext_mut().local_backdrop = Some(fr.u32_of(m.ty)?),
                S::CustomEffectBackdropLocalBounds => n.ext_mut().custom_effect_backdrop_local_bounds = Some(fr.rect(m)?),
            }
            Ok(())
        })?;
        n.id = id.ok_or("a node has no nodeId")?;
        if let Some(size) = n.paint_size {
            n.geometry.iter_mut().for_each(|g| g.fill_with_emoji(size));
        }
        n.op = match op {
            Some(op) => op,
            // Kiwi's default, wire value 0
            None => {
                let s = self.s;
                s.bind.plans[plan as usize]
                    .members
                    .iter()
                    .find(|m| NodeS::of(m) == Some(NodeS::Op))
                    .map_or(Op::Unknown(0), |m| enum_of(&s.bind.enums[m.sub as usize], 0))
            }
        };
        Ok((n, external))
    }
}

fn enum_of<E: KiwiEnum>(table: &[u16], v: u32) -> E {
    match table.get(v as usize) {
        Some(&i) if i != NO => E::from_index(i as usize),
        _ => E::unknown(v),
    }
}

#[cold]
fn unknown_field(def: &Def, id: u32, at: usize) -> String {
    format!("{} has no field {id}, at byte {at}: the schema doesn't match the data", def.name)
}

// ---------------------------------------------------------------- any value

/// Kiwi read without binding to this module's types, for data other than
/// the forest, as Figma's overlay commands (see overlay.rs)
pub struct Raw<'a> {
    rd: Reader<'a>,
    s: &'a Schema,
}

impl<'a> Raw<'a> {
    pub fn new(s: &'a Schema, bytes: &'a [u8]) -> Self {
        Raw { rd: Reader::new(bytes), s }
    }

    pub fn at(&self) -> usize {
        self.rd.p
    }

    pub fn done(&self) -> bool {
        self.rd.p >= self.rd.b.len()
    }

    pub fn byte(&mut self) -> R<u8> {
        self.rd.byte()
    }

    pub fn uint(&mut self) -> R<u32> {
        self.rd.uint()
    }

    pub fn uint64(&mut self) -> R<u64> {
        self.rd.uint64()
    }

    /// The next `n` bytes as they are
    pub fn take(&mut self, n: usize) -> R<&'a [u8]> {
        self.rd.take(n)
    }

    /// Four little-endian bytes as a float, not packed as Kiwi's are
    pub fn float(&mut self) -> R<f32> {
        Ok(f32::from_le_bytes(self.rd.take(4)?.try_into().unwrap()))
    }

    /// `n` points, each an x and a y as `float` reads them
    pub fn points(&mut self, n: usize) -> R<Vec<(f32, f32)>> {
        let bytes = self.rd.take(n.checked_mul(8).ok_or("too many points")?)?;
        let float = |b: &[u8]| f32::from_le_bytes(b.try_into().unwrap());
        Ok(bytes.chunks_exact(8).map(|b| (float(&b[..4]), float(&b[4..]))).collect())
    }

    /// One value of definition `def`
    pub fn value(&mut self, def: u32) -> R<Value> {
        self.any(Type::Def(def), false)
    }

    fn any(&mut self, ty: Type, array: bool) -> R<Value> {
        if array {
            let n = self.rd.uint()? as usize;
            if ty == Type::Byte {
                return Ok(Value::Bytes(self.rd.take(n)?.to_vec()));
            }
            let mut v = Vec::with_capacity(reserve::<Value>(n, self.rd.remaining()));
            for _ in 0..n {
                v.push(self.any(ty, false)?);
            }
            return Ok(Value::Array(v));
        }
        Ok(match ty {
            Type::Bool => Value::Bool(self.rd.byte()? != 0),
            Type::Byte => Value::Byte(self.rd.byte()?),
            Type::Int => Value::Int(self.rd.int()?),
            Type::Uint => Value::Uint(self.rd.uint()?),
            Type::Float => Value::Float(self.rd.float()?),
            Type::String => Value::String(String::from_utf8_lossy(self.rd.string_bytes()?).into_owned()),
            Type::Int64 => Value::Int64(self.rd.int64()?),
            Type::Uint64 => Value::Uint64(self.rd.uint64()?),
            Type::Def(d) => {
                let s = self.s;
                let def = s.defs.get(d as usize).ok_or("no such definition")?;
                match def.kind {
                    DefKind::Enum => {
                        let value = self.rd.uint()?;
                        Value::Enum { value, name: def.field(value).map(|f| f.name.clone()) }
                    }
                    DefKind::Struct => {
                        let mut fields = Vec::with_capacity(def.fields.len());
                        for f in &def.fields {
                            fields.push((f.name.clone(), self.any(f.ty, f.array)?));
                        }
                        Value::Record(fields)
                    }
                    DefKind::Message => {
                        let mut fields = Vec::new();
                        loop {
                            let at = self.rd.p;
                            let id = self.rd.uint()?;
                            if id == 0 {
                                break;
                            }
                            let f = def.field(id).ok_or_else(|| unknown_field(def, id, at))?;
                            fields.push((f.name.clone(), self.any(f.ty, f.array)?));
                        }
                        Value::Record(fields)
                    }
                }
            }
        })
    }
}

impl Schema {
    /// The index of the definition named `name`
    pub fn index(&self, name: &str) -> Option<u32> {
        self.names.get(name).copied()
    }
}

impl Value {
    /// A field of a record, by name
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Record(fields) => fields.iter().find(|(n, _)| &**n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        Some(match *self {
            Value::Bool(v) => v as u8 as f64,
            Value::Byte(v) => v as f64,
            Value::Int(v) => v as f64,
            Value::Uint(v) => v as f64,
            Value::Float(v) => v as f64,
            Value::Int64(v) => v as f64,
            Value::Uint64(v) => v as f64,
            Value::Enum { value, .. } => value as f64,
            _ => return None,
        })
    }

    pub fn items(&self) -> &[Value] {
        match self {
            Value::Array(items) => items,
            _ => &[],
        }
    }

    pub fn str(&self) -> &str {
        match self {
            Value::String(s) => s,
            Value::Enum { name: Some(name), .. } => name,
            _ => "",
        }
    }
}

// ---------------------------------------------------------------- schema from Figma's wasm

/// The `render.bkiwi` asset of an Emscripten build of Figma, found by name
/// in its asset table (`{namePtr, dataPtr, size}`, u32 little-endian) in the
/// wasm's data segments
pub fn schema_from_wasm(wasm: &[u8]) -> Option<Vec<u8>> {
    let memory = Memory(wasm_data(wasm)?);
    const NAME: &[u8] = b"render.bkiwi\0";
    for &(addr, data) in &memory.0 {
        let mut from = 0;
        while let Some(i) = find(&data[from..], NAME) {
            let pos = from + i;
            from = pos + 1;
            if pos > 0 && data[pos - 1] != 0 {
                continue;
            }
            let Ok(name_ptr) = u32::try_from(addr + pos as u64) else { continue };
            if let Some(schema) = memory.asset(name_ptr) {
                return Some(schema);
            }
        }
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let first = needle[0];
    let mut at = 0;
    while let Some(i) = hay[at..].iter().position(|&b| b == first) {
        let start = at + i;
        if hay[start..].starts_with(needle) {
            return Some(start);
        }
        at = start + 1;
    }
    None
}

/// Active data segments: memory address and bytes
struct Memory<'a>(Vec<(u64, &'a [u8])>);

impl Memory<'_> {
    fn asset(&self, name_ptr: u32) -> Option<Vec<u8>> {
        let needle = name_ptr.to_le_bytes();
        for &(addr, data) in &self.0 {
            let mut off = ((4 - addr % 4) % 4) as usize;
            while off + 4 <= data.len() {
                if data[off..off + 4] == needle {
                    if let Some(entry) = self.read(addr + off as u64, 12) {
                        let data_ptr = u32::from_le_bytes(entry[4..8].try_into().unwrap());
                        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
                        if size > 0 && size <= 64 << 20 {
                            if let Some(bytes) = self.read(data_ptr as u64, size) {
                                if parse_defs(&bytes).is_ok() {
                                    return Some(bytes);
                                }
                            }
                        }
                    }
                }
                off += 4;
            }
        }
        None
    }

    /// Memory as initialized, zeros between segments. None unless a segment
    /// holds the first byte
    fn read(&self, addr: u64, len: usize) -> Option<Vec<u8>> {
        let end = addr + len as u64;
        let mut out = vec![0; len];
        let mut starts = false;
        for &(a, d) in &self.0 {
            let (s, e) = (a.max(addr), (a + d.len() as u64).min(end));
            if s < e {
                out[(s - addr) as usize..(e - addr) as usize].copy_from_slice(&d[(s - a) as usize..(e - a) as usize]);
                starts |= s == addr;
            }
        }
        starts.then_some(out)
    }
}

fn wasm_data(w: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    if w.get(0..4)? != b"\0asm" {
        return None;
    }
    let mut p = 8;
    let mut out = Vec::new();
    while p < w.len() {
        let id = w[p];
        p += 1;
        let size = leb(w, &mut p)? as usize;
        let end = p.checked_add(size)?;
        let section = w.get(p..end)?;
        if id == 11 {
            data_section(section, &mut out)?;
        }
        p = end;
    }
    Some(out)
}

fn data_section<'a>(s: &'a [u8], out: &mut Vec<(u64, &'a [u8])>) -> Option<()> {
    let mut p = 0;
    let count = leb(s, &mut p)?;
    for _ in 0..count {
        let addr = match leb(s, &mut p)? {
            0 => offset_expr(s, &mut p)?,
            1 => None,
            2 => {
                leb(s, &mut p)?;
                offset_expr(s, &mut p)?
            }
            _ => return None,
        };
        let size = leb(s, &mut p)? as usize;
        let bytes = s.get(p..p.checked_add(size)?)?;
        p += size;
        if let Some(addr) = addr {
            out.push((addr, bytes));
        }
    }
    Some(())
}

/// An active segment's offset: Some(None) when it isn't a constant
fn offset_expr(s: &[u8], p: &mut usize) -> Option<Option<u64>> {
    let op = *s.get(*p)?;
    *p += 1;
    let addr = match op {
        0x41 => Some(sleb(s, p)? as u32 as u64),
        0x42 => Some(sleb(s, p)? as u64),
        0x23 => {
            leb(s, p)?;
            None
        }
        _ => return None,
    };
    (*s.get(*p)? == 0x0b).then_some(())?;
    *p += 1;
    Some(addr)
}

fn leb(s: &[u8], p: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let b = *s.get(*p)?;
        *p += 1;
        v |= ((b & 127) as u64) << shift;
        if b & 128 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

fn sleb(s: &[u8], p: &mut usize) -> Option<i64> {
    let mut v = 0i64;
    let mut shift = 0;
    loop {
        let b = *s.get(*p)?;
        *p += 1;
        v |= ((b & 127) as i64) << shift;
        shift += 7;
        if b & 128 == 0 {
            if shift < 64 && b & 64 != 0 {
                v |= -1i64 << shift;
            }
            return Some(v);
        }
        if shift > 63 {
            return None;
        }
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const SCRATCH: &str =
        r"target\native-captures";

    fn capture(rel: &str) -> Option<Vec<u8>> {
        let path = format!(r"{SCRATCH}\{rel}");
        let bytes = std::fs::read(&path).ok();
        if bytes.is_none() {
            eprintln!("skipping, {path} is missing");
        }
        bytes
    }

    fn json(rel: &str) -> Option<serde_json::Value> {
        serde_json::from_slice(&capture(rel)?).ok()
    }

    fn ids(v: &serde_json::Value) -> Vec<u32> {
        v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).map(|x| x as u32).collect()).unwrap_or_default()
    }

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    /// Absolute transforms of every visit of each node from the root, and
    /// whether every reference resolved
    fn walk(forest: &Forest, root: u32) -> (HashMap<u32, Vec<Transform>>, usize, usize) {
        let mut abs: HashMap<u32, Vec<Transform>> = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        let mut missing = 0;
        let mut stack = vec![(root, IDENTITY)];
        while let Some((id, t)) = stack.pop() {
            let Some(n) = forest.get(id) else {
                missing += 1;
                continue;
            };
            let here = match (n.op, n.transform) {
                (Op::StaticTransformBinding, Some(own)) => concat(&t, &own),
                _ => t,
            };
            let drawn = match (n.op, n.transform) {
                (Op::Fill | Op::FillStroke, Some(own)) => concat(&t, &own),
                _ => t,
            };
            let visits = abs.entry(id).or_default();
            if visits.len() < 8 {
                visits.push(drawn);
            }
            let first = seen.insert(id);
            if first || visits.len() < 8 {
                for r in n.refs() {
                    stack.push((r, here));
                }
            }
        }
        (abs, seen.len(), missing)
    }

    fn reachable(forest: &Forest, root: u32) -> (usize, usize) {
        let mut seen = std::collections::HashSet::new();
        let mut missing = 0;
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match forest.get(id) {
                Some(n) => stack.extend(n.refs()),
                None => missing += 1,
            }
        }
        (seen.len() - missing, missing)
    }

    #[test]
    fn halves_of_a_level_go_down() {
        let shown = |channel: f32| (halves_down(channel) * 255.0).round();
        assert_eq!([0.1, 0.3, 0.5, 0.7, 0.9].map(shown), [25.0, 76.0, 127.0, 178.0, 229.0]);
        for level in 0..=255 {
            assert_eq!(halves_down(level as f32 / 255.0), level as f32 / 255.0);
        }
        assert_eq!([0.2, 0.55, 0.999, -0.5, f32::MAX].map(halves_down), [0.2, 0.55, 0.999, -0.5, f32::MAX]);
        assert!(halves_down(f32::NAN).is_nan());
    }

    #[test]
    fn kiwi_primitives() {
        let mut rd = Reader::new(&[0x7f, 0, 0, 0, 0, 0x80, 0, 0, 0]);
        assert_eq!(rd.float().unwrap(), 1.0);
        assert_eq!(rd.float().unwrap(), 0.0);
        assert_eq!(rd.float().unwrap(), 2.0);
        // 9 bytes: 8 LEB128 groups, then a full byte
        let mut rd = Reader::new(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(rd.uint64().unwrap(), u64::MAX);
        let mut rd = Reader::new(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01]);
        assert_eq!(rd.uint64().unwrap(), 1 << 56);
        let mut rd = Reader::new(&[3, 4, 0xff, 0xff, 0xff, 0xff, 0x0f]);
        assert_eq!(rd.int().unwrap(), -2);
        assert_eq!(rd.int().unwrap(), 2);
        assert_eq!(rd.uint().unwrap(), u32::MAX);
        assert_eq!(rd.p, 7);
    }

    #[test]
    fn bundled_schema_is_fully_bound() {
        let s = Schema::bundled();
        assert_eq!(s.def("RenderNode").unwrap().fields.len(), 73);
        assert_eq!(s.def("Paint").unwrap().fields.len(), 32);
        // Every field the forest can carry has a typed home
        assert_eq!(s.unbound_fields(), Vec::<String>::new());
        assert_eq!(s.unbound_core(), Vec::<&str>::new());
        assert_eq!(Schema::parse(include_bytes!("render.bkiwi")).unwrap().defs.len(), s.defs.len());
    }

    #[test]
    fn schema_from_figma_wasm() {
        let Some(wasm) = capture(r"wasm\fig.wasm") else { return };
        let t = Instant::now();
        let schema = schema_from_wasm(&wasm).expect("fig.wasm has render.bkiwi");
        eprintln!("schema_from_wasm(fig.wasm): {} bytes in {:?}", schema.len(), t.elapsed());
        assert_eq!(&schema[..], &include_bytes!("render.bkiwi")[..]);
        Schema::parse(&schema).unwrap();
        if let Some(worker) = capture(r"rww\compiled_wasm.wasm") {
            match schema_from_wasm(&worker) {
                Some(s) => eprintln!("render worker wasm: {} bytes, same as fig.wasm's: {}", s.len(), s == schema),
                None => eprintln!("render worker wasm: no render.bkiwi"),
            }
        }
        assert_eq!(schema_from_wasm(b"\0asm\x01\0\0\0"), None);
        assert_eq!(schema_from_wasm(b"not wasm"), None);
    }

    /// Paths taken by Skia as they are come out as its builder makes them,
    /// and those it can't take so are made by it
    #[test]
    fn paths_as_skia_builds_them() {
        const CLOSE: PathVerb = PathVerb::Close;
        const CUBIC: PathVerb = PathVerb::Cubic;
        const LINE: PathVerb = PathVerb::Line;
        const MOVE: PathVerb = PathVerb::Move;
        const QUAD: PathVerb = PathVerb::Quad;
        let fill = skia_safe::PathFillType::EvenOdd;
        for verbs in [
            &[][..],
            &[MOVE, LINE, QUAD, CUBIC, CLOSE],
            &[MOVE, CUBIC, CLOSE, MOVE, QUAD, LINE],
            &[MOVE, CLOSE],
            &[MOVE, LINE, MOVE, LINE, CLOSE],
            &[MOVE, LINE, CLOSE, LINE, LINE, CLOSE],
            &[MOVE, MOVE, LINE, CLOSE, CLOSE],
            &[LINE, LINE, CLOSE, MOVE],
        ] {
            let count = verbs.iter().map(|verb| [1, 1, 2, 0, 3, 0][*verb as usize]).sum::<usize>();
            let points = (0..count).map(|at| Point::new(at as f32 * 1.7 % 5.0, at as f32 * 0.3 + 0.1)).collect();
            let commands = Commands { verbs: verbs.to_vec(), points };
            let (path, built) = (commands.path(fill), commands.built(fill));
            assert_eq!((path.verbs(), path.points(), path.bounds(), path.fill_type()), (built.verbs(), built.points(), built.bounds(), fill), "{verbs:?}");
        }
    }

    #[test]
    fn full_scene() {
        let Some(bytes) = capture(r"rt\f0_forest.bin") else { return };
        let schema = Schema::bundled();
        let mut forest = Forest::new();
        let t = Instant::now();
        let applied = forest.apply(&bytes, 0, &[], schema).unwrap();
        let took = t.elapsed();
        eprintln!("f0: {} bytes in {took:?}", bytes.len());
        assert_eq!(applied.consumed, bytes.len());
        assert_eq!((applied.paths, applied.paints, applied.new_nodes.len()), (3780, 1124, 23693));
        assert_eq!((applied.path_stubs, applied.external_refs), (0, 0));
        assert_eq!(applied.root, Some(64479));
        assert_eq!(forest.paths.len(), 3780);
        assert_eq!(reachable(&forest, 64479), (23693, 0));

        let t = Instant::now();
        let mut again = Forest::new();
        again.apply(&bytes, 0, &[], schema).unwrap();
        eprintln!("f0 again: {:?}", t.elapsed());

        let (abs, _, missing) = walk(&forest, 64479);
        assert_eq!(missing, 0);
        let at = |id: u32, want: Transform, tol: f32| {
            let got = abs.get(&id).unwrap_or_else(|| panic!("node {id} isn't reachable"));
            assert!(
                got.iter().any(|t| t.iter().zip(want).all(|(a, b)| close(*a, b, tol))),
                "node {id}: {got:?}, want {want:?}"
            );
        };
        let node = |id: u32| forest.get(id).unwrap_or_else(|| panic!("node {id} is missing")).clone();
        let first_paint = |id: u32| node(id).geometry.as_ref().unwrap().paints[0].clone();

        // Solid rectangle (validate.md, 5751:5769)
        at(1, [1.0, 0.0, 7332.0, 0.0, 1.0, 12762.0], 0.01);
        let n = node(1);
        assert_eq!(n.op, Op::Fill);
        assert_eq!(n.paint_size, Some([3370.0, 801.0]));
        let p = first_paint(1);
        assert_eq!(p.kind, Some(PaintType::Solid));
        let c = p.color.unwrap();
        assert!(close(c.r, 0.851, 0.001) && close(c.g, 0.851, 0.001) && close(c.a, 1.0, 0.0));
        let path = n.geometry.as_ref().unwrap().path.clone().unwrap();
        let meta = path.metadata.as_ref().unwrap();
        assert_eq!(meta.shape(), Shape::Rect(Rect { x: 0.0, y: 0.0, w: 3370.0, h: 801.0 }));
        let sk = &path.outline;
        assert_eq!(sk.bounds(), &skia_safe::Rect::from_xywh(0.0, 0.0, 3370.0, 801.0));

        // Rotated, with a linear gradient (143:9)
        at(220, [0.975, -0.222, 3957.531, 0.222, 0.975, 600.968], 0.002);
        let p = first_paint(220);
        assert_eq!(p.kind, Some(PaintType::GradientLinear));
        let g = p.gradient.as_ref().unwrap();
        let want = [((0.063, 0.09, 0.176, 0.0), 0.0), ((0.063, 0.09, 0.176, 0.058), 0.317), ((0.062, 0.089, 0.178, 1.0), 1.0)];
        assert_eq!(g.stops.len(), want.len());
        for (s, ((r, gr, b, a), pos)) in g.stops.iter().zip(want) {
            let c = s.color;
            assert!(close(c.r, r, 0.001) && close(c.g, gr, 0.001) && close(c.b, b, 0.001) && close(c.a, a, 0.001), "{s:?}");
            assert!(close(s.position, pos, 0.001));
        }
        let gt = p.transform.unwrap();
        for (a, b) in gt.iter().zip([0.0, 1.031, -0.031, -20.141, 0.0, 10.57]) {
            assert!(close(*a, b, 0.001), "{gt:?}");
        }

        // Linear gradient (21:11)
        at(29, [1.0, 0.0, 627.0, 0.0, 1.0, -10.0], 0.01);
        let p = first_paint(29);
        let g = p.gradient.as_ref().unwrap();
        assert_eq!(g.kind, Some(GradientType::Clamp));
        assert_eq!(g.stops, vec![
            ColorStop { color: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.5 }, position: 0.0 },
            ColorStop { color: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }, position: 1.0 },
        ]);
        assert_eq!(p.interpolation_hue_method, Some(InterpolationHueMethod::Increasing));
        assert_eq!(p.gradient_color_profile, Some(ColorProfile::Srgb));

        // Angular gradient with its seam stops (2343:653)
        at(4671, [1.0, 0.0, -3179.0, 0.0, 1.0, -348.0], 0.01);
        let p = first_paint(4671);
        assert_eq!(p.kind, Some(PaintType::GradientAngular));
        let stops = &p.gradient.as_ref().unwrap().stops;
        let pos: Vec<f32> = stops.iter().map(|s| s.position).collect();
        assert_eq!(pos.len(), 6);
        assert!(close(pos[0], 0.0, 1e-6) && close(pos[1], 0.016, 0.001) && close(pos[4], 0.997, 0.001) && close(pos[5], 1.0, 1e-6));
        assert!(close(stops[0].color.r, 0.994, 0.001) && close(stops[5].color.g, 0.996, 0.001));

        // Flipped (20:11)
        at(52, [-1.0, 0.0, 1201.5, 0.0, 1.0, 35.0], 0.01);

        // Tiled image (143:8)
        at(217, [0.975, -0.222, 4001.001, 0.222, 0.975, 642.0], 0.002);
        let p = first_paint(217);
        assert_eq!(p.kind, Some(PaintType::Image));
        assert_eq!(p.image.as_ref().unwrap().hex(), "7b01a39d30dcafb15e6a3027bd702f6d54e91fe1");
        assert_eq!(p.image_scale_mode, Some(ImageScaleMode::Tile));

        // Text (21:6)
        at(22, [1.0, 0.0, 89.0, 0.0, 1.0, 926.0], 0.01);
        assert_ne!(node(22).geometry.as_ref().unwrap().glyphs, 0);

        // Noise effect (2771:730)
        let n = node(12403);
        assert_eq!(n.op, Op::Noise);
        let e = n.ext();
        assert_eq!(e.noise_type, Some(NoiseType::Monotone));
        let size = e.noise_size.unwrap();
        assert!(close(size[0], 100.0, 0.01) && close(size[1], 99.9, 0.01));
        assert_eq!(e.density, Some(1.0));
        let c = e.noise_color.unwrap();
        assert!(close(c.r, 1.0, 0.001) && close(c.b, 0.517, 0.001) && close(c.a, 0.12, 0.001));

        // Op census matches the spec
        let mut ops: HashMap<Op, usize> = HashMap::new();
        for n in forest.nodes.values() {
            *ops.entry(n.op).or_default() += 1;
        }
        assert_eq!(ops[&Op::Fill], 10727);
        assert_eq!(ops[&Op::StaticTransformBinding], 3899);
        assert_eq!(ops[&Op::CustomEffect], 32);
        let extras = forest.nodes.values().filter(|n| !n.extra.is_empty()).count();
        assert_eq!(extras, 0);

        // Every path converts
        let t = Instant::now();
        let verbs: usize = forest.paths.values().map(|p| p.outline.count_verbs()).sum();
        eprintln!("to_skia on {} paths, {verbs} verbs: {:?}", forest.paths.len(), t.elapsed());
    }

    #[test]
    fn f_sequence_with_rwlog_releases() {
        // fN.json carry release counts only, rwlog.json the ids
        let Some(log) = json("rwlog.json") else { return };
        let mut released_by_revision = HashMap::new();
        for e in log.as_array().unwrap() {
            if e["m"]["method"] == "sendCanvasFrameToRenderWorker" {
                let f = &e["m"]["params"]["frame"];
                released_by_revision.insert(f["transportRevision"].as_str().unwrap().to_string(), ids(&f["releasedNodeIds"]));
            }
        }
        let schema = Schema::bundled();
        let mut forest = Forest::new();
        let want = [(23693, 23693), (23693, 23693), (23693, 23693), (23693, 23703), (23693, 24473), (23719, 24059), (23693, 26142), (23693, 30527)];
        for (i, (reach, resident)) in want.into_iter().enumerate() {
            let Some(bytes) = capture(&format!(r"rt\f{i}_forest.bin")) else { return };
            let frame = json(&format!(r"rt\f{i}.json")).unwrap();
            let revision = frame["transportRevision"].as_str().unwrap();
            let released = &released_by_revision[revision];
            assert_eq!(released.len() as u64, frame["releasedNodeIds"].as_u64().unwrap_or(released.len() as u64));
            let mode = frame["updateMode"].as_u64().unwrap() as u32;
            let root = frame["canvasRootNodeId"].as_u64().unwrap() as u32;
            let t = Instant::now();
            let applied = forest.apply(&bytes, mode, released, schema).unwrap_or_else(|e| panic!("f{i}: {e}"));
            let took = t.elapsed();
            eprintln!(
                "f{i}: {} bytes, {} new nodes, {} paths ({} stubs), released {} of {}, in {took:?}",
                bytes.len(),
                applied.new_nodes.len(),
                applied.paths,
                applied.path_stubs,
                applied.released,
                released.len()
            );
            assert_eq!(applied.consumed, bytes.len());
            assert_eq!(applied.root, Some(root));
            assert_eq!(reachable(&forest, root), (reach, 0), "f{i}");
            assert_eq!(forest.nodes.len(), resident, "f{i}");
        }
    }

    #[test]
    fn cap2_sequence() {
        let dir = format!(r"{SCRATCH}\rtspec\cap2");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            eprintln!("skipping, {dir} is missing");
            return;
        };
        let mut frames: Vec<u32> = entries
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_prefix('r')?.strip_suffix("_forest.bin")?.parse().ok())
            .collect();
        frames.sort();
        assert!(frames.len() >= 40);
        let schema = Schema::bundled();
        let mut forest = Forest::new();
        let mut slowest_incremental = std::time::Duration::ZERO;
        for r in frames {
            let bytes = capture(&format!(r"rtspec\cap2\r{r}_forest.bin")).unwrap();
            let frame = json(&format!(r"rtspec\cap2\r{r}.json")).unwrap();
            let mode = frame["updateMode"].as_u64().unwrap() as u32;
            let root = frame["canvasRootNodeId"].as_u64().unwrap() as u32;
            let released = ids(&frame["releasedNodeIds"]);
            let t = Instant::now();
            let applied = forest.apply(&bytes, mode, &released, schema).unwrap_or_else(|e| panic!("r{r}: {e}"));
            let took = t.elapsed();
            if mode != 0 {
                slowest_incremental = slowest_incremental.max(took);
            }
            assert_eq!(applied.consumed, bytes.len());
            assert_eq!(applied.root, Some(root), "r{r}");
            let (reach, missing) = reachable(&forest, root);
            assert_eq!(missing, 0, "r{r}");
            if r >= 128 {
                assert_eq!(reach, 23693, "r{r}");
            }
            if r > 128 && applied.paths > 0 {
                assert_eq!(applied.path_stubs, applied.paths, "r{r}: incremental frames send path stubs");
            }
        }
        eprintln!("cap2: slowest incremental frame {slowest_incremental:?}");
    }

    #[test]
    fn errors_leave_the_forest_as_it_was() {
        let Some(bytes) = capture(r"rt\f0_forest.bin") else { return };
        let schema = Schema::bundled();
        let mut forest = Forest::new();
        forest.apply(&bytes, 0, &[], schema).unwrap();
        // The same full scene again as an incremental frame reuses resident ids
        assert!(forest.apply(&bytes, 1, &[], schema).unwrap_err().contains("reuses"));
        assert_eq!(forest.nodes.len(), 23693);
        // Trailing bytes
        let mut long = bytes[..].to_vec();
        long.push(0);
        assert!(forest.apply(&long, 0, &[], schema).unwrap_err().contains("left over"));
        assert_eq!(forest.nodes.len(), 23693);
        // An external reference to a node that isn't resident
        let mut empty = Forest::new();
        assert!(empty.apply(&[2, 1, 2, 0x38, 0xdf, 0xf7, 3, 0x3a, 1, 0, 0, 0], 1, &[], schema).is_err());
        // Truncated data
        assert!(Forest::new().apply(&bytes[..bytes.len() / 2], 0, &[], schema).is_err());
        // A path stub the cache doesn't have
        if let Some(r129) = capture(r"rtspec\cap2\r129_forest.bin") {
            assert!(Forest::new().apply(&r129, 1, &[], schema).unwrap_err().contains("cached"));
        }
    }

    /// Binary Kiwi schema writer, to build schemas a future Figma might ship
    fn encode_schema(defs: &[Def]) -> Vec<u8> {
        fn uint(out: &mut Vec<u8>, mut v: u32) {
            loop {
                let b = (v & 127) as u8;
                v >>= 7;
                if v == 0 {
                    out.push(b);
                    return;
                }
                out.push(b | 128);
            }
        }
        let mut out = Vec::new();
        uint(&mut out, defs.len() as u32);
        for d in defs {
            out.extend_from_slice(d.name.as_bytes());
            out.push(0);
            out.push(d.kind as u8);
            uint(&mut out, d.fields.len() as u32);
            for f in &d.fields {
                out.extend_from_slice(f.name.as_bytes());
                out.push(0);
                let t: i32 = match f.ty {
                    Type::Bool => -1,
                    Type::Byte => -2,
                    Type::Int => -3,
                    Type::Uint => -4,
                    Type::Float => -5,
                    Type::String => -6,
                    Type::Int64 => -7,
                    Type::Uint64 => -8,
                    Type::Def(i) => i as i32,
                };
                uint(&mut out, ((t << 1) ^ (t >> 31)) as u32);
                out.push(f.array as u8);
                uint(&mut out, f.value);
            }
        }
        out
    }

    #[test]
    fn fields_bind_by_name_not_number() {
        let mut defs = Schema::bundled().defs.clone();
        let node = defs.iter().position(|d| &*d.name == "RenderNode").unwrap();
        let op = defs.iter().position(|d| &*d.name == "RenderNodeOp").unwrap();
        // Renumber every node field, reverse their order, add a field and
        // move GROUP to a new value
        for f in &mut defs[node].fields {
            f.value += 100;
        }
        defs[node].fields.reverse();
        defs[node].fields.push(Field { name: "futureThing".into(), ty: Type::Uint, array: false, value: 7 });
        for f in &mut defs[op].fields {
            if &*f.name == "GROUP" {
                f.value = 99;
            }
        }
        defs[op].fields.push(Field { name: "HOLOGRAM".into(), ty: Type::Def(0), array: false, value: 98 });
        let schema = Schema::parse(&encode_schema(&defs)).unwrap();
        assert_eq!(schema.unbound_fields(), vec!["RenderNode.futureThing".to_string()]);
        assert_eq!(schema.unbound_core(), Vec::<&str>::new());
        // A core field with another type can't be read, so the schema's refused
        let mut changed = defs.clone();
        let transform = changed[node].fields.iter_mut().find(|f| &*f.name == "transform").unwrap();
        transform.ty = Type::Float;
        let changed = encode_schema(&changed);
        assert_eq!(Schema::parse(&changed).unwrap().unbound_core(), vec!["transform"]);
        assert_eq!(Schema::use_live(&changed), None);

        // Resources { resources: [{ node: { nodeId 5, op GROUP, childIndices [], futureThing 7 } },
        //                         { node: { nodeId 6, op HOLOGRAM, childIndex 5 } }] }
        let bytes = [
            2, 2, // resources, 2 entries
            2, 156, 1, 5, 101, 99, 102, 0, 7, 7, 0, 0, // node 5
            2, 156, 1, 6, 101, 98, 103, 5, 0, 0, // node 6
            0,
        ];
        let mut forest = Forest::new();
        let applied = forest.apply(&bytes, 0, &[], &schema).unwrap();
        assert_eq!(applied.new_nodes, vec![5, 6]);
        let five = forest.get(5).unwrap();
        assert_eq!(five.op, Op::Group);
        assert_eq!(*five.extra, vec![(Arc::from("futureThing"), Value::Uint(7))]);
        let six = forest.get(6).unwrap();
        assert_eq!(six.op, Op::Unknown(98));
        assert_eq!(six.child, Some(5));
    }

    #[test]
    fn an_emojis_picture_fills_its_glyphs_box_turned_with_it() {
        let corners = [(20.0, 60.0), (52.0, 84.0), (76.0, 52.0), (44.0, 28.0)];
        let outline = skia_safe::PathBuilder::new().add_polygon(&corners.map(skia_safe::Point::from), true).detach();
        let emoji = EmojiId { code_points: vec![0x1f3f3, 0xfe0f, 0x200d, 0x1f308], ..Default::default() };
        let paints = [PaintType::Solid, PaintType::Emoji].map(|kind| Arc::new(Paint { kind: Some(kind), emoji_id: (kind == PaintType::Emoji).then(|| emoji.clone()), ..Default::default() }));
        let mut geometry = Geometry { path: Some(Arc::new(Path { outline: Outline::new(outline), ..Default::default() })), paints: paints.into(), ..Default::default() };
        geometry.fill_with_emoji([200.0, 100.0]);
        assert_eq!(geometry.paints[0].kind, Some(PaintType::Solid));
        let paint = &geometry.paints[1];
        assert_eq!((paint.kind, paint.image_scale_mode), (Some(PaintType::Image), Some(ImageScaleMode::Stretch)));
        assert_eq!(paint.emoji_id.as_ref().unwrap().key(), "apple-1f3f3-fe0f-200d-1f308");
        let mut to_node = skia_safe::Matrix::scale((200.0, 100.0));
        to_node.pre_concat(&to_matrix(&paint.transform.unwrap()).invert().unwrap());
        for (from, to) in [((0.0, 1.0), corners[0]), ((1.0, 1.0), corners[1]), ((1.0, 0.0), corners[2]), ((0.0, 0.0), corners[3])] {
            let at = to_node.map_point(from);
            assert!((at.x - to.0).abs() < 0.01 && (at.y - to.1).abs() < 0.01, "{from:?} at {at:?}, not {to:?}");
        }
    }
}
