//! That what D3D12 finds wrong fails tests, with `--checks`

use crate::native_renderer::fast::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vello::wgpu;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier;
use windows::Win32::Graphics::Direct3D12::*;

use super::super::super::committed;
use super::super::super::draw::{pattern_shader, Img, Kit, IN_A_PIXEL, NEAREST, SMOOTHED};
use super::super::super::present::Device;
use super::super::super::rt;
use super::super::super::shader_cache::{ASKED_NS, KEEPS, MADE, SLOWEST};
use super::super::super::tree::{Drawer, Frame, Tree};
use super::super::super::validation;
use super::super::super::vello::{start, Kept, Plan, Vello};
use super::super::Gpu;
use super::picture::Picture;
use super::stage::Fixture;

/// What a test changes is as it was after it, though it fails
#[test]
fn settings_put_back() {
    static ROOM: AtomicUsize = AtomicUsize::new(48);
    let failed = std::panic::catch_unwind(|| {
        let _room = super::Set::to(&ROOM, 12);
        assert_eq!(ROOM.load(Ordering::Relaxed), 48, "as it's meant to fail");
    });
    assert!(failed.is_err() && ROOM.load(Ordering::Relaxed) == 48, "checks::settings_put_back: left at {ROOM:?}");
}

/// Something asked wrong of the device of any thread is heard of: Skia's,
/// which the present thread and what copies images have too, Vello's and
/// that of effects
#[test]
fn heard() {
    if !validation::enable() {
        return println!("checks::heard: only with --checks");
    }
    let device = Device::open().unwrap();
    let raw = |adapter: &Result<wgpu::Adapter, String>| {
        let (device, _queue) = pollster::block_on(adapter.as_ref().unwrap().request_device(&Default::default())).unwrap();
        let raw: ID3D12Device = unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }.unwrap().raw_device().clone();
        raw
    };
    for (whose, device) in [("Skia's", device.device.clone()), ("Vello's", raw(&device.adapters.vello)), ("effects'", raw(&device.adapters.effects))] {
        *validation::EXPECTED.lock().unwrap() = Some(Vec::new());
        // Of no size
        let desc = D3D12_HEAP_DESC { Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, ..Default::default() };
        let mut heap: Option<ID3D12Heap> = None;
        let made = unsafe { device.CreateHeap(&desc, &mut heap) };
        let heard = validation::EXPECTED.lock().unwrap().take().unwrap();
        assert!(made.is_err() && heard.len() == 1 && heard[0].starts_with("ERROR"), "checks::heard: {heard:?} of {whose} device");
    }
}

/// Keeps the GPU from what's asked of `gpu` from now on till it's let go, so
/// all of it's certain to be under way
struct Behind(ID3D12Fence);

impl Behind {
    fn hold(gpu: &Gpu) -> Self {
        let fence: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        unsafe { gpu.queue.Wait(&fence, 1) }.unwrap();
        *validation::EXPECTED.lock().unwrap() = Some(Vec::new());
        // Let go in the end, should something wait for the GPU
        let later = SendFence(fence.clone());
        std::thread::spawn(move || {
            let later = later;
            std::thread::sleep(super::within(2));
            unsafe { later.0.Signal(1) }.unwrap();
        });
        Behind(fence)
    }

    /// Whether it's still held
    fn holds(&self) -> bool {
        unsafe { self.0.GetCompletedValue() == 0 }
    }

    /// Lets it go on, and what was found wrong meanwhile
    fn found(self, gpu: &mut Gpu) -> Vec<String> {
        unsafe { self.0.Signal(1) }.unwrap();
        let _ = gpu.context.flush_submit_and_sync_cpu();
        validation::EXPECTED.lock().unwrap().take().unwrap()
    }
}

/// The patterns test scene, and a pattern in it
fn a_pattern() -> (Tree, rt::Paint) {
    let fixture = Fixture::open(&super::data().join("scenes/patterns.zip"));
    let mut tree = Tree::new(rt::Schema::bundled());
    for frame in &fixture.frames {
        tree.apply(&Frame::parse(frame.clone()).unwrap()).unwrap();
    }
    let paints = tree.forest.nodes.values().filter_map(|node| node.geometry.as_ref()).flat_map(|geometry| &geometry.paints);
    let paint = paints.into_iter().find(|paint| paint.kind == Some(rt::PaintType::Pattern)).unwrap().clone();
    (tree, (*paint).clone())
}

