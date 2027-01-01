//! A page that's edited as Figma's main thread does, and what it sends of
//! each edit: what changed and all it's in under new ids, their old ones let
//! go of, paths sent before by their hash alone. For edits of pages far
//! bigger than those recorded

use crate::native_renderer::fast::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::json;

use super::super::super::rt::{Def, DefKind, Raw, Schema, Type, Value};
use super::stage::COPY_OF;

/// Fields of a node that say which nodes it's of
const ONE: [&str; 8] = ["childIndex", "alphaNodeIndex", "colorNodeIndex", "patternSourceNodeId", "spatialPlaneContentId", "spatialTransformChildId", "localBackdropIndex", "fillIndex"];
const MANY: [&str; 2] = ["childIndices", "spatialCompositionChildIds"];

fn write_uint(out: &mut Vec<u8>, mut value: u64) {
    while value > 0x7f {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// `value` as Kiwi has it, as `Raw` reads it
fn write(schema: &Schema, ty: Type, array: bool, value: &Value, out: &mut Vec<u8>) {
    match (value, ty) {
        (Value::Array(items), _) => {
            write_uint(out, items.len() as u64);
            items.iter().for_each(|item| write(schema, ty, false, item, out));
        }
        (Value::Bytes(bytes), _) => {
            assert!(array);
            write_uint(out, bytes.len() as u64);
            out.extend(bytes);
        }
        (Value::Bool(value), _) => out.push(*value as u8),
        (Value::Byte(value), _) => out.push(*value),
        (Value::Int(value), _) => write_uint(out, ((value << 1) ^ (value >> 31)) as u32 as u64),
        (Value::Uint(value), _) => write_uint(out, *value as u64),
        (Value::Uint64(value), _) => {
            assert!(*value < 1 << 56);
            write_uint(out, *value);
        }
        (Value::Float(value), _) => match value.to_bits().rotate_right(23).to_le_bytes() {
            [0, ..] => out.push(0),
            bytes => out.extend(bytes),
        },
        (Value::String(value), _) => {
            out.extend(value.as_bytes());
            out.push(0);
        }
        (Value::Enum { value, .. }, _) => write_uint(out, *value as u64),
        (Value::Record(fields), Type::Def(def)) => {
            let def = &schema.defs[def as usize];
            let message = def.kind == DefKind::Message;
            for (name, value) in fields {
                let field = def.field_named(name).unwrap();
                if message {
                    write_uint(out, field.value as u64);
                }
                write(schema, field.ty, field.array, value, out);
            }
            if message {
                out.push(0);
            }
        }
        _ => panic!("nothing Kiwi has: {value:?}"),
    }
}

/// A node's fields, by name
#[derive(Default)]
pub struct Fields(Vec<(Arc<str>, Value)>);

impl Fields {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(is, _)| &**is == name).map(|(_, value)| value)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        self.0.iter_mut().find(|(is, _)| &**is == name).map(|(_, value)| value)
    }

    pub fn set(&mut self, name: &str, value: Value) {
        match self.get_mut(name) {
            Some(was) => *was = value,
            None => self.0.push((name.into(), value)),
        }
    }

    pub fn keep(&mut self, which: impl Fn(&str) -> bool) {
        self.0.retain(|(name, _)| which(name));
    }

    pub fn op(&self) -> &str {
        self.get("op").map_or("", Value::str)
    }

    /// All it's of
    fn refs(&mut self) -> impl Iterator<Item = &mut u32> {
        self.0.iter_mut().flat_map(|(name, value)| {
            let ids: Vec<&mut u32> = match value {
                Value::Uint(id) if ONE.contains(&&**name) => vec![id],
                Value::Array(ids) if MANY.contains(&&**name) => ids.iter_mut().map(|id| if let Value::Uint(id) = id { id } else { panic!("{name} isn't of ids") }).collect(),
                _ => Vec::new(),
            };
            ids
        })
    }

    pub fn children(&self) -> Vec<u32> {
        self.get("childIndices").map_or(&[][..], Value::items).iter().map(|id| id.num().unwrap() as u32).collect()
    }

    pub fn set_children(&mut self, ids: &[u32]) {
        self.set("childIndices", Value::Array(ids.iter().map(|&id| Value::Uint(id)).collect()));
    }

    /// Where it's put, across and down
    pub fn place(&self) -> Option<(f32, f32)> {
        let transform = self.get("transform")?;
        Some((transform.get("m02")?.num()? as f32, transform.get("m12")?.num()? as f32))
    }

    pub fn put(&mut self, (x, y): (f32, f32)) {
        self.set("transform", record(["m00", "m01", "m02", "m10", "m11", "m12"].into_iter().zip([1.0, 0.0, x, 0.0, 1.0, y])));
    }

    /// The first paint it's filled with is `paint`
    pub fn set_paint(&mut self, paint: u32) {
        let Some(Value::Record(geometry)) = self.get_mut("geometry") else { return };
        if let Some((_, Value::Array(paints))) = geometry.iter_mut().find(|(name, _)| &**name == "paintIndices") {
            paints[0] = Value::Uint(paint);
        }
    }

    /// The path it draws, if it's one that does
    pub fn path(&mut self) -> Option<&mut u32> {
        let Some(Value::Record(geometry)) = self.get_mut("geometry") else { return None };
        geometry.iter_mut().find_map(|(name, value)| if let ("pathIndex", Value::Uint(path)) = (&**name, value) { Some(path) } else { None })
    }

    /// The paths and paints it draws with, by their places in the lists
    fn uses(&mut self, mut each: impl FnMut(bool, &mut u32)) {
        fn within(name: &str, value: &mut Value, each: &mut dyn FnMut(bool, &mut u32)) {
            let paint = name.ends_with("aintIndices");
            match value {
                Value::Uint(index) if paint || name == "pathIndex" || name == "decorationGeometryPathIndices" => each(paint, index),
                Value::Array(items) => items.iter_mut().for_each(|item| within(name, item, each)),
                Value::Record(fields) => fields.iter_mut().for_each(|(name, value)| within(&name.clone(), value, each)),
                _ => {}
            }
        }
        self.0.iter_mut().for_each(|(name, value)| within(&name.clone(), value, &mut each));
    }
}

