//! Outline mode, as Ligma draws it
//!
//! Figma draws an outline round every layer in view, and makes all of them
//! again for each frame it draws: 20 MB of them for a page of 34,000 layers,
//! 0.3 s a frame, which took as long again to draw as strokes here. They only
//! change as the page does, so `outlines.js` takes them from Figma once, all
//! of the page's in one frame that isn't shown, and has Figma draw its frames
//! without them. Here they're kept on the GPU and drawn at whatever view a
//! frame's at. While a layer's being changed, and zoomed far in, where few
//! are in view, Figma's own of each frame are drawn the same way

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use skia_safe::{IRect, Rect};
use windows::core::{s, Interface, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::overlay::Place;
use super::render::View;
use super::rt::{Raw, Type};
use super::tree::Whole;

const SHADER: &str = include_str!("outlines.hlsl");

/// They couldn't be drawn, so Figma's own are from now on
static FAILED: AtomicBool = AtomicBool::new(false);

pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

pub fn fail(error: &str) {
    if !FAILED.swap(true, Ordering::Relaxed) {
        log::warn!("native renderer: Figma's outlines are drawn as they come: {error}");
    }
}

/// Of so many strokes each, those out of view aren't drawn
const RUN: usize = 256;
/// Sets up to this big are drawn from where they're written, as one of a
/// frame's own is drawn once
const SMALL: usize = 1 << 20;

/// A curve from one point to another with its two handles, which a line has
/// at its ends, in the units of its set, and its color, a byte a channel from
/// red up
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stroke {
    points: [f32; 8],
    color: u32,
}

impl Stroke {
    /// How long it is at most, 0 for a line, which is always one part
    fn curved(&self) -> f32 {
        let p = &self.points;
        if (p[0], p[1], p[4], p[5]) == (p[2], p[3], p[6], p[7]) {
            return 0.0;
        }
        p.windows(4).step_by(2).map(|p| (p[2] - p[0]).hypot(p[3] - p[1])).sum()
    }
}

/// Strokes next to each other, and where they are
#[derive(Clone, Copy, Debug)]
struct Run {
    first: u32,
    count: u32,
    /// The left, top, right and bottom of them, their ends and handles
    bounds: [f32; 4],
    /// The longest curve's length
    curved: f32,
}

/// The outlines of a frame of Figma's, in the order it draws them
#[derive(Default)]
pub struct Set {
    strokes: Vec<Stroke>,
    /// Units of these a unit of the canvas, and where they're from
    scale: f64,
    from: (f64, f64),
    /// How wide they're drawn, in CSS pixels
    width: f32,
}

impl Set {
    /// Reads the strokes of a frame of `scale` units a canvas's, from `from`
    /// on the canvas, for their numbers not to run out of digits
    pub fn new(scale: f64, from: (f64, f64)) -> Self {
        Set { scale, from, width: 1.0, ..Default::default() }
    }

    /// Reads a `STROKE` command, a message of definition `def`
    pub fn stroke(&mut self, raw: &mut Raw, def: u32, points: &mut Vec<[f32; 2]>) -> Result<(), String> {
        let first = self.strokes.len();
        points.clear();
        let mut color = 0xff00_0000;
        let from = [self.from.0 * self.scale, self.from.1 * self.scale];
        let (mut width, strokes) = (self.width, &mut self.strokes);
        raw.fields(def, &mut |raw, field| {
            match (&*field.name, field.ty) {
                ("network", Type::Def(network)) => {
                    raw.fields(network, &mut |raw, field| {
                        let Type::Def(def) = field.ty else { return Ok(false) };
                        match &*field.name {
                            "vertices" => {
                                for _ in 0..raw.uint()? {
                                    let mut at = None;
                                    raw.fields(def, &mut |raw, field| match field.ty {
                                        Type::Def(def) if at.is_none() && !field.array => {
                                            at = Some(vector(raw, def)?);
                                            Ok(true)
                                        }
                                        _ => Ok(false),
                                    })?;
                                    let at = at.unwrap_or_default();
                                    points.push([(at[0] as f64 - from[0]) as f32, (at[1] as f64 - from[1]) as f32]);
                                }
                                Ok(true)
                            }
                            "segments" => {
                                for _ in 0..raw.uint()? {
                                    let mut ends = [(0u32, [0f32; 2]); 2];
                                    let mut n = 0;
                                    raw.fields(def, &mut |raw, field| match field.ty {
                                        Type::Def(def) if n < 2 && !field.array => {
                                            ends[n] = handle(raw, def)?;
                                            n += 1;
                                            Ok(true)
                                        }
                                        _ => Ok(false),
                                    })?;
                                    let at = |i: u32| points.get(i as usize).copied().ok_or("a segment to a vertex that isn't there");
                                    let [(a, ta), (b, tb)] = ends;
                                    let (a, b) = (at(a)?, at(b)?);
                                    strokes.push(Stroke { points: [a[0], a[1], a[0] + ta[0], a[1] + ta[1], b[0] + tb[0], b[1] + tb[1], b[0], b[1]], color });
                                }
                                Ok(true)
                            }
                            _ => Ok(false),
                        }
                    })?;
                    Ok(true)
                }
                ("color", _) => {
                    let value = raw.one(field)?;
                    color = value.num().ok_or("a stroke's color isn't a number")? as u32;
                    Ok(true)
                }
                ("thickness", Type::Float) => {
                    width = raw.kiwi_float()?;
                    Ok(true)
                }
                _ => Ok(false),
            }
        })?;
        self.width = width;
        // Which may come after its network
        self.strokes[first..].iter_mut().for_each(|stroke| stroke.color = color);
        Ok(())
    }

    /// For the strokes of a frame that shows the canvas at `place`
    pub fn at(place: &Place) -> Self {
        Set::new(place.scale / place.dpr, (-place.origin.0 / place.scale, -place.origin.1 / place.scale))
    }
}

/// A point or a tangent
fn vector(raw: &mut Raw, def: u32) -> Result<[f32; 2], String> {
    if raw.is_pair(def) {
        return Ok([raw.kiwi_float()?, raw.kiwi_float()?]);
    }
    let mut at = [0.0; 2];
    raw.fields(def, &mut |raw, field| match (&*field.name, field.ty) {
        ("x", Type::Float) => raw.kiwi_float().map(|x| at[0] = x).map(|()| true),
        ("y", Type::Float) => raw.kiwi_float().map(|y| at[1] = y).map(|()| true),
        _ => Ok(false),
    })?;
    Ok(at)
}

/// An end of a segment: which vertex it's at, and its tangent
fn handle(raw: &mut Raw, def: u32) -> Result<(u32, [f32; 2]), String> {
    let mut end = (0, [0.0; 2]);
    raw.fields(def, &mut |raw, field| match field.ty {
        Type::Def(def) if !field.array => vector(raw, def).map(|at| end.1 = at).map(|()| true),
        Type::Int if !field.array => raw.int().map(|i| end.0 = i as u32).map(|()| true),
        Type::Uint if !field.array => raw.uint().map(|i| end.0 = i).map(|()| true),
        _ => Ok(false),
    })?;
    Ok(end)
}

/// A set ready to be drawn
pub struct Ready {
    /// Tells it from any other
    id: u64,
    scale: f64,
    from: (f64, f64),
    width: f32,
    /// Its strokes, till they're the GPU's
    strokes: Mutex<Vec<Stroke>>,
    runs: Vec<Run>,
    buffer: Mutex<Option<ID3D12Resource>>,
}

impl Ready {
    pub fn new(set: Set) -> Self {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let Set { strokes, scale, from, width } = set;
        let runs = strokes.chunks(RUN).enumerate().map(|(i, run)| {
            let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for p in run.iter().flat_map(|stroke| stroke.points.chunks_exact(2)) {
                bounds = [bounds[0].min(p[0]), bounds[1].min(p[1]), bounds[2].max(p[0]), bounds[3].max(p[1])];
            }
            Run { first: (i * RUN) as u32, count: run.len() as u32, bounds, curved: run.iter().map(Stroke::curved).fold(0.0, f32::max) }
        });
        Ready { id: IDS.fetch_add(1, Ordering::Relaxed), scale, from, width, runs: runs.collect(), strokes: Mutex::new(strokes), buffer: Mutex::new(None) }
    }
}

/// What a frame shows outlines from: sets of them and the part of the canvas
/// each is of, all of it if none, drawn over those before
#[derive(Clone, Default)]
pub struct Shown(pub Vec<(Arc<Ready>, Option<Rect>)>);

impl Shown {
    /// The same for frames that show the same
    pub fn id(&self) -> u64 {
        self.0.iter().fold(0, |id, (set, _)| id.wrapping_mul(1_000_003).wrapping_add(set.id))
    }
}

/// The outlines the last frames had, for those after that come without
#[derive(Default)]
pub struct Kept {
    /// Those of the last frame that had its own, and where it showed the
    /// canvas
    own: Option<(Arc<Ready>, Place)>,
    /// All of the page's, in the parts it was gone over in, and those of it
    /// that have come of the next
    whole: Vec<(Arc<Ready>, Option<Rect>)>,
    coming: Vec<(Arc<Ready>, Option<Rect>)>,
}

impl Kept {
    /// A frame's own, of all it shows at `place`
    pub fn own(&mut self, set: Set, place: Place) {
        self.own = Some((Arc::new(Ready::new(set)), place));
    }

    /// The page's, or a part of them, seen at `place`
    pub fn part(&mut self, set: Set, place: Place, part: &Whole) {
        if part.nth == 0 {
            self.coming.clear();
        }
        self.coming.push((Arc::new(Ready::new(set)), (part.of > 1).then(|| place.shown())));
        if part.nth + 1 == part.of {
            self.whole = std::mem::take(&mut self.coming);
        }
    }

    /// What a frame that shows the canvas at `place` shows: its own, where it
    /// had them or one at the same place did, which may be finer, or where
    /// those are the `latest`, as the page has changed since the whole of it
    pub fn shown(&self, place: Place, latest: bool) -> Option<Shown> {
        let own = self.own.as_ref().filter(|(_, at)| latest || *at == place || self.whole.is_empty());
        own.map(|(own, _)| Shown(vec![(own.clone(), None)])).or_else(|| (!self.whole.is_empty()).then(|| Shown(self.whole.clone())))
    }
}

#[repr(C)]
struct Constants {
    scale: [f32; 2],
    offset: [f32; 2],
    size: [f32; 2],
    half_width: f32,
    parts: f32,
}

/// Draws them, on the present thread's queue
pub struct Pass {
    device: ID3D12Device,
    root: ID3D12RootSignature,
    strokes: ID3D12PipelineState,
    target: ID3D12DescriptorHeap,
    list: ID3D12GraphicsCommandList,
    /// Each frame's commands and what it read, till the GPU's done with it
    frames: Vec<(ID3D12CommandAllocator, u64, Vec<ID3D12Resource>)>,
}

fn broke(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |error| format!("outlines: {what}: {error}")
}

fn compiled(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob, String> {
    let (mut code, mut errors) = (None, None);
    unsafe { D3DCompile(SHADER.as_ptr().cast(), SHADER.len(), None, None, None, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut errors)) }
        .map_err(|error| errors.map_or_else(|| error.to_string(), |errors: ID3DBlob| String::from_utf8_lossy(bytes_of(&errors)).into_owned()))?;
    code.ok_or_else(|| "no code".into())
}

fn bytes_of(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn code_of(blob: &ID3DBlob) -> D3D12_SHADER_BYTECODE {
    unsafe { D3D12_SHADER_BYTECODE { pShaderBytecode: blob.GetBufferPointer(), BytecodeLength: blob.GetBufferSize() } }
}

impl Pass {
    pub fn new(device: &ID3D12Device) -> Result<Self, String> {
        let constants = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: (size_of::<Constants>() / 4) as u32 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let signature = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 1, pParameters: &constants, Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT, ..Default::default() };
        let mut blob = None;
        unsafe { D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None) }.map_err(broke("root signature"))?;
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, bytes_of(&blob.ok_or("no root signature")?)) }.map_err(broke("root signature"))?;
        let element = |name: PCSTR, format, offset| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: name,
            SemanticIndex: 0,
            Format: format,
            InputSlot: 0,
            AlignedByteOffset: offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
            InstanceDataStepRate: 1,
        };
        let layout = [element(s!("FIRST"), DXGI_FORMAT_R32G32B32A32_FLOAT, 0), element(s!("LAST"), DXGI_FORMAT_R32G32B32A32_FLOAT, 16), element(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 32)];
        let (vertex, pixel) = (compiled(s!("strokes"), s!("vs_5_0"))?, compiled(s!("shown"), s!("ps_5_0"))?);
        let over = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
        formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // Only read while the pipeline's made
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: code_of(&vertex),
            PS: code_of(&pixel),
            BlendState: D3D12_BLEND_DESC { RenderTarget: [over; 8], ..Default::default() },
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() },
            InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: layout.as_ptr(), NumElements: layout.len() as u32 },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            RTVFormats: formats,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let strokes = unsafe { device.CreateGraphicsPipelineState(&desc) }.map_err(broke("pipeline"))?;
        let heap = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() };
        let target = unsafe { device.CreateDescriptorHeap(&heap) }.map_err(broke("target"))?;
        let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(broke("commands"))?;
        let list: ID3D12GraphicsCommandList = unsafe { device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None) }.map_err(broke("commands"))?;
        unsafe { list.Close() }.map_err(broke("commands"))?;
        Ok(Pass { device: device.clone(), root, strokes, target, list, frames: vec![(allocator, 0, Vec::new())] })
    }

    fn buffer(&self, size: usize, heap: D3D12_HEAP_TYPE) -> Result<ID3D12Resource, String> {
        let properties = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let state = match heap {
            D3D12_HEAP_TYPE_UPLOAD => D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_HEAP_TYPE_READBACK => D3D12_RESOURCE_STATE_COPY_DEST,
            _ => D3D12_RESOURCE_STATE_COMMON,
        };
        let mut buffer: Option<ID3D12Resource> = None;
        unsafe { self.device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut buffer) }.map_err(broke("buffer"))?;
        buffer.ok_or_else(|| "no buffer".into())
    }

    /// `set`'s buffer, made and copied to by the frame that first draws it
    fn ready(&self, set: &Ready, read: &mut Vec<ID3D12Resource>) -> Result<ID3D12Resource, String> {
        let mut kept = set.buffer.lock().unwrap();
        if let Some(buffer) = &*kept {
            return Ok(buffer.clone());
        }
        let strokes = std::mem::take(&mut *set.strokes.lock().unwrap());
        let bytes = size_of_val(&*strokes);
        let written = self.buffer(bytes, D3D12_HEAP_TYPE_UPLOAD)?;
        let mut at = std::ptr::null_mut();
        unsafe {
            written.Map(0, None, Some(&mut at)).map_err(broke("map"))?;
            std::ptr::copy_nonoverlapping(strokes.as_ptr().cast::<u8>(), at.cast(), bytes);
            written.Unmap(0, None);
        }
        let buffer = if bytes <= SMALL {
            written
        } else {
            let own = self.buffer(bytes, D3D12_HEAP_TYPE_DEFAULT)?;
            unsafe {
                self.list.CopyBufferRegion(&own, 0, &written, 0, bytes as u64);
                self.list.ResourceBarrier(&[moved(&own, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER)]);
            }
            read.push(written);
            own
        };
        *kept = Some(buffer.clone());
        Ok(buffer)
    }

    /// Clears `target`, the swap chain's, to `background` and draws `shown`
    /// at `view` of `size` pixels. `fence` passes `frame` once it's drawn, as
    /// the caller signals after what it draws over it
    pub fn draw(&mut self, queue: &ID3D12CommandQueue, target: &ID3D12Resource, background: [f32; 4], shown: &Shown, view: &View, size: (u32, u32), (fence, frame): (&ID3D12Fence, u64)) -> Result<(), String> {
        let done = unsafe { fence.GetCompletedValue() };
        // What the GPU's done with goes at once
        self.frames.iter_mut().filter(|(_, at, _)| *at <= done).for_each(|(.., read)| read.clear());
        let index = match self.frames.iter().position(|(_, at, _)| *at <= done) {
            Some(index) => index,
            None => {
                let allocator = unsafe { self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(broke("commands"))?;
                self.frames.push((allocator, 0, Vec::new()));
                self.frames.len() - 1
            }
        };
        let mut read = Vec::new();
        let list = &self.list;
        unsafe {
            self.frames[index].0.Reset().map_err(broke("commands"))?;
            list.Reset(&self.frames[index].0, None).map_err(broke("commands"))?;
            list.ResourceBarrier(&[moved(target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            let into = self.target.GetCPUDescriptorHandleForHeapStart();
            self.device.CreateRenderTargetView(target, None, into);
            list.OMSetRenderTargets(1, Some(&into), false, None);
            list.ClearRenderTargetView(into, &background, None);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&self.strokes);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            list.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size.0 as f32, Height: size.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 }]);
        }
        let mut result = Ok(());
        for (i, (set, of)) in shown.0.iter().enumerate() {
            // Not where one after it is drawn
            let over = shown.0[i + 1..].iter().map(|(_, of)| *of);
            let clips = part(*of, over, view, size);
            if set.runs.is_empty() || clips.is_empty() {
                continue;
            }
            match self.ready(set, &mut read) {
                Ok(buffer) => {
                    self.set(set, &buffer, view, size, &clips);
                    read.push(buffer);
                }
                Err(error) => result = Err(error),
            }
        }
        unsafe {
            self.list.ResourceBarrier(&[moved(target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
            self.list.Close().map_err(broke("commands"))?;
            queue.ExecuteCommandLists(&[Some(self.list.cast().map_err(broke("commands"))?)]);
        }
        (self.frames[index].1, self.frames[index].2) = (frame, read);
        result
    }

    /// Those of `set` within `clips`
    fn set(&self, set: &Ready, buffer: &ID3D12Resource, view: &View, size: (u32, u32), clips: &[IRect]) {
        let to = Pixels::of(view, size);
        let scale = [to.scale.0 / set.scale, to.scale.1 / set.scale];
        let offset = [(set.from.0 - view.x) * to.scale.0, (set.from.1 - view.y) * to.scale.1];
        let half = set.width * view.dpr as f32 / 2.0;
        let mut constants = Constants { scale: scale.map(|s| s as f32), offset: offset.map(|o| o as f32), size: [size.0 as f32, size.1 as f32], half_width: half, parts: 1.0 };
        let count = set.runs.last().map_or(0, |run| run.first + run.count);
        let all = D3D12_VERTEX_BUFFER_VIEW { BufferLocation: unsafe { buffer.GetGPUVirtualAddress() }, SizeInBytes: count * size_of::<Stroke>() as u32, StrideInBytes: size_of::<Stroke>() as u32 };
        unsafe { self.list.IASetVertexBuffers(0, Some(&[all])) };
        // As far from a curve as a tenth of a pixel at most, for a quarter of
        // a circle that long, in a power of two, so more's drawn in one go
        let parts = |run: &Run| (((run.curved as f64 * scale[0]).sqrt() * 1.37).ceil().max(1.0) as u32).next_power_of_two().min(128);
        for clip in clips {
            let reach = half as f64 + 1.0;
            // Where that is in the set's units
            let bounds = [
                (((clip.left as f64 - reach) - offset[0]) / scale[0]) as f32,
                (((clip.top as f64 - reach) - offset[1]) / scale[1]) as f32,
                (((clip.right as f64 + reach) - offset[0]) / scale[0]) as f32,
                (((clip.bottom as f64 + reach) - offset[1]) / scale[1]) as f32,
            ];
            let seen = |run: &&Run| run.bounds[0] <= bounds[2] && run.bounds[2] >= bounds[0] && run.bounds[1] <= bounds[3] && run.bounds[3] >= bounds[1];
            unsafe { self.list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: clip.left, top: clip.top, right: clip.right, bottom: clip.bottom }]) };
            joined(set.runs.iter().filter(seen), parts, |first, count, parts| unsafe {
                constants.parts = parts as f32;
                self.constants(&constants);
                self.list.DrawInstanced(2 * (parts + 1), count, 0, first);
            });
        }
    }

    unsafe fn constants(&self, constants: &Constants) {
        self.list.SetGraphicsRoot32BitConstants(0, (size_of::<Constants>() / 4) as u32, (constants as *const Constants).cast(), 0);
    }
}

