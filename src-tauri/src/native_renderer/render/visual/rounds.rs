//! Busy tiles, which are put down partway and taken up again so frames to show
//! needn't wait for them (see `PAUSE_NEVER` in Vello's fine.wgsl), drawn as
//! those drawn to their end at once, and so scenes whose shapes are dealt out
//! to their tiles in rounds (see `Kept` in its coarse.wgsl)

use std::sync::atomic::Ordering;

use ::vello::{COARSE_EACH, COARSE_ROUNDS, PAUSE_AFTER, PAUSE_DRAWS};

use ::vello::kurbo::{Affine, Circle, Rect, RoundedRect};
use ::vello::peniko::{Color, Fill, Mix};

use super::super::super::vello::COVERS;
use super::super::super::vello_blur::SIDES_BY;
use super::super::super::{present, vello as ours};
use super::{fail, open, Look, Picture};

/// Tiles put down in scenes of any size, `after` as much work, or never,
/// while it's there
struct Rounds(u32, u32);

impl Rounds {
    fn new(draws: u32, after: u32) -> Rounds {
        Rounds(PAUSE_DRAWS.swap(draws, Ordering::Relaxed), PAUSE_AFTER.swap(after, Ordering::Relaxed))
    }
}

impl Drop for Rounds {
    fn drop(&mut self) {
        PAUSE_DRAWS.store(self.0, Ordering::Relaxed);
        PAUSE_AFTER.store(self.1, Ordering::Relaxed);
    }
}

