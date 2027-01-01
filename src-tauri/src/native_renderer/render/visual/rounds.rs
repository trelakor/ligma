//! Busy tiles, which are put down partway and taken up again so frames to show
//! needn't wait for them (see `PAUSE_NEVER` in Vello's fine.wgsl), drawn as
//! those drawn to their end at once, and so scenes whose shapes are dealt out
//! to their tiles in rounds (see `Kept` in its coarse.wgsl)

use std::sync::atomic::Ordering;

use ::vello::{COARSE_EACH, COARSE_ROUNDS, PAUSE_AFTER, PAUSE_DRAWS};

use ::vello::kurbo::{Affine, BezPath, Circle, Rect, RoundedRect};
use ::vello::peniko::{Color, Fill, Gradient, Mix};

use super::super::super::vello::COVERS;
use super::super::super::vello_blur::SIDES_BY;
use super::super::super::{present, vello as ours};
use super::{fail, open, Look, Picture, Set};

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

/// Whether two pictures are the same but for rounding. Where a draw starts
/// depends on how its tiles were grouped, and rounding with it: by a step of
/// 255, and by one of 16 samples of an edge that falls right on it. By a few
/// where glass reads what's already a step off
fn rounds_alike(one: &[u8], other: &[u8]) -> bool {
    let steps = || one.chunks_exact(4).zip(other.chunks_exact(4)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
    one.len() == other.len() && steps().all(|step| step <= 16) && steps().filter(|step| *step > 1).count() <= 32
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
                if !rounds_alike(&rounds.rgba, &whole.rgba) {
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
            // An image or glass may come out a step of 255 off from one time
            // it's drawn to the next, dealt out at once or not
            let same = match scene {
                "images" => rounds.rgba.len() == whole.rgba.len() && rounds.rgba.iter().zip(&whole.rgba).all(|(a, b)| a.abs_diff(*b) <= 1),
                "glass" | "glass_groups" => rounds_alike(&rounds.rgba, &whole.rgba),
                _ => rounds.rgba == whole.rgba,
            };
            if !same {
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
                let _sides = Set::to(&SIDES_BY, by);
                open.stage.forget();
                open.start(look).still()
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
    let drawn = drawn_deep(far_out, (64, 64), &[(u32::MAX, 0), (u32::MAX, 128 | 2048)]);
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
    // With layers that change nothing kept, as those here would be left out whole
    let drawn = drawn_deep(layers_that_hold_all, (64, 64), &[(u32::MAX, 8192), (u32::MAX, 8192 | 256)]);
    let [(without, _, few), (with, _, all)] = &drawn[..] else { unreachable!() };
    // Of `LAST_TOOK`, the segments drawn
    assert!(few[4] * 5 < all[4] * 4, "{} edges drawn of {}", few[4], all[4]);
    if without.rgba != with.rgba {
        fail("rounds::edges_of_layers_that_hold_all_are_left_out", &[("without", without), ("with", with)], "without the edges of layers that hold all in them it isn't what's drawn with them");
    }
}

/// Many shapes, some in clips and layers, under others of full colors that
/// cover whole tiles, with a few over those
fn covered_over() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let mut seed = 7u64;
    let mut random = |most: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * most
    };
    let mut shapes = |scene: &mut ::vello::Scene, count: usize| {
        for _ in 0..count {
            let color = Color::from_rgba8(random(255.0) as u8, random(255.0) as u8, random(255.0) as u8, 60 + random(195.0) as u8);
            let at = (random(128.0), random(128.0));
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &Circle::new(at, 3.0 + random(20.0)));
        }
    };
    let full = |scene: &mut ::vello::Scene, inset: f64, shade: u8| scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(shade, 230, 200, 255), None, &Rect::new(inset, inset, 128.0 - inset, 128.0 - inset));
    shapes(&mut scene, 400);
    full(&mut scene, 5.3, 200);
    shapes(&mut scene, 20);
    for (mode, inset) in [(Mix::Normal, 9.0), (Mix::Multiply, 21.7), (Mix::Overlay, 30.0)] {
        scene.push_layer(Fill::NonZero, mode, 0.8, Affine::IDENTITY, &RoundedRect::new(inset, inset, 128.0 - inset, 128.0 - inset, 12.0));
        // Past the end of the tile's first block of commands
        shapes(&mut scene, 300);
        full(&mut scene, inset + 8.0, 120);
        shapes(&mut scene, 6);
    }
    for _ in 0..3 {
        scene.pop_layer();
        shapes(&mut scene, 6);
    }
    scene
}