/// Draws runs next to each other that are drawn alike as one
fn joined<'a>(runs: impl Iterator<Item = &'a Run>, how: impl Fn(&Run) -> u32, mut draw: impl FnMut(u32, u32, u32)) {
    let mut last: Option<(u32, u32, u32)> = None;
    for run in runs {
        let how = how(run);
        last = match last {
            Some((first, count, same)) if first + count == run.first && same == how => Some((first, count + run.count, same)),
            other => {
                if let Some((first, count, how)) = other {
                    draw(first, count, how);
                }
                Some((run.first, run.count, how))
            }
        };
    }
    if let Some((first, count, how)) = last {
        draw(first, count, how);
    }
}

/// A unit of the canvas in the window's pixels, across and down
struct Pixels {
    scale: (f64, f64),
}

impl Pixels {
    fn of(view: &View, size: (u32, u32)) -> Self {
        let (px, (sx, sy)) = (view.px(size.0) as f64, view.stretch(size));
        Pixels { scale: (px * sx, px * sy) }
    }

    fn at(&self, view: &View, r: Rect) -> IRect {
        let to = |at: f32, from: f64, scale: f64| ((at as f64 - from) * scale).round().clamp(-1e6, 1e6) as i32;
        IRect::from_ltrb(to(r.left, view.x, self.scale.0), to(r.top, view.y, self.scale.1), to(r.right, view.x, self.scale.0), to(r.bottom, view.y, self.scale.1))
    }
}