/// 360 pixels each way of `paint`, at `scale` pixels a unit, as Skia draws it
/// from the picture its tile's kept as, which it does where that's seen in a
/// perspective, and from an image of its tile
fn both_ways(tree: &Tree, paint: &rt::Paint, scale: f32) -> [Picture; 2] {
    [false, true].map(|texels| {
        drawn(tree, scale, |drawer| {
            drawer.aa = texels;
            drawer.lens = (!texels).then(skia_safe::Matrix::new_identity);
            let shader = drawer.pattern(paint, skia_safe::Rect::from_wh(360.0 / scale, 360.0 / scale), None).unwrap().0;
            drawer.canvas.draw_paint(skia_safe::Paint::default().set_shader(shader));
        })
    })
}

/// 360 pixels each way of what `draw` does, at `scale` pixels a unit
fn drawn(tree: &Tree, scale: f32, draw: impl FnOnce(&mut Drawer)) -> Picture {
    let (images, kit) = (HashMap::default(), Kit::new());
    let mut surface = skia_safe::surfaces::raster_n32_premul((360, 360)).unwrap();
    let canvas = surface.canvas();
    canvas.scale((scale, scale));
    draw(&mut Drawer::new(tree, &images, &kit, canvas, 1.0));
    let (row, mut rgba) = (360 * 4, vec![0; 360 * 360 * 4]);
    let info = skia_safe::ImageInfo::new((360, 360), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    assert!(surface.read_pixels(&info, &mut rgba, row, (0, 0)));
    Picture { width: 360, height: 360, rgba }
}

/// What reaches past its cell is drawn over the cells before it and under
/// those after, row by row and each from left to right, as Figma does
#[test]
fn pattern_past_its_cell() {
    let (tree, plain) = a_pattern();
    let (source, frame) = (plain.pattern_source_node_id.unwrap(), plain.pattern_source_absolute_bounds.unwrap().to_skia());
    for kind in [rt::PatternTileType::Rectangular, rt::PatternTileType::HorizontalHexagonal, rt::PatternTileType::VerticalHexagonal] {
        // Its source is a third wider and higher than its cell
        let paint = rt::Paint { pattern_spacing: Some([-0.25, -0.25]), pattern_scale: Some(1.0), pattern_tile_type: Some(kind), ..plain.clone() };
        let one_by_one = drawn(&tree, 5.0, |drawer| {
            let (cw, ch) = (frame.width() * 0.75, frame.height() * 0.75);
            for (row, column) in (-2..8).flat_map(|row| (-2..8).map(move |column| (row, column))) {
                let (x, y) = match kind {
                    rt::PatternTileType::HorizontalHexagonal if row % 2 != 0 => (cw / 2.0, 0.0),
                    rt::PatternTileType::VerticalHexagonal if column % 2 != 0 => (0.0, ch / 2.0),
                    _ => (0.0, 0.0),
                };
                drawer.canvas.save();
                drawer.canvas.translate((x + column as f32 * cw - frame.left, y + row as f32 * ch - frame.top));
                drawer.draw(source);
                drawer.canvas.restore();
            }
        });
        for (way, picture) in ["picture", "image"].into_iter().zip(both_ways(&tree, &paint, 5.0)) {
            // More than an edge that's smoothed in one alone is
            let apart = one_by_one.apart(&picture, 128);
            if apart.pixels > 100 {
                super::fail(&format!("checks::pattern_past_its_cell {kind:?}"), &[("one by one", &one_by_one), (way, &picture)], &format!("{way}: {} pixels apart", apart.pixels));
            }
        }
    }
}

/// Tiles of a pixel or less look from afar as big ones do on average, though
/// what's in each is too small to see alone
#[test]
fn pattern_of_tiny_tiles() {
    let (tree, plain) = a_pattern();
    let looks = |size: f32| {
        let paint = rt::Paint { pattern_spacing: Some([0.0, 0.0]), pattern_scale: Some(size), pattern_tile_type: Some(rt::PatternTileType::Rectangular), ..plain.clone() };
        let [picture, _] = both_ways(&tree, &paint, 1.0);
        [0, 1, 2, 3].map(|part| picture.rgba.iter().skip(part).step_by(4).map(|&v| v as f32).sum::<f32>() / (360.0 * 360.0))
    };
    let big = looks(1.0);
    for size in [0.1, 0.05, 0.03, 0.02, 0.005] {
        let tiny = looks(size);
        assert!(tiny.iter().zip(&big).all(|(a, b)| (a - b).abs() < 20.0), "{tiny:.0?} on average at {size}, {big:.0?} at 1");
    }
}

/// What draws a pattern's tile takes the driver about as long to make as what
/// draws an image, which 0.2 s for each kind of shape held up all else a file
/// opened with
#[test]
fn pattern_made_quickly() {
    if super::software() {
        return;
    }
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let info = skia_safe::ImageInfo::new((4, 4), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let tile = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&[200; 64]), 16).unwrap();
    let keeps = super::Set::to(&KEEPS, false);
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros() as u64;
    // The least of a few, as the computer's at other things too
    let mut least = [f64::MAX; 2];
    for round in 0..4 {
        for (pattern, least) in least.iter_mut().enumerate() {
            // With a number of its own, as the driver keeps what it's made
            let own = |at: &str| {
                let source = format!("{at}{IN_A_PIXEL}");
                let own = source.replace("sum / 16.0", &format!("sum / 16.0 + half4({:e})", 1e-6 + (since % 1_000_000 * 4 + round) as f64 * 1e-11));
                assert_ne!(own, source);
                skia_safe::RuntimeEffect::make_for_shader(own, None).ok()
            };
            let shader = if pattern == 1 {
                let mut kit = Kit::new();
                kit.smoothed[0] = own(SMOOTHED);
                pattern_shader(&kit, &tile, [0.0; 2], [false; 2], true, &skia_safe::Matrix::new_identity(), &skia_safe::Matrix::scale((0.7, 0.7)), 1.0, true, None).unwrap()
            } else {
                let repeat = (skia_safe::TileMode::Repeat, skia_safe::TileMode::Repeat);
                let image = tile.to_shader(repeat, skia_safe::SamplingOptions::default(), None).unwrap();
                let footprint: Vec<u8> = [1.0 / 0.7, 0.0, 0.0, 1.0 / 0.7f32].iter().flat_map(|v| v.to_le_bytes()).collect();
                own(NEAREST).unwrap().make_shader(skia_safe::Data::new_copy(&footprint), &[image.into()], None).unwrap()
            };
            let mut paint = skia_safe::Paint::default();
            paint.set_shader(shader).set_anti_alias(true);
            let mut surface = gpu.surface(64, 64, 1).unwrap();
            let compiled = ASKED_NS.load(Ordering::Relaxed);
            let began = Instant::now();
            surface.canvas().draw_oval(skia_safe::Rect::from_wh(60.0, 50.0), &paint);
            let _ = gpu.context.flush_submit_and_sync_cpu();
            *least = least.min(began.elapsed().as_secs_f64() * 1e3 - (ASKED_NS.load(Ordering::Relaxed) - compiled) as f64 / 1e6);
        }
    }
    drop(keeps);
    let [image, pattern] = least;
    println!("checks::pattern_made_quickly: an image's {image:.1} ms, a pattern's {pattern:.1}");
    assert!(pattern < image * 4.0, "checks::pattern_made_quickly: {pattern:.1} ms, against {image:.1} for an image's");
}