/// What's under a shape of a full color that covers all of a tile isn't drawn
#[test]
fn whats_covered_over_is_left_out() {
    let drawn = drawn_deep(covered_over, (128, 128), &[(u32::MAX, 0), (u32::MAX, 512), (1, 0)]);
    let [(without, _, few), (with, _, all), (rounds, many, _)] = &drawn[..] else { unreachable!() };
    // Of `LAST_TOOK`, the room for what's drawn in each tile
    assert!(few[1] * 4 < all[1] * 3, "{} of {}", few[1], all[1]);
    assert!(*many > 3, "in {many} rounds");
    if without.rgba != with.rgba || rounds.rgba != with.rgba {
        fail("rounds::whats_covered_over_is_left_out", &[("without", without), ("in rounds", rounds), ("with", with)], "without what's covered over it isn't what's drawn with it");
    }
}

/// Runs of small shapes of one full color, next to and over each other, some
/// see-through between them, in layers too
fn runs_of_one_color() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let mut seed = 7u64;
    let mut random = |most: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * most
    };
    for run in 0..160 {
        if run % 5 == 0 {
            scene.push_layer(Fill::NonZero, if run % 2 == 0 { Mix::Normal } else { Mix::Multiply }, 0.8, Affine::IDENTITY, &Circle::new((random(64.0), random(64.0)), 14.0));
        }
        let color = Color::from_rgba8(random(255.0) as u8, random(255.0) as u8, random(255.0) as u8, if run % 7 == 0 { 120 } else { 255 });
        let at = (random(60.0), random(60.0));
        for index in 0..9 {
            // Edges in one pixel, so its samples are in as many as four parts
            let from = (at.0 + (index % 3) as f64 * 1.37, at.1 + (index / 3) as f64 * 1.21);
            let rule = if index % 4 == 0 { Fill::EvenOdd } else { Fill::NonZero };
            scene.fill(rule, Affine::IDENTITY, color, None, &Rect::from_origin_size(from, (0.4 + random(1.2), 0.3 + random(1.4))));
        }
        if run % 5 == 0 {
            scene.pop_layer();
        }
    }
    scene
}

/// Shapes of one full color one after another are drawn at once, as they are
/// one after another. Where a pixel has more colors than there's room for they
/// may end closer to what they'd be with more
#[test]
fn draws_shapes_of_one_color_at_once() {
    let drawn = drawn_deep(runs_of_one_color, (64, 64), &[(u32::MAX, 0), (u32::MAX, 1024)]);
    let [(once, ..), (each, ..)] = &drawn[..] else { unreachable!() };
    let off = once.rgba.chunks_exact(4).zip(each.rgba.chunks_exact(4)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()).collect::<Vec<_>>();
    println!("{} pixels of {} off, {} at most", off.iter().filter(|by| **by > 0).count(), off.len(), off.iter().max().unwrap());
    if off.iter().any(|by| *by > 12) || off.iter().filter(|by| **by > 1).count() * 50 > off.len() {
        fail("rounds::draws_shapes_of_one_color_at_once", &[("at once", once), ("each", each)], "shapes of one color drawn at once aren't as they are one after another");
    }
}

/// Shapes with straight sides, turned and skewed
fn straight_sided() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let mut seed = 7u64;
    let mut random = |most: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * most
    };
    for count in 0..500 {
        let mut path = BezPath::new();
        path.move_to((random(20.0), random(20.0)));
        for _ in 0..3 + count % 5 {
            path.line_to((random(20.0), random(20.0)));
        }
        path.close_path();
        let color = Color::from_rgba8(random(255.0) as u8, random(255.0) as u8, random(255.0) as u8, 60 + random(195.0) as u8);
        let to = Affine::translate((random(120.0) - 5.0, random(120.0) - 5.0)) * Affine::rotate(random(6.0)) * Affine::skew(random(0.5), 0.0) * Affine::scale(0.05 + random(1.0));
        scene.fill(if count % 3 == 0 { Fill::EvenOdd } else { Fill::NonZero }, to, color, None, &path);
    }
    scene
}

/// A straight line isn't gone over as a curve would be, which it's drawn as
#[test]
fn draws_straight_lines_as_curves() {
    let drawn = drawn_deep(straight_sided, (128, 128), &[(u32::MAX, 0), (u32::MAX, 4096)]);
    let [(lines, ..), (curves, ..)] = &drawn[..] else { unreachable!() };
    if lines.rgba != curves.rgba {
        fail("rounds::draws_straight_lines_as_curves", &[("lines", lines), ("curves", curves)], "straight lines aren't drawn as they are as curves");
    }
}