fn as_at_once(scene: &str) {
    open(&format!("scenes/{scene}"), true, |open| {
        for scale in [0.02, 0.13, 0.6, 2.0] {
            let look = Look { size: (900, 700), ..super::scenes::first(scene).zoomed(scale) }.on_pixels();
            let mut drawn = |draws, after| {
                let _rounds = Rounds::new(draws, after);
                open.stage.forget();
                open.start(look).still()
            };
            let whole = drawn(u32::MAX, 0);
            // At every shape, which more tiles are put down at than there's
            // room for, and at some
            for after in [1, 40] {
                let rounds = drawn(0, after);
                // Where a draw starts depends on how its tiles were
                // grouped, and rounding with it: by a step of 255, and by one
                // of 16 samples of an edge that falls right on it
                let steps = || rounds.rgba.chunks_exact(4).zip(whole.rgba.chunks_exact(4)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
                let off = rounds.rgba.len() != whole.rgba.len() || steps().any(|step| step > 16) || steps().filter(|step| *step > 1).count() > 8;
                if off {
                    fail(&format!("rounds::{scene}"), &[("rounds", &rounds), ("at once", &whole)], &format!("at {scale}, put down after {after}, it isn't what's drawn at once"));
                }
            }
        }
    });
}

/// Shapes dealt out to tiles so many of binning's partitions at once
struct Each(u32);

impl Each {
    fn new(each: u32) -> Each {
        Each(COARSE_EACH.swap(each, Ordering::Relaxed))
    }
}

impl Drop for Each {
    fn drop(&mut self) {
        COARSE_EACH.store(self.0, Ordering::Relaxed);
    }
}

/// The most shapes dealt out at once, and in how many rounds, while `draw`
fn dealt<T>(draw: impl FnOnce() -> T) -> (T, u32, u32) {
    COARSE_ROUNDS.iter().for_each(|count| count.store(0, Ordering::Relaxed));
    let drawn = draw();
    let [rounds, most] = [0, 1].map(|at| COARSE_ROUNDS[at].load(Ordering::Relaxed));
    (drawn, most, rounds)
}

fn dealt_as_at_once(scene: &str) {
    open(&format!("scenes/{scene}"), true, |open| {
        for scale in [0.02, 0.13, 0.6] {
            let look = Look { size: (900, 700), ..super::scenes::first(scene).zoomed(scale) }.on_pixels();
            let mut drawn = |each| {
                let _each = Each::new(each);
                open.stage.forget();
                dealt(|| open.start(look).still())
            };
            let (whole, all, _) = drawn(u32::MAX);
            let (rounds, most, many) = drawn(1);
            assert!(all <= 256 || most <= 256 && many > 1, "{most} of {all} dealt out at once, in {many} rounds");
            // An image may come out a step of 255 off from one time it's drawn
            // to the next, dealt out at once or not
            let steps = || rounds.rgba.iter().zip(&whole.rgba).map(|(a, b)| a.abs_diff(*b));
            if rounds.rgba.len() != whole.rgba.len() || steps().any(|step| step > (scene == "images") as u8) {
                fail(&format!("rounds::dealt::{scene}"), &[("rounds", &rounds), ("at once", &whole)], &format!("at {scale}, dealt out in rounds, it isn't what's drawn at once"));
            }
        }
    });
}

/// What's blurred or under glass is read between the pixels of textures as big
/// as all that was drawn before took, and is the same in one of any size
fn read_alike(scene: &str) {
    open(&format!("scenes/{scene}"), true, |open| {
        for scale in [0.02, 0.13] {
            let look = Look { size: (900, 700), ..super::scenes::first(scene).zoomed(scale) }.on_pixels();
            let mut drawn = |by| {
                SIDES_BY.store(by, Ordering::Relaxed);
                open.stage.forget();
                let drawn = open.start(look).still();
                SIDES_BY.store(0, Ordering::Relaxed);
                drawn
            };
            let one = drawn(256);
            for by in [512, 300] {
                let other = drawn(by);
                if other.rgba != one.rgba {
                    fail(&format!("rounds::read_alike::{scene}"), &[("one", &one), ("other", &other)], &format!("at {scale}, with textures' sides by {by}, it isn't what's drawn with them by 256"));
                }
            }
        }
    });
}

#[test]
fn reads_glass_alike_in_textures_of_any_size() {
    read_alike("glass");
}

#[test]
fn reads_shadows_alike_in_textures_of_any_size() {
    read_alike("shadows");
}

/// As a frame to show waits for all that's dealt out at once, which takes a
/// GPU half a millisecond a thousand shapes
#[test]
fn deals_out_few_at_once() {
    open("scenes/dense", true, |open| {
        let look = Look { size: (900, 700), ..super::scenes::first("dense").zoomed(0.13) }.on_pixels();
        let (_, most, _) = dealt(|| open.start(look).still());
        assert!(most > 0 && most <= 2048, "{most} dealt out at once");
    });
}

/// A page's worth of shapes with layers, blends and clips open past each 256th,
/// and so between one round and the next, and more of them open at once than
/// are kept in registers
fn layers_across_rounds() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let mut seed = 7u64;
    let mut random = |most: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * most
    };
    let mut shapes = |scene: &mut ::vello::Scene, within: Rect| {
        for _ in 0..150 {
            let at = (within.x0 + random(within.width()), within.y0 + random(within.height()));
            let color = Color::from_rgba8(random(255.0) as u8, random(255.0) as u8, random(255.0) as u8, 60 + random(190.0) as u8);
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &Circle::new(at, 2.0 + random(9.0)));
        }
    };
    let all = Rect::new(0.0, 0.0, 512.0, 320.0);
    shapes(&mut scene, all);
    for (mode, inset) in [(Mix::Normal, 11.0), (Mix::Multiply, 27.0), (Mix::Screen, 43.0), (Mix::Normal, 59.0), (Mix::Overlay, 75.0), (Mix::Darken, 91.0)] {
        // Nothing's in it at most tiles, where it's left out once it ends
        scene.push_layer(Fill::NonZero, mode, 0.8, Affine::IDENTITY, &RoundedRect::from_rect(all.inset(-inset), 20.0));
        shapes(&mut scene, Rect::new(200.0, 100.0, 330.0, 200.0));
        scene.push_clip_layer(Fill::EvenOdd, Affine::IDENTITY, &Circle::new((256.0, 160.0), 260.0 - inset));
        shapes(&mut scene, all);
    }
    for _ in 0..6 {
        scene.pop_layer();
        shapes(&mut scene, all);
        scene.pop_layer();
        shapes(&mut scene, Rect::new(20.0, 20.0, 140.0, 300.0));
    }
    scene
}

/// `scene` drawn a few times over, each with so many of binning's partitions
/// dealt out at once and with those bits of `LIGMA_NATIVE_VELLO_ABLATE`, in how
/// many rounds, and what it took of Vello's buffers, as in `LAST_TOOK`
fn drawn_by_vello(scene: &::vello::Scene, (width, height): (u32, u32), ways: &[(u32, u32)]) -> Vec<(Picture, u32, [u32; 7])> {
    let gpu = present::Device::open().expect("a GPU");
    let (device, queue) = ours::open_ahead(gpu.adapters.vello.as_ref().expect("a GPU for Vello")).expect("Vello's device");
    let antialiasing_support = ::vello::AaSupport { area: false, msaa4: false, msaa8: false, msaa16: true };
    let mut renderer = ::vello::Renderer::new(&device, ::vello::RendererOptions { antialiasing_support, ..Default::default() }).expect("Vello");
    let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let params = ::vello::RenderParams {
        base_color: Color::WHITE,
        width,
        height,
        antialiasing_method: ::vello::AaConfig::Msaa16,
        view: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        retain: 0,
        one_off: false,
        reuse: false,
        premultiplied: true,
        parts: Default::default(),
    };
    let read = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (width * height * 4) as u64, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let mut draw = |each, without: u32| {
        let _each = Each::new(each);
        std::env::set_var("LIGMA_NATIVE_VELLO_ABLATE", without.to_string());
        let (_, _, rounds) = dealt(|| loop {
            renderer.render_to_texture(&device, &queue, scene, &view, &params).expect("a render");
            // Again with more room where it ran out
            if renderer.check(&device, usize::MAX).expect("a check").is_none() {
                break;
            }
            COARSE_ROUNDS[0].store(0, Ordering::Relaxed);
        });
        std::env::remove_var("LIGMA_NATIVE_VELLO_ABLATE");
        let took = *::vello::LAST_TOOK.lock().unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None };
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &read, layout }, extent);
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.expect("mapped"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU's done");
        let rgba = read.slice(..).get_mapped_range().expect("mapped").to_vec();
        read.unmap();
        (Picture { width, height, rgba }, rounds, took)
    };
    ways.iter().map(|(each, without)| draw(*each, *without)).collect()
}

