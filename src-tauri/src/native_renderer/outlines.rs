//! Outline mode, as Ligma draws it
//!
//! Figma makes an outline of every layer in view again for each frame it
//! draws: 0.3 s a frame for a page of 34,000 layers. So it isn't had to, and
//! they're made here of the page's layers instead (see `outline_layers.rs`),
//! kept on the GPU and drawn at whatever view a frame's at. Layers' own
//! strokes are outlined where they're 4 pixels wide or more, and groups have
//! dashed boxes, as in Figma

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use windows::core::{s, Interface, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::outline_layers::COLORS;
use super::render::{trace, View};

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

/// Of so many points each, more where an outline has more, those out of view
/// aren't drawn
const RUN: u32 = 256;
/// How far a layer's stroke goes from its outline for Figma to outline it too,
/// in CSS pixels
const SHOWS: f32 = 4.0;
/// How wide outlines are, and how long the dashes of groups' boxes and what's
/// between them, in those
const WIDTH: f32 = 1.0;
const DASHES: (f32, f32) = (8.0, 4.0);
/// How long the dashes of strokes' outlines and what's between them are, in
/// units of the canvas
const DOTS: f32 = 2.0;

/// The least a layer's stroke that's outlined at `zoom` goes from its outline,
/// in units of the canvas. A little less than it should be, for the zoom's
/// last digit
pub fn narrowest(zoom: f64) -> f32 {
    SHOWS / zoom as f32 * 0.999
}

/// A point of an outline, in units of the canvas from its part's corner, and
/// how it goes on from it
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    at: [f32; 2],
    /// How far the layer's stroke that it's the outline of goes in the lowest
    /// 16 bits, see `width_bits`, then which of `COLORS` it is, and `LINE` or
    /// `CURVE`
    style: u32,
}

/// A line to the next point
pub const LINE: u32 = 1 << 24;
/// A curve to the third point from it, with its handles between them
pub const CURVE: u32 = 2 << 24;
/// A dashed line to the next point
const DASHED: u32 = 4 << 24;

/// How far a stroke goes in units of the canvas, in 2048ths of a power of two.
/// 0 for an outline that always shows
fn width_bits(width: f32) -> u32 {
    if width > 0.0 { ((width.log2() + 16.0) * 2048.0).round().clamp(1.0, 65535.0) as u32 } else { 0 }
}

/// An outline's points in a layer's own units, each with whether it goes on as
/// a `LINE` or a `CURVE`, or is where a part of it ends
#[derive(Debug, Default, PartialEq)]
pub struct Line {
    points: Vec<[f32; 2]>,
    goes: Vec<u8>,
}

impl Line {
    fn push(&mut self, at: [f32; 2], goes: u32) {
        self.points.push(at);
        self.goes.push((goes >> 24) as u8);
    }

    fn goes_on(&mut self, goes: u32) {
        if let Some(last) = self.goes.last_mut() {
            *last = (goes >> 24) as u8;
        }
    }

    pub fn start(&mut self, at: [f32; 2]) {
        self.push(at, 0);
    }

    pub fn line(&mut self, to: [f32; 2]) {
        self.goes_on(LINE);
        self.push(to, 0);
    }

    pub fn curve(&mut self, leaving: [f32; 2], coming: [f32; 2], to: [f32; 2]) {
        self.goes_on(CURVE);
        self.push(leaving, 0);
        self.push(coming, 0);
        self.push(to, 0);
    }

    /// Takes no more memory than it has to, once it's whole
    pub fn fit(&mut self) {
        self.points.shrink_to_fit();
        self.goes.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Each point and how it goes on
    pub fn points(&self) -> impl Iterator<Item = ([f32; 2], u32)> + Clone + '_ {
        self.points.iter().zip(&self.goes).map(|(at, goes)| (*at, (*goes as u32) << 24))
    }
}

/// Outlines next to each other, and where they are
#[derive(Clone, Copy, Debug)]
struct Run {
    first: u32,
    count: u32,
    /// The left, top, right and bottom of them on the canvas, their ends and
    /// handles
    bounds: [f32; 4],
    /// The longest curve's length
    curved: f32,
    /// The furthest a stroke goes that one's of, infinite where one always
    /// shows
    width: f32,
}

impl Run {
    /// Whether any of it can be seen
    fn seen(&self, view: &View, size: (u32, u32)) -> bool {
        // As far as a line's reach past its points
        let past = 4.0 / view.px(size.0) as f64;
        let [left, top, right, bottom] = self.bounds.map(f64::from);
        self.width >= narrowest(view.zoom) && left <= view.x + view.w + past && right >= view.x - past && top <= view.y + view.h + past && bottom >= view.y - past
    }

