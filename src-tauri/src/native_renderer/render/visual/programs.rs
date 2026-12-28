//! What the GPU's programs take to compile: whatever's first drawn with one
//! waits for it, unless it's compiled beforehand

use std::path::PathBuf;
use std::sync::MutexGuard;

use skia_safe::{shaders, BlendMode, Color, ColorType, Data, FilterMode, ImageInfo, Matrix, MipmapMode, Paint, Rect, SamplingOptions, TileMode};

use super::super::super::draw::Kit;
use super::super::super::packed;
use super::super::super::present::Device;
use super::super::super::shader_cache::{Made, MADE};
use super::super::super::vello::start;
use super::super::Gpu;
use super::{all_packed, open, scenes, view};

/// One at a time, as what's compiled is counted for all
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn watch() -> MutexGuard<'static, ()> {
    let one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    MADE.lock().unwrap().replace(Vec::new());
    one
}

/// Leaves what's compiled to be packed, for `npm run programs`
fn leave(made: &[Made]) {
    let Some(to) = std::env::var_os("LIGMA_PROGRAMS").map(PathBuf::from) else { return };
    for made in made.iter().filter(|made| !made.program.is_empty()) {
        let to = to.join(if made.what.starts_with("Vello's") { "vello" } else { "skia" });
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join(format!("{:032x}", made.key)), &made.program).unwrap();
    }
}

/// Prints the slowest of what's compiled since `watch`, and fails where one's
/// slower than any may be
fn told(what: &str) -> Vec<Made> {
    let mut made: Vec<Made> = MADE.lock().unwrap().take().unwrap();
    leave(&made);
    made.sort_by_key(|made| std::cmp::Reverse(made.cpu));
    println!("programs::{what}: {} compiled, {:.1} s in all, {} over 100 ms", made.len(), made.iter().map(|made| made.cpu.as_secs_f64()).sum::<f64>(), made.iter().filter(|made| made.cpu.as_millis() > 100).count());
    for made in made.iter().take(10) {
        println!("  {:6.0} ms {:6} bytes, {} on {}", made.cpu.as_secs_f64() * 1000.0, made.bytes, made.what, made.thread);
    }
    assert!(!made.is_empty(), "nothing's compiled");
    let slow: Vec<&str> = made.iter().filter(|made| made.cpu > made.most).map(|made| made.what.as_str()).collect();
    assert!(slow.is_empty(), "too long to compile: {slow:?}");
    made
}

/// Each of Ligma's own shaders and blends that Skia draws with, on the page
/// and in perspective, and each blend mode. The app has them compiled already,
/// though another graphics card than those that's done with may ask for others
#[test]
fn of_skia() {
    all_packed(skias);
}