/// An image Skia lets go of while the GPU's yet to copy it for Vello keeps
/// its memory till it has, its heap too where it shares one. So does one
/// Vello has already, only made ready to be copied, and one it never copies
/// as its device is lost
#[test]
fn images_let_go_of_under_way() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let mut vello = vello_of(&mut gpu);
    let smaller = |gpu: &mut Gpu, side: i32| {
        let info = skia_safe::ImageInfo::new((side * 4, side * 4), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&vec![255; (side * side * 64) as usize]), side as usize * 16).unwrap();
        let big = Img { image: super::super::upload(&mut gpu.context, image), original: (side as u32 * 4, side as u32 * 4), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
        let mut sheet = None;
        let small = super::super::halved(gpu, &mut sheet, &big, 2, false).unwrap();
        // Held for being made till the GPU has, which isn't what's checked
        let _ = gpu.context.flush_submit_and_sync_cpu();
        gpu.smaller.tidy(u64::MAX);
        small
    };
    // Each in heaps of another size, enough of them for a heap left empty to
    // be let go of
    for (at, (side, had, lost)) in [(32, false, false), (256, false, false), (32, true, false), (256, true, false), (32, true, true)].into_iter().enumerate() {
        // Each their own, as the last of those before may still be going
        let textures_gone = &GONE[at];
        let mut images: HashMap<String, Img> = (0..40).map(|at| (at.to_string(), smaller(&mut gpu, side))).collect();
        let mut scene = vello::Scene::new();
        let mut pictures = Vec::new();
        for (key, img) in &images {
            let picture = vello.picture(&key.as_str().into(), img, 0).expect("a picture");
            scene.draw_image(&vello::peniko::ImageBrush::new(picture), vello::kurbo::Affine::IDENTITY);
            pictures.push((key.as_str().into(), 0));
        }
        if had {
            vello.render(&gpu.device, &gpu.queue, &scene, 256, 256, 0, &pictures, &Plan::new(), Kept::NOT).unwrap();
            // Skia reads them again, so they're made ready again
            let mut surface = gpu.surface(64, 64, 1).unwrap();
            for img in images.values() {
                surface.canvas().draw_image(&img.image, (0, 0), None);
            }
            let _ = gpu.context.flush_submit_and_sync_cpu();
        }
        for img in images.values() {
            let (backend, _) = skia_safe::gpu::images::get_backend_texture_from_image(&img.image, false).unwrap();
            let notifier = backend.d3d_texture_resource_info().unwrap().resource.cast::<ID3DDestructionNotifier>().unwrap();
            unsafe { notifier.RegisterDestructionCallback(Some(gone), std::ptr::from_ref(textures_gone).cast()) }.unwrap();
        }
        let behind = Behind::hold(&gpu);
        if lost {
            vello.lose();
        }
        let rendered = vello.render(&gpu.device, &gpu.queue, &scene, 256, 256, 0, &pictures, &Plan::new(), Kept::NOT);
        assert!(lost || rendered.is_ok());
        images.clear();
        vello.keep_pictures(&images, usize::MAX);
        vello.collect();
        gpu.context.purge_unlocked_resources(skia_safe::gpu::PurgeResourceOptions::AllResources);
        // Only as it submits does it let go of what was drawn before
        let mut surface = gpu.surface(64, 64, 1).unwrap();
        surface.canvas().clear(skia_safe::Color::WHITE);
        let _ = gpu.context.flush_and_submit();
        committed::trim();
        let early = textures_gone.load(Ordering::Relaxed);
        assert!(behind.holds(), "checks::images_let_go_of_under_way: the GPU was waited for");
        let found = behind.found(&mut gpu);
        assert_eq!(early, 0, "checks::images_let_go_of_under_way: {side} pixels wide, had {had}, lost {lost}: gone before the GPU was done with them");
        assert!(found.is_empty(), "checks::images_let_go_of_under_way: {side} pixels wide, had {had}, lost {lost}: {found:#?}");
        // Gone since, or nothing would have been checked
        vello.release(&images);
        gpu.context.purge_unlocked_resources(skia_safe::gpu::PurgeResourceOptions::AllResources);
        // One after another on a thread of their own, see `let_go_aside`
        let until = Instant::now() + super::within(20);
        while textures_gone.load(Ordering::Relaxed) <= 30 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
            vello.collect();
        }
        assert!(textures_gone.load(Ordering::Relaxed) > 30, "checks::images_let_go_of_under_way: {side} pixels wide, had {had}, lost {lost}: still held");
    }
}