pub fn record<'a>(fields: impl IntoIterator<Item = (&'a str, f32)>) -> Value {
    Value::Record(fields.into_iter().map(|(name, value)| (name.into(), Value::Float(value))).collect())
}

/// `bytes` with the images in it copy `number` of what they are, if there are
/// any
fn renumbered(bytes: &[u8], images: &[Vec<u8>], number: u32) -> Option<Vec<u8>> {
    let mut now: Option<Vec<u8>> = None;
    for hash in images {
        for (at, _) in bytes.windows(hash.len()).enumerate().filter(|(_, at)| *at == hash) {
            now.get_or_insert_with(|| bytes.to_vec())[at + COPY_OF / 2..at + hash.len()].copy_from_slice(&number.to_le_bytes());
        }
    }
    now
}

#[derive(Clone)]
pub struct Page {
    schema: &'static Schema,
    header: serde_json::Value,
    paths: Vec<Arc<[u8]>>,
    /// The first of those with the same hash as each, where one's sent twice
    first: Vec<u32>,
    /// How many of the nodes sent and not let go of have each path: one
    /// none has anymore, Figma sends all again
    had: HashMap<u32, usize>,
    /// The paths of nodes the next frame lets go of
    leaves: Vec<u32>,
    paints: Vec<Arc<[u8]>>,
    /// Each node as it's sent, by its id
    nodes: HashMap<u32, Arc<[u8]>>,
    /// Those each is in
    parents: HashMap<u32, Vec<u32>>,
    /// Which paints are of, so never let go of
    pinned: HashSet<u32>,
    /// Those sent and not let go of
    resident: HashSet<u32>,
    /// Those drawn apart from the rest now, and how far from where they're put
    pub parts: Vec<(u32, f32, f32)>,
    pub root: u32,
    last: u32,
    /// The id now of what had another, and the other way around
    now: HashMap<u32, u32>,
    was: HashMap<u32, u32>,
}