/// `drawn_by_vello` on a thread with room for its shaders, made here, which
/// goes deep
fn drawn_deep(scene: fn() -> ::vello::Scene, size: (u32, u32), ways: &'static [(u32, u32)]) -> Vec<(Picture, u32, [u32; 7])> {
    std::thread::Builder::new().stack_size(64 << 20).spawn(move || drawn_by_vello(&scene(), size, ways)).unwrap().join().unwrap()
}

/// What's open in a tile as a round ends is there still in the next
#[test]
fn deals_out_layers_open_between_rounds() {
    let drawn = drawn_deep(layers_across_rounds, (512, 320), &[(u32::MAX, 0), (1, 0), (3, 0)]);
    let (whole, once, _) = &drawn[0];
    assert_eq!(*once, 1);
    assert!(whole.rgba.chunks_exact(4).filter(|pixel| *pixel != [255; 4]).count() > 100_000, "nothing much is drawn");
    for (rounds, many, _) in &drawn[1..] {
        assert!(*many > 3, "in {many} rounds");
        if rounds.rgba != whole.rgba {
            fail("rounds::deals_out_layers_open_between_rounds", &[("rounds", rounds), ("at once", whole)], &format!("in {many} rounds it isn't what's drawn at once"));
        }
    }
}

/// A soft mask over what's see-through, in more and more layers from left to
/// right: up to 8 are kept where they're quick to come by, and the rest aren't
#[test]
fn masks_as_soft_however_deep() {
    const CELL: usize = 64;
    const LAYERS: [usize; 10] = [0, 4, 5, 6, 7, 8, 9, 10, 14, 40];
    let mut scene = ::vello::Scene::new();
    for (index, layers) in LAYERS.into_iter().enumerate() {
        let at = |x: f64, y: f64| ((index * CELL) as f64 + x, y);
        let cell = Rect::from_points(at(0.0, 0.0), at(CELL as f64, CELL as f64));
        for _ in 0..layers {
            scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &cell);
        }
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(20, 90, 200, 120), None, &Circle::new(at(24.0, 32.0), 20.3));
        scene.push_layer(Fill::NonZero, ours::REPLACE_COPY, 1.0, Affine::IDENTITY, &cell);
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(230, 60, 30, 180), None, &cell.inset(-6.0));
        scene.push_layer(Fill::NonZero, ours::KEEP_COPY, 1.0, Affine::IDENTITY, &cell);
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(0, 0, 0, 100), None, &Circle::new(at(38.0, 32.0), 20.6));
        for _ in 0..layers + 2 {
            scene.pop_layer();
        }
    }
    let size = ((LAYERS.len() * CELL) as u32, CELL as u32);
    // Its shaders are made here, which goes deep
    let drawing = std::thread::Builder::new().stack_size(64 << 20).spawn(move || drawn_by_vello(&scene, size, &[(u32::MAX, 0)])).unwrap();
    let (shown, ..) = drawing.join().unwrap().remove(0);
    let pixel = |index: usize, x: usize, y: usize| <[u8; 4]>::try_from(&shown.rgba[(y * LAYERS.len() * CELL + index * CELL + x) * 4..][..4]).unwrap();
    // Under it alone, under and masked, masked alone, and neither
    let close = |a: [u8; 4], b: [u8; 4], by: u8| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= by);
    for ((x, y), wanted) in [((8, 32), [144, 177, 229, 255]), ((30, 32), [168, 145, 174, 255]), ((54, 32), [248, 201, 193, 255]), ((60, 4), [255; 4])] {
        assert!(close(pixel(0, x, y), wanted, 2), "{:?} at {x},{y}, not {wanted:?}", pixel(0, x, y));
    }
    for (index, layers) in LAYERS.into_iter().enumerate() {
        for (x, y) in (0..CELL * CELL).map(|at| (at % CELL, at / CELL)) {
            // Layers round what's in them, and one very deep has no parts of a
            // pixel, so its edges may be off by some
            let by = if layers < 14 { 3 } else { 40 };
            if !close(pixel(index, x, y), pixel(0, x, y), by) {
                fail("rounds::masks_as_soft_however_deep", &[("shown", &shown)], &format!("in {layers} layers {:?} is at {x},{y}, not {:?}", pixel(index, x, y), pixel(0, x, y)));
            }
        }
    }
}