    /// How many parts to draw its curves in, as far from one as a tenth of a
    /// pixel at most, for a quarter of a circle that long, in a power of two,
    /// so more's drawn in one go. `scale` is pixels a unit of the canvas
    fn parts(&self, scale: f64) -> u32 {
        (((self.curved as f64 * scale).sqrt() * 1.37).ceil().max(1.0) as u32).next_power_of_two().min(128)
    }
}

/// How much of a buffer a part takes, which the biggest of most layers fits
/// in, and how many are in one. Each in one of its own took a third of a
/// second to make as outline mode went on
const SLOT: usize = 64 << 10;
const SLOTS: usize = 32;

/// A buffer on the GPU, and which of its slots have nothing in them
struct Block {
    buffer: ID3D12Resource,
    free: Mutex<u32>,
}

/// Where a part's points are on the GPU, for as long as it or a frame has it
struct Slot {
    block: Arc<Block>,
    index: u32,
}

impl Slot {
    fn from(&self) -> u64 {
        self.index as u64 * SLOT as u64
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.block.free.lock().unwrap() |= 1 << self.index;
    }
}

/// What a frame reads, till the GPU's done with it
enum Read {
    Written(#[allow(dead_code)] ID3D12Resource),
    Slot(#[allow(dead_code)] Arc<Slot>),
}

/// Some of the outlines of a page, in order, to be drawn
pub struct Chunk {
    /// Where its points are from on the canvas
    from: (f64, f64),
    runs: Vec<Run>,
    count: u32,
    /// Its points, till they're the GPU's, and where it has them from then on
    written: Mutex<Vec<Point>>,
    slot: Mutex<Option<Arc<Slot>>>,
}

impl Chunk {
    pub fn new(from: (f64, f64), points: usize) -> Self {
        Chunk { from, runs: Vec::new(), count: 0, written: Mutex::new(Vec::with_capacity(points + 3)), slot: Mutex::new(None) }
    }

    /// Adds an outline over those before, of `COLORS[color]`, that always
    /// shows, or of a stroke that goes as far as `width`
    pub fn add(&mut self, points: impl Iterator<Item = ([f32; 2], u32)>, color: u32, width: f32, dashed: bool) {
        let all = self.written.get_mut().unwrap();
        let first = all.len();
        let style = color << 16 | width_bits(width);
        all.extend(points.map(|(at, goes)| Point { at, style: style | if dashed && goes != 0 { DASHED } else { goes } }));
        let points = &all[first..];
        if points.is_empty() {
            return;
        }
        let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut curved = 0f32;
        for (i, point) in points.iter().enumerate() {
            let at = [(point.at[0] as f64 + self.from.0) as f32, (point.at[1] as f64 + self.from.1) as f32];
            bounds = [bounds[0].min(at[0]), bounds[1].min(at[1]), bounds[2].max(at[0]), bounds[3].max(at[1])];
            if point.style & CURVE != 0 {
                curved = curved.max(points[i..i + 4].windows(2).map(|p| (p[1].at[0] - p[0].at[0]).hypot(p[1].at[1] - p[0].at[1])).sum());
            }
        }
        let width = if width > 0.0 { width } else { f32::INFINITY };
        let count = points.len() as u32;
        self.count += count;
        match self.runs.last_mut().filter(|run| run.count < RUN) {
            Some(run) => {
                run.count += count;
                run.bounds = [run.bounds[0].min(bounds[0]), run.bounds[1].min(bounds[1]), run.bounds[2].max(bounds[2]), run.bounds[3].max(bounds[3])];
                run.curved = run.curved.max(curved);
                run.width = run.width.max(width);
            }
            None => self.runs.push(Run { first: first as u32, count, bounds, curved, width }),
        }
    }
}

/// What a frame shows outlines from
#[derive(Clone)]
pub struct Shown {
    /// The same for frames that show the same
    id: u64,
    /// Each over those before
    chunks: Arc<Vec<Arc<Chunk>>>,
}

impl Shown {
    pub fn new(chunks: Vec<Arc<Chunk>>) -> Self {
        static IDS: AtomicU64 = AtomicU64::new(1);
        Shown { id: IDS.fetch_add(1, Ordering::Relaxed), chunks: Arc::new(chunks) }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

#[repr(C)]
struct Constants {
    scale: [f32; 2],
    offset: [f32; 2],
    size: [f32; 2],
    half_width: f32,
    parts: f32,
    /// `width_bits` of `narrowest`
    narrowest: u32,
    /// How long dashes and what's between them are, in pixels, and those of
    /// strokes' outlines
    dash: f32,
    gap: f32,
    dots: f32,
    colors: [u32; 16],
}

/// Draws them, on the present thread's queue
pub struct Pass {
    device: ID3D12Device,
    root: ID3D12RootSignature,
    strokes: ID3D12PipelineState,
    target: ID3D12DescriptorHeap,
    list: ID3D12GraphicsCommandList,
    /// Each frame's commands and what it read, till the GPU's done with it
    frames: Vec<(ID3D12CommandAllocator, u64, Vec<Read>)>,
    /// Those that parts are in
    blocks: Vec<Weak<Block>>,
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
        let start = Instant::now();
        let constants = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: (size_of::<Constants>() / 4) as u32 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let signature = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 1, pParameters: &constants, Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT, ..Default::default() };
        let mut blob = None;
        unsafe { D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None) }.map_err(broke("root signature"))?;
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, bytes_of(&blob.ok_or("no root signature")?)) }.map_err(broke("root signature"))?;
        // One for each point, which has those after it from the same buffer,
        // further on
        let element = |index: u32, format, offset| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: if offset == 0 { s!("AT") } else { s!("STYLE") },
            SemanticIndex: index,
            Format: format,
            InputSlot: index,
            AlignedByteOffset: offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
            InstanceDataStepRate: 1,
        };
        let at = |index| element(index, DXGI_FORMAT_R32G32_FLOAT, 0);
        let layout = [at(0), at(1), at(2), at(3), element(0, DXGI_FORMAT_R32_UINT, 8)];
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
        trace(|| format!("  outlines: ready to draw in {:.1?}", start.elapsed()));
        Ok(Pass { device: device.clone(), root, strokes, target, list, frames: vec![(allocator, 0, Vec::new())], blocks: Vec::new() })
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
        unsafe { self.device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED, &desc, state, None, &mut buffer) }.map_err(broke("buffer"))?;
        buffer.ok_or_else(|| "no buffer".into())
    }

    /// A slot for so many bytes, in a buffer of its own where it's bigger
    fn slot(&mut self, bytes: usize) -> Result<Arc<Slot>, String> {
        let mut block = None;
        if bytes <= SLOT {
            self.blocks.retain(|block| block.strong_count() > 0);
            block = self.blocks.iter().filter_map(Weak::upgrade).find(|block| *block.free.lock().unwrap() != 0);
        }
        let block = match block {
            Some(block) => block,
            None if bytes <= SLOT => {
                let block = Arc::new(Block { buffer: self.buffer(SLOT * SLOTS, D3D12_HEAP_TYPE_DEFAULT)?, free: Mutex::new(u32::MAX) });
                self.blocks.push(Arc::downgrade(&block));
                block
            }
            None => Arc::new(Block { buffer: self.buffer(bytes, D3D12_HEAP_TYPE_DEFAULT)?, free: Mutex::new(1) }),
        };
        let index = {
            let mut free = block.free.lock().unwrap();
            let index = free.trailing_zeros();
            *free &= !(1 << index);
            index
        };
        Ok(Arc::new(Slot { block, index }))
    }

    /// Has the GPU take the points of those of `chunks` it doesn't have yet,
    /// before any's drawn
    fn take(&mut self, chunks: &[(&Chunk, Vec<&Run>)], read: &mut Vec<Read>) -> Result<(), String> {
        let new: Vec<&Chunk> = chunks.iter().map(|(chunk, _)| *chunk).filter(|chunk| chunk.slot.lock().unwrap().is_none()).collect();
        // Each point's drawn with the three after it
        let size = |chunk: &Chunk| (chunk.count as usize + 3) * size_of::<Point>();
        if new.is_empty() {
            return Ok(());
        }
        let start = Instant::now();
        let slots = new.iter().map(|chunk| self.slot(size(chunk))).collect::<Result<Vec<_>, _>>()?;
        let written = self.buffer(new.iter().map(|chunk| size(chunk)).sum(), D3D12_HEAP_TYPE_UPLOAD)?;
        let mut into = std::ptr::null_mut();
        unsafe { written.Map(0, None, Some(&mut into)) }.map_err(broke("map"))?;
        let mut at = 0;
        let mut touched: Vec<&ID3D12Resource> = Vec::new();
        for (chunk, slot) in new.iter().zip(&slots) {
            let mut points = std::mem::take(&mut *chunk.written.lock().unwrap());
            points.extend([Point { at: [0.0; 2], style: 0 }; 3]);
            let bytes = size_of_val(&*points);
            debug_assert_eq!(bytes, size(chunk));
            unsafe {
                std::ptr::copy_nonoverlapping(points.as_ptr().cast::<u8>(), into.cast::<u8>().add(at), bytes);
                self.list.CopyBufferRegion(&slot.block.buffer, slot.from(), &written, at as u64, bytes as u64);
            }
            at += bytes;
            if !touched.contains(&&slot.block.buffer) {
                touched.push(&slot.block.buffer);
            }
            *chunk.slot.lock().unwrap() = Some(slot.clone());
        }
        let barriers: Vec<_> = touched.iter().map(|buffer| moved(buffer, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER)).collect();
        unsafe {
            written.Unmap(0, None);
            self.list.ResourceBarrier(&barriers);
        }
        read.push(Read::Written(written));
        trace(|| format!("  outlines: {} parts, {} KB, handed to the GPU in {:.1?}", new.len(), at >> 10, start.elapsed()));
        Ok(())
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
        let chunks: Vec<(&Chunk, Vec<&Run>)> = shown.chunks.iter().map(|chunk| (&**chunk, chunk.runs.iter().filter(|run| run.seen(view, size)).collect())).filter(|(_, seen): &(_, Vec<_>)| !seen.is_empty()).collect();
        unsafe {
            self.frames[index].0.Reset().map_err(broke("commands"))?;
            self.list.Reset(&self.frames[index].0, None).map_err(broke("commands"))?;
        }
        let mut result = self.take(&chunks, &mut read);
        let list = &self.list;
        unsafe {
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
        unsafe { list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 }]) };
        for (chunk, seen) in chunks {
            let Some(slot) = chunk.slot.lock().unwrap().clone() else { continue };
            let mut constants = self.set(chunk, &slot, view, size);
            read.push(Read::Slot(slot));
            let mut seen = seen.into_iter().peekable();
            let scale = constants.scale[0] as f64;
            // Each run with those next to it that are drawn alike
            while let Some(run) = seen.next() {
                let parts = run.parts(scale);
                let mut count = run.count;
                while let Some(more) = seen.next_if(|more| more.first == run.first + count && more.parts(scale) == parts) {
                    count += more.count;
                }
                unsafe {
                    if constants.parts != parts as f32 {
                        constants.parts = parts as f32;
                        self.constants(&constants);
                    }
                    self.list.DrawInstanced(2 * (parts + 1), count, 0, run.first);
                }
            }
        }
        unsafe {
            self.list.ResourceBarrier(&[moved(target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
            result = self.list.Close().map_err(broke("commands")).and(result);
            queue.ExecuteCommandLists(&[Some(self.list.cast().map_err(broke("commands"))?)]);
        }
        (self.frames[index].1, self.frames[index].2) = (frame, read);
        result
    }

    /// Has what's drawn next be of `chunk`, whose points are in `slot`
    fn set(&self, chunk: &Chunk, slot: &Slot, view: &View, size: (u32, u32)) -> Constants {
        let (px, (sx, sy)) = (view.px(size.0) as f64, view.stretch(size));
        let stride = size_of::<Point>() as u32;
        let from = |past: u32| D3D12_VERTEX_BUFFER_VIEW { BufferLocation: unsafe { slot.block.buffer.GetGPUVirtualAddress() } + slot.from() + (past * stride) as u64, SizeInBytes: (chunk.count + 3 - past) * stride, StrideInBytes: stride };
        unsafe { self.list.IASetVertexBuffers(0, Some(&[from(0), from(1), from(2), from(3)])) };
        Constants {
            scale: [px * sx, px * sy].map(|s| s as f32),
            offset: [(chunk.from.0 - view.x) * px * sx, (chunk.from.1 - view.y) * px * sy].map(|o| o as f32),
            size: [size.0 as f32, size.1 as f32],
            half_width: WIDTH * view.dpr as f32 / 2.0,
            // None yet, so they're handed over with the first
            parts: 0.0,
            narrowest: width_bits(narrowest(view.zoom)),
            dash: DASHES.0 * view.dpr as f32,
            gap: DASHES.1 * view.dpr as f32,
            dots: DOTS * px as f32,
            colors: std::array::from_fn(|i| COLORS.get(i).copied().unwrap_or_default()),
        }
    }

    unsafe fn constants(&self, constants: &Constants) {
        self.list.SetGraphicsRoot32BitConstants(0, (size_of::<Constants>() / 4) as u32, (constants as *const Constants).cast(), 0);
    }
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