fn skias() {
    let _one = watch();
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let kit = Kit::new();
    let info = ImageInfo::new((4, 4), ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let image = skia_safe::images::raster_from_data(&info, Data::new_copy(&[200; 64]), 16).unwrap();
    let mut seen = Matrix::new_identity();
    seen.set_persp_x(0.002);
    let mut draw = |name: &str, paint: &Paint| {
        for samples in [1, 4] {
            for m in [Matrix::scale((0.7, 0.7)), seen] {
                let mut surface = gpu.surface(64, 64, samples).unwrap();
                let canvas = surface.canvas();
                canvas.clear(Color::from_argb(200, 40, 90, 160));
                canvas.concat(&m);
                for aa in [false, true] {
                    let mut paint = paint.clone();
                    paint.set_anti_alias(aa);
                    canvas.draw_rect(Rect::from_wh(60.0, 50.0), &paint);
                    canvas.draw_oval(Rect::from_wh(60.0, 50.0), &paint);
                }
                let had = MADE.lock().unwrap().as_ref().unwrap().len();
                let _ = gpu.context.flush_submit_and_sync_cpu();
                for made in &mut MADE.lock().unwrap().as_mut().unwrap()[had..] {
                    made.what = name.to_string();
                }
            }
        }
    };
    for (name, effect) in kit.every() {
        for tile in [TileMode::Decal, TileMode::Repeat] {
            let from: Vec<_> = effect.children().iter().map(|_| image.to_shader((tile, tile), SamplingOptions::new(FilterMode::Linear, MipmapMode::None), None).unwrap().into()).collect();
            let mut paint = Paint::default();
            paint.set_shader(effect.make_shader(Data::new_copy(&vec![0; effect.uniform_size()]), &from, None).unwrap_or_else(|| panic!("no shader of {name}")));
            draw(name, &paint);
        }
    }
    for (name, blender) in kit.every_blend() {
        let mut paint = Paint::default();
        paint.set_shader(shaders::color(Color::from_argb(100, 200, 90, 60))).set_blender(blender);
        draw(name, &paint);
    }
    let mut paint = Paint::default();
    paint.set_shader(image.to_shader(None, SamplingOptions::default(), None).unwrap()).set_color_filter(kit.luminance.clone());
    draw("luminance", &paint);
    for mode in [
        BlendMode::SrcOver, BlendMode::Src, BlendMode::SrcIn, BlendMode::SrcATop, BlendMode::DstIn, BlendMode::DstOut, BlendMode::Plus, BlendMode::Multiply, BlendMode::Screen, BlendMode::Overlay, BlendMode::Darken, BlendMode::Lighten,
        BlendMode::ColorDodge, BlendMode::ColorBurn, BlendMode::HardLight, BlendMode::SoftLight, BlendMode::Difference, BlendMode::Exclusion, BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity,
    ] {
        let mut paint = Paint::default();
        paint.set_color(Color::from_argb(100, 200, 90, 60)).set_blend_mode(mode);
        draw(&format!("{mode:?}"), &paint);
    }
    told("of_skia");
}

fn vello_starts() -> Vec<Made> {
    let _one = watch();
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let opened = gpu.vello.take();
    let vello = start(&gpu.device, gpu.adapters.vello.clone(), opened).recv().unwrap().unwrap();
    let made = told("of_vello");
    drop(vello);
    made
}

/// All of Vello's and those of blurs and glass, which it starts with, are what
/// the app has compiled already
#[test]
fn of_vello() {
    let made = vello_starts();
    let missing: Vec<&str> = made.iter().filter(|made| packed::vello(made.key).as_ref() != Some(&made.program)).map(|made| made.what.as_str()).collect();
    assert!(missing.is_empty(), "{} of {} aren't in the app as they're compiled now, which `npm run programs` puts there: {missing:?}", missing.len(), made.len());
}

/// All that's to be packed, for `npm run programs`, which has it done with a
/// GPU and without one
#[test]
#[ignore = "makes what's in the app"]
fn left_to_pack() {
    vello_starts();
    skias();
    met();
}

#[test]
#[ignore = "makes what's in the app"]
fn packs() {
    // Each of Vello's on its own, as the threads that start it each unpack theirs
    for (name, block) in [("vello", 0), ("skia", 64 << 10)] {
        let from = PathBuf::from(std::env::var_os("LIGMA_PROGRAMS").expect("where from")).join(name);
        pack(name, from, block);
    }
}

fn pack(name: &str, from: PathBuf, block: usize) {
    let programs: std::collections::BTreeMap<u128, Vec<u8>> = std::fs::read_dir(from)
        .unwrap()
        .map(|file| file.unwrap().path())
        .map(|file| (u128::from_str_radix(file.file_name().unwrap().to_str().unwrap(), 16).unwrap(), std::fs::read(&file).unwrap()))
        .collect();
    assert!(!programs.is_empty());
    let pack = packed::pack(&programs, block);
    let longest = programs.keys().map(|key| {
        let at = std::time::Instant::now();
        assert!(packed::find(&pack, *key).as_ref() == programs.get(key));
        at.elapsed()
    });
    println!("{name}: {} programs, {} KB in {} KB, {:?} to find one at most", programs.len(), programs.values().map(Vec::len).sum::<usize>() >> 10, pack.len() >> 10, longest.max().unwrap());
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/native_renderer/programs/").to_string() + name + ".pack", pack).unwrap();
}

/// Every one met as every scene's drawn, by Skia alone and by Vello: the ones
/// Skia puts together from what's drawn, which there are too many of to ask for
#[test]
#[ignore = "takes minutes, and other tests fail where one's too slow"]
fn of_scenes() {
    met();
}

fn met() {
    let _one = watch();
    let only = std::env::var("LIGMA_VISUAL_SCENES").ok();
    for vello in [false, true] {
        for (scene, views) in scenes::TESTED {
            if only.as_ref().is_some_and(|only| !only.split_whitespace().any(|name| name == *scene)) {
                continue;
            }
            let had = MADE.lock().unwrap().as_ref().unwrap().len();
            open(&format!("scenes/{scene}"), vello, |open| {
                for at in *views {
                    open.fresh(view(scene, at));
                }
            });
            for made in &mut MADE.lock().unwrap().as_mut().unwrap()[had..] {
                made.what = format!("{} in {scene} by {}", made.what, if vello { "Vello" } else { "Skia" });
            }
        }
    }
    told("of_scenes");
}