/// A page far out: thousands of shapes a small part of a pixel each, some in
/// clips and layers as small, and some with a hole
fn far_out() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let mut seed = 7u64;
    let mut random = |most: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * most
    };
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(200, 210, 230, 255), None, &Rect::new(3.3, 3.3, 60.7, 60.7));
    for count in 0..6000 {
        let at = (4.0 + random(56.0), 4.0 + random(56.0));
        let color = Color::from_rgba8(random(255.0) as u8, random(255.0) as u8, random(255.0) as u8, 60 + random(195.0) as u8);
        let size = 0.01 + random(0.12);
        match count % 8 {
            0 => scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &Circle::new(at, size * 0.8)),
            1 => scene.push_layer(Fill::NonZero, Mix::Normal, 0.7, Affine::IDENTITY, &Circle::new(at, size * 1.2)),
            2 => scene.push_layer(Fill::NonZero, Mix::Multiply, 1.0, Affine::IDENTITY, &Circle::new(at, size * 1.2)),
            _ => (),
        }
        let rule = if count % 3 == 0 { Fill::EvenOdd } else { Fill::NonZero };
        scene.fill(rule, Affine::IDENTITY, color, None, &(RoundedRect::from_rect(Rect::from_center_size(at, (size * 2.0, size)), size * 0.3)));
        if count % 8 < 3 {
            scene.pop_layer();
        }
    }
    scene
}

/// Far out most of a shape's edges fall between the samples of a pixel, where
/// they change nothing, and are left out before they're put in tiles
#[test]
fn edges_between_samples_are_left_out() {
    let drawn = drawn_deep(far_out, (64, 64), &[(u32::MAX, 0), (u32::MAX, 128)]);
    let [(without, _, few), (with, _, all)] = &drawn[..] else { unreachable!() };
    // Of `LAST_TOOK`, the segments counted
    assert!(few[3] * 2 < all[3], "{} edges in tiles of {}", few[3], all[3]);
    if without.rgba != with.rgba {
        fail("rounds::edges_between_samples_are_left_out", &[("without", without), ("with", with)], "without the edges between samples it isn't what's drawn with them");
    }
}

/// Layers told to hold all that's drawn in them, with what's in them up to
/// their edges, one over another and in each other
fn layers_that_hold_all() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(200, 210, 230, 255), None, &Rect::new(3.3, 3.3, 60.7, 60.7));
    for count in 0..120u8 {
        let at = Rect::from_origin_size((2.0 + (count % 11) as f64, 1.0 + (count % 7) as f64), (41.0, 45.0));
        let hold = |scene: &mut ::vello::Scene, at: &Rect| {
            scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, at);
            let [.., blend, _] = scene.encoding_mut().draw_data.as_mut_slice() else { unreachable!() };
            *blend |= COVERS;
        };
        hold(&mut scene, &at);
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(90, count, 200, 40), None, &at);
        hold(&mut scene, &at.inset(-9.0));
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(200, 60, count, 60), None, &Circle::new(at.center(), 10.3));
        scene.pop_layer();
        scene.pop_layer();
    }
    scene
}

/// Which pixels a layer covers is only worked out where that's not all that's
/// drawn in it
#[test]
fn edges_of_layers_that_hold_all_are_left_out() {
    let drawn = drawn_deep(layers_that_hold_all, (64, 64), &[(u32::MAX, 0), (u32::MAX, 256)]);
    let [(without, _, few), (with, _, all)] = &drawn[..] else { unreachable!() };
    // Of `LAST_TOOK`, the segments drawn
    assert!(few[4] * 5 < all[4] * 4, "{} edges drawn of {}", few[4], all[4]);
    if without.rgba != with.rgba {
        fail("rounds::edges_of_layers_that_hold_all_are_left_out", &[("without", without), ("with", with)], "without the edges of layers that hold all in them it isn't what's drawn with them");
    }
}

mod dealt {
    macro_rules! scenes {
        ($($scene:ident)+) => {
            $(#[test]
            fn $scene() {
                super::dealt_as_at_once(stringify!($scene));
            })+
        };
    }

    scenes! { dense faraway clips masks blends glass glass_groups shadows gradients images interface text }
}

macro_rules! scenes {
    ($($scene:ident)+) => {
        $(#[test]
        fn $scene() {
            as_at_once(stringify!($scene));
        })+
    };
}

scenes! { dense faraway clips masks blends glass glass_groups shadows gradients images interface text }