/// Textures gone, of those told to say so to each
static GONE: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];

unsafe extern "system" fn gone(count: *mut c_void) {
    unsafe { &*count.cast::<AtomicUsize>() }.fetch_add(1, Ordering::Relaxed);
}

/// Vello, started on `gpu`
fn vello_of(gpu: &mut Gpu) -> Vello {
    let opened = gpu.vello.take();
    start(&gpu.device, gpu.adapters.vello.clone(), opened).recv().unwrap().unwrap()
}

/// Vello let go of after an error waits for what the GPU's yet to draw of it,
/// and for what Skia's queue's yet to do for it where its device is lost
#[test]
fn vello_let_go_of_under_way() {
    if !validation::enable() {
        return println!("checks::vello_let_go_of_under_way: only with --checks");
    }
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    for lost in [false, true] {
        let mut vello = vello_of(&mut gpu);
        let info = skia_safe::ImageInfo::new((64, 64), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&[255; 64 * 64 * 4]), 64 * 4).unwrap();
        let img = Img { image: super::super::upload(&mut gpu.context, image), original: (64, 64), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
        let _ = gpu.context.flush_submit_and_sync_cpu();
        let mut scene = vello::Scene::new();
        if lost {
            // What it draws into is made as it first does
            vello.render(&gpu.device, &gpu.queue, &scene, 256, 256, 0, &[], &Plan::new(), Kept::NOT).unwrap();
            let _ = gpu.context.flush_submit_and_sync_cpu();
        }
        scene.draw_image(&vello::peniko::ImageBrush::new(vello.picture(&"one".into(), &img, 0).unwrap()), vello::kurbo::Affine::IDENTITY);
        let behind = Behind::hold(&gpu);
        if lost {
            vello.lose();
        }
        let rendered = vello.render(&gpu.device, &gpu.queue, &scene, 256, 256, 0, &[("one".into(), 0)], &Plan::new(), Kept::NOT);
        assert!(lost || rendered.is_ok());
        drop(img);
        // Which it waits for, so till `Behind` lets it go on
        drop(vello);
        let found = behind.found(&mut gpu);
        assert!(found.is_empty(), "checks::vello_let_go_of_under_way: lost {lost}: {found:#?}");
    }
}