/// The pixels of `size` in part `of` of the canvas and none of those `over` it
fn part(of: Option<Rect>, over: impl Iterator<Item = Option<Rect>>, view: &View, size: (u32, u32)) -> Vec<IRect> {
    let to = Pixels::of(view, size);
    let all = IRect::from_wh(size.0 as i32, size.1 as i32);
    let mut region = skia_safe::Region::new();
    let Some(shown) = of.map_or(Some(all), |of| IRect::intersect(&to.at(view, of), &all)) else { return Vec::new() };
    region.set_rect(shown);
    for over in over {
        region.op_rect(over.map_or(all, |over| to.at(view, over)), skia_safe::region::RegionOp::Difference);
    }
    skia_safe::region::Iterator::new(&region).collect()
}

fn moved(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // Only borrowed, for as long as the call
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

#[cfg(test)]
pub mod tests {
    use super::super::present::Device;
    use super::*;

    /// Those `shown` at `view` drawn on black, as RGBA, and how long the GPU
    /// took of it, in ms, the second time
    pub fn drawn(shown: &Shown, view: &View, size: (u32, u32)) -> (Vec<u8>, f64) {
        let device = Device::open().unwrap().device;
        let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&Default::default()) }.unwrap();
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let mut pass = Pass::new(&device).unwrap();
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: size.0 as u64,
            Height: size.1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let mut target: Option<ID3D12Resource> = None;
        unsafe { device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut target) }.unwrap();
        let target = target.unwrap();
        let mut took = 0.0;
        for frame in 1..=3 {
            let start = std::time::Instant::now();
            pass.draw(&queue, &target, [0.0, 0.0, 0.0, 1.0], shown, view, size, (&fence, frame)).unwrap();
            unsafe {
                queue.Signal(&fence, frame).unwrap();
                fence.SetEventOnCompletion(frame, Default::default()).unwrap();
            }
            took = start.elapsed().as_secs_f64() * 1000.0;
        }
        let pitch = (size.0 * 4).next_multiple_of(256);
        let back = pass.buffer((pitch * size.1) as usize, D3D12_HEAP_TYPE_READBACK).unwrap();
        let mut rgba = Vec::with_capacity((size.0 * size.1 * 4) as usize);
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let from = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&target), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } };
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R8G8B8A8_UNORM, Width: size.0, Height: size.1, Depth: 1, RowPitch: pitch } };
            let to = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&back), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint } };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            queue.Signal(&fence, 9).unwrap();
            fence.SetEventOnCompletion(9, Default::default()).unwrap();
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            for y in 0..size.1 {
                rgba.extend_from_slice(std::slice::from_raw_parts(at.cast::<u8>().add((y * pitch) as usize), size.0 as usize * 4));
            }
            back.Unmap(0, None);
        }
        (rgba, took)
    }
}