impl Page {
    /// From a frame of the whole scene
    pub fn read(body: &[u8]) -> Page {
        let schema = Schema::current();
        let length = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        let header: serde_json::Value = serde_json::from_slice(&body[4..4 + length]).unwrap();
        let forest = &body[4 + length..body.len() - header["ui"].as_u64().unwrap_or(0) as usize];
        let mut page = Page {
            schema,
            root: header["root"].as_u64().unwrap() as u32,
            header,
            paths: Vec::new(),
            first: Vec::new(),
            had: HashMap::default(),
            leaves: Vec::new(),
            paints: Vec::new(),
            nodes: HashMap::default(),
            parents: HashMap::default(),
            pinned: HashSet::default(),
            resident: HashSet::default(),
            parts: Vec::new(),
            last: 0,
            now: HashMap::default(),
            was: HashMap::default(),
        };
        let mut raw = Raw::new(schema, forest);
        let mut hashes: HashMap<String, u32> = HashMap::default();
        let (all, one) = (page.def("Resources"), page.def("Resource"));
        let of = |def: &Def, name: &str| if let Some(Type::Def(def)) = def.field_named(name).map(|field| field.ty) { def } else { panic!("{name} is something else") };
        loop {
            let field = match raw.uint().unwrap() {
                0 => break,
                id => all.field(id).unwrap().name.clone(),
            };
            for _ in 0..raw.uint().unwrap() {
                if &*field == "paths" {
                    let from = raw.at();
                    let hash = raw.value(of(all, "paths")).unwrap().get("contentHash").map(|hash| format!("{hash:?}"));
                    let at = page.paths.len() as u32;
                    page.first.push(hash.map_or(at, |hash| *hashes.entry(hash).or_insert(at)));
                    page.paths.push(forest[from..raw.at()].into());
                    continue;
                }
                loop {
                    let what = match raw.uint().unwrap() {
                        0 => break,
                        id => one.field(id).unwrap().name.clone(),
                    };
                    let from = raw.at();
                    let value = raw.value(of(one, &what)).unwrap();
                    let bytes: Arc<[u8]> = forest[from..raw.at()].into();
                    if &*what == "paint" {
                        page.pinned.extend(value.get("patternSourceNodeId").and_then(Value::num).map(|id| id as u32));
                        page.paints.push(bytes);
                    } else {
                        page.nodes.insert(value.get("nodeId").unwrap().num().unwrap() as u32, bytes);
                    }
                }
            }
        }
        page.last = page.nodes.keys().max().unwrap() + 1;
        page.resident = page.nodes.keys().copied().collect();
        for node in page.nodes.values() {
            page.value("node", node).uses(|paint, path| if !paint { *page.had.entry(page.first[*path as usize]).or_default() += 1 });
        }
        for id in page.ids() {
            for of in page.refs(id) {
                page.parents.entry(of).or_default().push(id);
            }
        }
        page
    }