/// Layers and clips that cover all of most tiles, in each other, with shapes
/// that are only drawn over what's under them, and some that are blended with it
fn layers_over_all() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let all = Rect::new(-4.0, -4.0, 132.0, 132.0);
    let shade = |by: usize, alpha: u8| Color::from_rgba8((by * 37 % 256) as u8, (by * 91 % 256) as u8, (by * 53 % 256) as u8, alpha);
    scene.fill(Fill::NonZero, Affine::IDENTITY, shade(5, 255), None, &all.inset(-20.0));
    for count in 0..300 {
        let around = Circle::new((64.0, 64.0), 60.0 + (count % 40) as f64 * 1.3);
        scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &all);
        scene.fill(Fill::NonZero, Affine::IDENTITY, shade(count, 20), None, &around);
        if count % 3 == 0 {
            scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &around);
            scene.fill(Fill::NonZero, Affine::IDENTITY, shade(count + 9, 30), None, &all);
            scene.pop_layer();
        }
        // Blended with what's in the layer alone, which is kept
        if count % 50 == 7 {
            scene.push_layer(Fill::NonZero, Mix::Multiply, 0.9, Affine::IDENTITY, &around);
            scene.fill(Fill::NonZero, Affine::IDENTITY, shade(count + 3, 200), None, &all);
            scene.pop_layer();
        }
        scene.pop_layer();
    }
    scene
}

/// A layer that covers all of a tile and is drawn over what's under it as it
/// is needn't be there
#[test]
fn layers_that_change_nothing_are_left_out() {
    let drawn = drawn_deep(layers_over_all, (128, 128), &[(u32::MAX, 0), (u32::MAX, 8192), (1, 0)]);
    let [(without, _, few), (with, _, all), (rounds, many, _)] = &drawn[..] else { unreachable!() };
    // Of `LAST_TOOK`, the room for what's drawn in each tile
    assert!(few[1] * 4 < all[1] * 3, "{} of {}", few[1], all[1]);
    assert!(*many > 3, "in {many} rounds");
    // In a layer of its own each color's rounded once more, 400 times here
    let off = |by: &Picture| by.rgba.iter().zip(&with.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    if off(without) > 2 || rounds.rgba != without.rgba {
        fail("rounds::layers_that_change_nothing_are_left_out", &[("without", without), ("in rounds", rounds), ("with", with)], "without layers that change nothing it isn't what's drawn with them");
    }
}

/// Clips with one shape in each: a color, gradient or shadow, that covers all
/// of the clip or part of it
fn one_in_a_clip() -> ::vello::Scene {
    let mut scene = ::vello::Scene::new();
    let mut seed = 7u64;
    let mut random = |most: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * most
    };
    for count in 0..500 {
        let at = (random(128.0), random(128.0));
        let clip = Circle::new(at, 3.0 + random(20.0));
        scene.push_clip_layer(if count % 4 == 0 { Fill::EvenOdd } else { Fill::NonZero }, Affine::IDENTITY, &clip);
        let shade = [0; 3].map(|_| random(255.0) as u8);
        let color = Color::from_rgba8(shade[0], shade[1], shade[2], 60 + random(195.0) as u8);
        let all = Rect::from_center_size(at, (90.0, 90.0));
        let part = Circle::new((at.0 + random(16.0) - 8.0, at.1 + random(16.0) - 8.0), 2.0 + random(14.0));
        match count % 5 {
            0 | 1 => scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &all),
            2 => scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &part),
            3 => {
                let gradient = Gradient::new_linear((at.0 - 15.0, at.1), (at.0 + 15.0, at.1)).with_stops([color, Color::from_rgba8(20, 200, shade[1], 90)]);
                scene.fill(Fill::NonZero, Affine::IDENTITY, &gradient, None, &part);
            }
            _ => scene.draw_blurred_rounded_rect(Affine::IDENTITY, Rect::from_center_size(at, (14.0, 9.0)), color, 3.0, 4.0),
        }
        scene.pop_layer();
    }
    scene
}

/// The one shape in a clip is drawn where both cover a sample, without a layer
#[test]
fn draws_one_shape_in_a_clip_without_a_layer() {
    let drawn = drawn_deep(one_in_a_clip, (128, 128), &[(u32::MAX, 0), (u32::MAX, 16384), (1, 0)]);
    let [(without, _, few), (with, _, all), (rounds, many, _)] = &drawn[..] else { unreachable!() };
    let off = without.rgba.chunks_exact(4).zip(with.rgba.chunks_exact(4)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()).collect::<Vec<_>>();
    println!("{} pixels of {} off by more than 1, {} at most", off.iter().filter(|by| **by > 1).count(), off.len(), off.iter().max().unwrap());
    assert!(few[1] < all[1], "{} of {}", few[1], all[1]);
    assert!(*many > 3, "in {many} rounds");
    if off.iter().any(|by| *by > 12) || off.iter().filter(|by| **by > 1).count() * 50 > off.len() || rounds.rgba != without.rgba {
        fail("rounds::draws_one_shape_in_a_clip_without_a_layer", &[("without", without), ("in rounds", rounds), ("with", with)], "the one shape in a clip isn't drawn as it is in a layer");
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