/// A tab's picture has the canvas as it's shown, as its page is see-through
/// there, and only while it's Ligma's to show
#[test]
fn pictures_of_tabs() {
    use super::stage::{Fixture, Look, Stage};
    let fixture = Fixture::open(&super::data().join("scenes/patterns.zip"));
    let mut stage = Stage::open(&fixture, true, None);
    let look = Look::new(-10.0, -10.0, 1.0, (640, 400));
    stage.tab("pictured").send(&fixture.frames[0], |header| look.put(header));
    let shown = stage.still();
    let canvas = stage.canvas("pictured").expect("a canvas");
    let apart = shown.apart(&canvas, 0);
    if apart.pixels > 0 {
        super::fail("checks::pictures_of_tabs", &[("shown", &shown), ("canvas", &canvas)], &format!("{} pixels apart", apart.pixels));
    }
    assert!(stage.canvas("another").is_none());
    // Its own frame hasn't come yet
    stage.tab("another");
    assert!(stage.canvas("another").is_none() && stage.canvas("pictured").is_none());
}

struct SendFence(ID3D12Fence);

unsafe impl Send for SendFence {}

/// With the renderer started again before the last has stopped, neither frees
/// what the other let go of, as the queue it waits for isn't the one that
/// draws with it
#[test]
fn textures_of_the_renderer_before() {
    use super::super::super::present::{buried, done, drawing, Tex};
    let device = Device::open().unwrap();
    drawing(true);
    drawing(true);
    drop(Tex::new(&device.device, 64, 64).unwrap());
    assert!(buried().is_empty(), "checks::textures_of_the_renderer_before: freed while both draw");
    done(true);
    assert_eq!(buried().len(), 1, "checks::textures_of_the_renderer_before: not freed once one's stopped");
    done(true);
}

/// Each kind of glass is compiled in well under a second. Of a box with
/// corners that differ it once took over a minute, with nothing drawn meanwhile
#[test]
fn glass_compiled_quickly() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let kit = Kit::new();
    for (name, plain) in [("a box", Some(true)), ("a box with corners that differ", Some(false)), ("a shape", None)] {
        let effect = kit.glass(plain, false).unwrap();
        let from: Vec<_> = effect.children().iter().map(|_| skia_safe::shaders::color(skia_safe::Color::RED).into()).collect();
        let mut paint = skia_safe::Paint::default();
        paint.set_shader(effect.make_shader(skia_safe::Data::new_copy(&vec![0; effect.uniform_size()]), &from, None).unwrap());
        let mut surface = gpu.surface(64, 64, 1).unwrap();
        MADE.lock().unwrap().replace(Vec::new());
        surface.canvas().draw_rect(skia_safe::Rect::from_wh(60.0, 50.0), &paint);
        let _ = gpu.context.flush_submit_and_sync_cpu();
        let made = MADE.lock().unwrap().take().unwrap();
        assert!(!made.is_empty(), "nothing's compiled for {name}");
        for one in made {
            println!("checks::glass_compiled_quickly: {name}: {} of {} bytes, {:.2} s on {}", one.what, one.bytes, one.cpu.as_secs_f64(), one.thread);
            assert!(one.cpu < SLOWEST, "{name} takes {:.1} s to compile", one.cpu.as_secs_f64());
        }
    }
}