    fn def(&self, name: &str) -> &'static Def {
        &self.schema.defs[self.schema.index(name).unwrap() as usize]
    }

    fn type_of(&self, what: &str) -> Type {
        self.def("Resource").field_named(what).unwrap().ty
    }

    fn value(&self, what: &str, bytes: &[u8]) -> Fields {
        let Type::Def(def) = self.type_of(what) else { panic!() };
        let Value::Record(fields) = Raw::new(self.schema, bytes).value(def).unwrap() else { panic!() };
        Fields(fields)
    }

    /// Enum `what`'s value `name`
    pub fn named(&self, what: &str, name: &str) -> Value {
        Value::Enum { value: self.def(what).field_named(name).unwrap().value, name: None }
    }

    /// The id now of what had `id` once
    pub fn id(&self, id: u32) -> u32 {
        self.now.get(&id).copied().unwrap_or(id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.nodes.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    pub fn node(&self, id: u32) -> Fields {
        self.value("node", &self.nodes[&self.id(id)])
    }

    /// All in `id` as it is now, itself last
    pub fn within(&self, id: u32) -> Vec<u32> {
        self.after(id, &mut |_| true)
    }

    /// Those the node that's `id` now is of
    pub fn refs(&self, id: u32) -> Vec<u32> {
        self.value("node", &self.nodes[&id]).refs().map(|id| *id).collect()
    }

    /// Another node, in none yet
    pub fn add(&mut self, op: &str, fields: Vec<(&str, Value)>) -> u32 {
        let Type::Def(def) = self.type_of("node") else { panic!() };
        let Type::Def(ops) = self.schema.defs[def as usize].field_named("op").unwrap().ty else { panic!() };
        let op = self.schema.defs[ops as usize].field_named(op).unwrap();
        let op = ("op", Value::Enum { value: op.value, name: Some(op.name.clone()) });
        self.put(Fields(std::iter::once(op).chain(fields).map(|(name, value)| (name.into(), value)).collect()))
    }

    /// `node` under an id of its own
    pub fn put(&mut self, mut node: Fields) -> u32 {
        self.last += 1;
        let id = self.last;
        node.set("nodeId", Value::Uint(id));
        let mut out = Vec::new();
        write(self.schema, self.type_of("node"), false, &Value::Record(std::mem::take(&mut node.0)), &mut out);
        self.nodes.insert(id, out.into());
        for of in self.refs(id) {
            self.parents.entry(of).or_default().push(id);
        }
        id
    }

    /// A copy of `id` and all in it, in none yet
    pub fn copied(&mut self, id: u32) -> u32 {
        let mut node = self.value("node", &self.nodes[&self.id(id)]);
        let copies: Vec<u32> = node.refs().map(|id| *id).collect::<Vec<_>>().into_iter().map(|of| if self.pinned.contains(&of) { of } else { self.copied(of) }).collect();
        node.refs().zip(copies).for_each(|(of, copy)| *of = copy);
        self.put(node)
    }

    /// How many nodes `id` is of, itself included
    pub fn count(&self, id: u32) -> usize {
        1 + self.refs(id).into_iter().map(|id| self.count(id)).sum::<usize>()
    }

    /// Where a node is on the canvas, by the first it's in each time
    pub fn origin(&self, id: u32) -> (f32, f32) {
        let mut at = self.node(id).place().unwrap_or_default();
        let mut id = self.id(id);
        while let Some(&within) = self.parents.get(&id).and_then(|parents| parents.first()) {
            id = within;
            let node = self.node(id);
            if let Some((x, y)) = node.place().filter(|_| node.op() == "STATIC_TRANSFORM_BINDING") {
                at = (at.0 + x, at.1 + y);
            }
        }
        at
    }

    /// Another paint, one color
    pub fn paint(&mut self, like: u32, [r, g, b]: [f32; 3]) -> u32 {
        let mut paint = self.value("paint", &self.paints[like as usize].clone());
        paint.set("color", record([("r", r), ("g", g), ("b", b), ("a", 1.0)]));
        let mut out = Vec::new();
        write(self.schema, self.type_of("paint"), false, &Value::Record(paint.0), &mut out);
        self.paints.push(out.into());
        self.paints.len() as u32 - 1
    }

    pub fn painted_with(&self, paint: u32) -> Fields {
        self.value("paint", &self.paints[paint as usize])
    }

    /// The paints there were at first of one color each
    pub fn solid(&self) -> HashSet<u32> {
        self.painted("SOLID").into_iter().collect()
    }

    /// The paints there are of `kind`
    pub fn painted(&self, kind: &str) -> Vec<u32> {
        (0..self.paints.len()).filter(|&at| self.value("paint", &self.paints[at]).get("type").map(Value::str) == Some(kind)).map(|at| at as u32).collect()
    }

    /// Another path, `like` one but for what `change` does to it
    pub fn path(&mut self, like: u32, change: impl FnOnce(&mut Fields)) -> u32 {
        let ty = self.def("Resources").field_named("paths").unwrap().ty;
        let Type::Def(def) = ty else { panic!() };
        let Value::Record(fields) = Raw::new(self.schema, &self.paths[like as usize]).value(def).unwrap() else { panic!() };
        let mut path = Fields(fields);
        change(&mut path);
        // As no other's
        path.set("contentHash", Value::Uint64((1 << 40) + self.paths.len() as u64));
        let mut out = Vec::new();
        write(self.schema, ty, false, &Value::Record(path.0), &mut out);
        self.paths.push(out.into());
        self.first.push(self.paths.len() as u32 - 1);
        self.paths.len() as u32 - 1
    }

    /// Has all its images be others that look the same, as if it were file
    /// `number` of many
    pub fn another(&mut self, images: &[Vec<u8>], number: u32) {
        for bytes in self.paints.iter_mut().chain(self.nodes.values_mut()) {
            if let Some(now) = renumbered(bytes, images, number) {
                *bytes = now.into();
            }
        }
    }

    /// Another paint like `like`, with image `number` that looks the same as
    /// its own
    pub fn renamed(&mut self, like: u32, images: &[Vec<u8>], number: u32) -> u32 {
        let paint = renumbered(&self.paints[like as usize], images, number).expect("an image in it");
        self.paints.push(paint.into());
        self.paints.len() as u32 - 1
    }

    /// Another paint like `like`, with image `hash`, or the copy of it that's
    /// `number`, in place of its own, one of `images`
    pub fn pictured(&mut self, like: u32, images: &[Vec<u8>], hash: &[u8], number: u32) -> u32 {
        let mut paint = self.paints[like as usize].to_vec();
        for at in (0..paint.len().saturating_sub(hash.len())).filter(|&at| images.iter().any(|image| paint[at..].starts_with(image))).collect::<Vec<_>>() {
            paint[at..at + hash.len()].copy_from_slice(hash);
            paint[at + COPY_OF / 2..at + hash.len()].copy_from_slice(&number.to_le_bytes());
        }
        self.paints.push(paint.into());
        self.paints.len() as u32 - 1
    }

    /// The whole scene, as a frame of it
    pub fn whole(&mut self) -> Vec<u8> {
        let mut nodes = self.after(self.root, &mut |_| true);
        for (part, ..) in self.parts.clone() {
            let there: HashSet<u32> = nodes.iter().copied().collect();
            nodes.extend(self.after(part, &mut |id| !there.contains(&id)));
        }
        self.had.clear();
        self.resident = nodes.iter().copied().collect();
        self.frame(0, nodes, Vec::new(), self.parts.clone())
    }

    /// Those `id` is of that `of` says are to come, each after those it's of
    fn after(&self, id: u32, of: &mut dyn FnMut(u32) -> bool) -> Vec<u32> {
        let (mut out, mut seen, mut stack) = (Vec::new(), HashSet::default(), vec![(id, false)]);
        while let Some((id, ready)) = stack.pop() {
            if ready {
                out.push(id);
            } else if of(id) && seen.insert(id) {
                stack.push((id, true));
                stack.extend(self.refs(id).into_iter().rev().map(|id| (id, false)));
            }
        }
        out
    }

    /// `nodes` as a frame, those `released` let go of, over the scene parts
    /// drawn apart: each its node, and how far it's from where it's put
    fn frame(&mut self, mode: u32, nodes: Vec<u32>, released: Vec<u32>, layers: Vec<(u32, f32, f32)>) -> Vec<u8> {
        let mut header = self.header.clone();
        header["mode"] = mode.into();
        header["root"] = self.root.into();
        header["ui"] = 0.into();
        header["released"] = released.into();
        header["layers"] = layers.into_iter().map(|(root, x, y)| json!({ "root": root, "x": x, "y": y, "opacity": 1.0 })).collect();
        let (mut paths, mut paints): (Vec<u32>, Vec<u32>) = Default::default();
        let mut at: HashMap<(bool, u32), u32> = HashMap::default();
        let mut had = std::mem::take(&mut self.had);
        let mut full = HashSet::default();
        let nodes: Vec<Vec<u8>> = nodes
            .into_iter()
            .map(|id| {
                let mut node = self.value("node", &self.nodes[&id]);
                node.uses(|paint, index| {
                    if !paint {
                        *index = self.first[*index as usize];
                        if !had.contains_key(index) {
                            full.insert(*index);
                        }
                        *had.entry(*index).or_default() += 1;
                    }
                    let list = if paint { &mut paints } else { &mut paths };
                    *index = *at.entry((paint, *index)).or_insert_with(|| {
                        list.push(*index);
                        list.len() as u32 - 1
                    });
                });
                let mut out = Vec::new();
                write(self.schema, self.type_of("node"), false, &Value::Record(node.0), &mut out);
                out
            })
            .collect();
        for path in self.leaves.drain(..) {
            let left = had.entry(path).or_default();
            *left = left.saturating_sub(1);
        }
        had.retain(|_, nodes| *nodes > 0);
        self.had = had;
        if nodes.is_empty() {
            // Its root, as it was
            let mut out = Vec::new();
            write(self.schema, self.type_of("node"), false, &Value::Record(vec![("nodeId".into(), Value::Uint(self.root)), ("isExternalRef".into(), Value::Bool(true))]), &mut out);
            return self.body(&header, &[], &[], &[out]);
        }
        let path = self.def("Resources").field_named("paths").unwrap().ty;
        let paths: Vec<Arc<[u8]>> = paths
            .into_iter()
            .map(|index| {
                let all = self.paths[index as usize].clone();
                let Type::Def(def) = path else { panic!() };
                if full.contains(&index) {
                    return all;
                }
                let value = Raw::new(self.schema, &all).value(def).unwrap();
                let Some(hash) = value.get("contentHash") else { return all };
                let mut out = Vec::new();
                write(self.schema, path, false, &Value::Record(vec![("contentHash".into(), hash.clone())]), &mut out);
                out.into()
            })
            .collect();
        let paints: Vec<Arc<[u8]>> = paints.into_iter().map(|index| self.paints[index as usize].clone()).collect();
        self.body(&header, &paths, &paints, &nodes)
    }

    fn body(&self, header: &serde_json::Value, paths: &[Arc<[u8]>], paints: &[Arc<[u8]>], nodes: &[Vec<u8>]) -> Vec<u8> {
        let json = serde_json::to_vec(header).unwrap();
        let mut out = [&(json.len() as u32).to_le_bytes()[..], &json].concat();
        let (all, one) = (self.def("Resources"), self.def("Resource"));
        let field = |def: &Def, name: &str| def.field_named(name).unwrap().value as u64;
        write_uint(&mut out, field(all, "paths"));
        write_uint(&mut out, paths.len() as u64);
        paths.iter().for_each(|path| out.extend(&path[..]));
        write_uint(&mut out, field(all, "resources"));
        write_uint(&mut out, (paints.len() + nodes.len()) as u64);
        for (what, bytes) in paints.iter().map(|paint| ("paint", &paint[..])).chain(nodes.iter().map(|node| ("node", &node[..]))) {
            write_uint(&mut out, field(one, what));
            out.extend(bytes);
            out.push(0);
        }
        out.push(0);
        out
    }

    /// `change` made to each of `ids`, and what's sent of it, with what's
    /// drawn apart left so
    pub fn edit(&mut self, ids: &[u32], mut change: impl FnMut(&mut Page, u32, &mut Fields)) -> Vec<u8> {
        let ids: Vec<u32> = ids.iter().map(|id| self.id(*id)).collect();
        self.edited(&ids, self.parts.clone(), |page, id, node| if ids.contains(&id) { change(page, id, node) })
    }

    /// All of it as it is, sent again, as Figma's main thread does what's
    /// drawn in another space
    pub fn again(&mut self) -> Vec<u8> {
        self.edit(&self.within(self.root), |_, _, _| {})
    }

    /// Part `id`, in `group` of the scene, drawn apart and `by` from where
    /// it's put, as a frame that's dragged is
    pub fn apart(&mut self, id: u32, group: u32, by: (f32, f32)) -> Vec<u8> {
        let id = self.id(id);
        let layers = vec![(id, by.0, by.1)];
        self.parts.clone_from(&layers);
        if self.node(group).children().contains(&id) {
            self.pinned.insert(id);
            let group = self.id(group);
            return self.edited(&[group], layers, |_, at, node| {
                if at == group {
                    let left: Vec<u32> = node.children().into_iter().filter(|child| *child != id).collect();
                    node.set_children(&left);
                }
            });
        }
        self.frame(1, Vec::new(), Vec::new(), layers)
    }

    /// What's drawn apart put in `group`, over the rest in it
    pub fn put_back(&mut self, group: u32) -> Vec<u8> {
        let parts = std::mem::take(&mut self.parts);
        parts.iter().for_each(|(id, ..)| _ = self.pinned.remove(id));
        self.edit(&[group], |_, _, node| node.set_children(&node.children().into_iter().chain(parts.iter().map(|(id, ..)| *id)).collect::<Vec<_>>()))
    }

    /// As it `was` before some changes, or after them again, as an undo or a
    /// redo has it: what's changed since sent again as others. Not where
    /// anything's drawn apart, or with patterns, whose sources are by id
    pub fn back_to(&mut self, was: &Page) -> Option<Vec<u8>> {
        let source = |page: &Page| page.paints.iter().any(|paint| page.value("paint", paint).get("patternSourceNodeId").is_some());
        if !self.parts.is_empty() || !was.parts.is_empty() || source(self) || source(was) {
            return None;
        }
        // Where each of its is in the lists here, clones of each other
        let [paths, paints] = [(&mut self.paths, &was.paths), (&mut self.paints, &was.paints)].map(|(here, there)| {
            let mut at: HashMap<*const u8, u32> = here.iter().zip(0..).map(|(bytes, at)| (bytes.as_ptr(), at)).collect();
            let places = there.iter().map(|bytes| {
                *at.entry(bytes.as_ptr()).or_insert_with(|| {
                    here.push(bytes.clone());
                    here.len() as u32 - 1
                })
            });
            places.collect::<Vec<u32>>()
        });
        self.first.extend(self.first.len() as u32..self.paths.len() as u32);
        let (mut now, mut new) = (HashMap::default(), Vec::new());
        for id in was.after(was.root, &mut |_| true) {
            if self.nodes.get(&id) == was.nodes.get(&id) {
                now.insert(id, id);
                continue;
            }
            let mut node = was.value("node", &was.nodes[&id]);
            node.refs().for_each(|of| *of = now[of]);
            node.uses(|paint, at| *at = if paint { paints[*at as usize] } else { paths[*at as usize] });
            now.insert(id, self.put(node));
            new.push(now[&id]);
        }
        self.root = now[&was.root];
        let kept: HashSet<u32> = self.after(self.root, &mut |_| true).into_iter().collect();
        let mut released = Vec::new();
        for id in self.ids().into_iter().filter(|id| !kept.contains(id)) {
            self.drop(id, &mut released);
        }
        self.now = was.now.iter().map(|(first, id)| (*first, now.get(id).copied().unwrap_or(*id))).collect();
        self.was = self.now.iter().map(|(first, id)| (*id, *first)).collect();
        for (&id, &again) in &now {
            if id != again && !was.was.contains_key(&id) {
                self.now.insert(id, again);
                self.was.insert(again, id);
            }
        }
        self.resident.extend(&new);
        Some(self.frame(1, new, released, Vec::new()))
    }

    /// A copy of node `id` of page `from`, with all that's in it, to be put
    /// in one of these. None of one with patterns
    pub fn pasted(&mut self, from: &Page, id: u32) -> Option<u32> {
        let mut nodes: Vec<(u32, Fields)> = from.after(id, &mut |_| true).into_iter().map(|id| (id, from.value("node", &from.nodes[&id]))).collect();
        let mut patterned = false;
        for (_, node) in &mut nodes {
            patterned |= node.get("patternSourceNodeId").is_some();
            node.uses(|paint, at| patterned |= paint && from.value("paint", &from.paints[*at as usize]).get("patternSourceNodeId").is_some());
        }
        if patterned {
            return None;
        }
        let (mut now, mut had) = (HashMap::default(), HashMap::default());
        for (id, mut node) in nodes {
            node.refs().for_each(|of| *of = now[of]);
            node.uses(|paint, at| {
                *at = *had.entry((paint, *at)).or_insert_with(|| {
                    let (to, bytes) = if paint { (&mut self.paints, &from.paints[*at as usize]) } else { (&mut self.paths, &from.paths[*at as usize]) };
                    to.push(bytes.clone());
                    to.len() as u32 - 1
                })
            });
            self.first.extend(self.first.len() as u32..self.paths.len() as u32);
            now.insert(id, self.put(node));
        }
        now.get(&id).copied()
    }

    fn edited(&mut self, ids: &[u32], layers: Vec<(u32, f32, f32)>, mut change: impl FnMut(&mut Page, u32, &mut Fields)) -> Vec<u8> {
        // With all they're in
        let (mut way, mut stack) = (HashSet::default(), ids.to_vec());
        while let Some(id) = stack.pop() {
            if way.insert(id) {
                stack.extend(self.parents.get(&id).into_iter().flatten());
                if self.pinned.contains(&id) {
                    stack.extend(self.filled_with(id));
                }
            }
        }
        let mut order = self.after(self.root, &mut |id| way.contains(&id));
        for (part, ..) in &layers {
            let there: HashSet<u32> = order.iter().copied().collect();
            order.extend(self.after(*part, &mut |id| way.contains(&id) && !there.contains(&id)));
        }
        let (mut again, mut new, mut dropped) = (HashMap::default(), Vec::new(), Vec::new());
        for id in order {
            let mut node = self.value("node", &self.nodes[&id].clone());
            let before: Vec<u32> = node.refs().map(|id| *id).collect();
            change(self, id, &mut node);
            // What was added, all of it
            let after: Vec<u32> = node.refs().map(|id| *id).collect();
            for &of in after.iter().filter(|of| !before.contains(of)) {
                new.extend(self.after(of, &mut |id| !self.resident.contains(&id)));
            }
            dropped.extend(before.into_iter().filter(|of| !after.contains(of)));
            node.refs().for_each(|of| *of = again.get(of).copied().unwrap_or(*of));
            let now = self.put(node);
            again.insert(id, now);
            new.push(now);
        }
        self.root = again.get(&self.root).copied().unwrap_or(self.root);
        let layers: Vec<(u32, f32, f32)> = layers.into_iter().map(|(id, x, y)| (again.get(&id).copied().unwrap_or(id), x, y)).collect();
        if !self.parts.is_empty() {
            self.parts.clone_from(&layers);
            self.pinned.extend(layers.iter().map(|(id, ..)| *id));
        }
        // Which a pattern's paint says its source is
        if again.keys().any(|id| self.pinned.contains(id)) {
            for at in 0..self.paints.len() {
                let mut paint = self.value("paint", &self.paints[at].clone());
                let Some(Value::Uint(source)) = paint.get_mut("patternSourceNodeId") else { continue };
                let Some(&now) = again.get(source) else { continue };
                *source = now;
                let mut out = Vec::new();
                write(self.schema, self.type_of("paint"), false, &Value::Record(paint.0), &mut out);
                self.paints[at] = out.into();
                self.pinned.insert(now);
            }
        }
        let mut released = Vec::new();
        for (&was, &now) in &again {
            self.drop(was, &mut released);
            let first = self.was.remove(&was).unwrap_or(was);
            self.now.insert(first, now);
            self.was.insert(now, first);
        }
        // Those in none anymore, with what's only in them
        while let Some(id) = dropped.pop() {
            if self.nodes.contains_key(&id) && !self.pinned.contains(&id) && self.parents.get(&id).is_none_or(Vec::is_empty) {
                dropped.extend(self.refs(id));
                self.drop(id, &mut released);
            }
        }
        let mut seen = HashSet::default();
        new.retain(|id| seen.insert(*id));
        self.resident.extend(&new);
        self.frame(1, new, released, layers)
    }

    /// Those with a pattern of `source`, which changes with it
    fn filled_with(&self, source: u32) -> Vec<u32> {
        let of = |paint: &Arc<[u8]>| self.value("paint", paint).get("patternSourceNodeId").and_then(Value::num) == Some(source as f64);
        let paints: Vec<u32> = (0..).zip(&self.paints).filter(|(_, paint)| of(paint)).map(|(at, _)| at).collect();
        let filled = |id: &u32| {
            let mut any = false;
            self.value("node", &self.nodes[id]).uses(|paint, index| any |= paint && paints.contains(index));
            any
        };
        self.ids().into_iter().filter(|id| !paints.is_empty() && filled(id)).collect()
    }

    fn drop(&mut self, id: u32, released: &mut Vec<u32>) {
        for of in self.refs(id) {
            if let Some(parents) = self.parents.get_mut(&of) {
                parents.retain(|parent| *parent != id);
            }
        }
        let node = self.nodes.remove(&id);
        self.parents.remove(&id);
        if self.resident.remove(&id) {
            let mut leaves = std::mem::take(&mut self.leaves);
            self.value("node", &node.unwrap()).uses(|paint, path| if !paint { leaves.push(self.first[*path as usize]) });
            self.leaves = leaves;
        }
        released.push(id);
    }
}
