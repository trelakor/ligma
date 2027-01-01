//! What the GPU's programs take to compile: whatever's first drawn with one
//! waits for it, unless it's compiled beforehand

use std::path::PathBuf;
use std::sync::MutexGuard;

use skia_safe::{shaders, BlendMode, Color, ColorType, Data, FilterMode, ImageInfo, Matrix, MipmapMode, Paint, Rect, SamplingOptions, TileMode};

use super::super::super::draw::Kit;
use super::super::super::packed;
use super::super::super::present::Device;
use super::super::super::shader_cache::{Made, MADE};
use super::super::super::vello::{instance_flags, start};
use super::super::{Gpu, AT_ONCE};
use super::{all_packed, open, scenes, software, view, Look, Set};

/// One at a time, as what's compiled is counted for all
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn watch() -> MutexGuard<'static, ()> {
    let one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    MADE.lock().unwrap().replace(Vec::new());
    one
}

/// They run on any card, driver and Windows that runs Vello, for those that
/// come with the app to be of use there, not only where they were made
#[test]
fn of_vello_run_anywhere() {
    for made in vello_starts() {
        let read = |at: usize| u32::from_le_bytes(made.program[at..at + 4].try_into().unwrap());
        // Its parts, each of a name, a size and what's in it
        let at = (0..read(28) as usize).map(|part| read(32 + part * 4) as usize).find(|&at| made.program[at..].starts_with(b"DXIL")).expect("DXC made it");
        let version = read(at + 8);
        assert_eq!((version >> 4 & 15, version & 15), (6, 0), "the shader model of {}", made.what);
    }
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

/// Scenes that have layers Skia draws for Vello, as in perspective, which takes
/// another program by how much of one is in a tile. Which tiles come first
/// depends on how fast they're drawn, so they're drawn on the way there from
/// closer up and further out as well
const IN_PARTS: [&str; 5] = ["frosted", "in_patterns", "panes", "turned3d", "turned_things"];

/// How many pictures Skia's given at once as it's seen what it asks for. It
/// puts what's alike together as far as it has it, and asks for another by
/// what it did, and how much it's given depends on how fast that's drawn
const AT_ONCES: [usize; 5] = [1, 2, 4, 8, usize::MAX];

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
    // With D3D12's checks they're compiled to be looked into, not as the
    // app has them
    if !instance_flags().is_empty() {
        println!("programs::of_vello: not with checks");
        return;
    }
    let made = vello_starts();
    let missing: Vec<&str> = made.iter().filter(|made| packed::vello(made.key).as_ref() != Some(&made.program)).map(|made| made.what.as_str()).collect();
    assert!(missing.is_empty(), "{} of {} aren't in the app as they're compiled now, which `npm run programs` puts there: {missing:?}", missing.len(), made.len());
}

/// All that's to be packed, for `npm run programs`, which has it done with a
/// GPU and without one, by a few processes at once, each saying which it is in
/// `LIGMA_PROGRAMS_PART`
#[test]
#[ignore = "makes what's in the app"]
fn left_to_pack() {
    if std::env::var("LIGMA_PROGRAMS_PART").is_ok_and(|part| part == "1") {
        vello_starts();
        skias();
    }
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

/// Adds those tests met that aren't there. Which Skia puts together also goes
/// by when photos come and how long all takes, so a slow computer can meet ones
/// no other has
#[test]
#[ignore = "makes what's in the app"]
fn adds() {
    let missing = PathBuf::from(std::env::var_os("LIGMA_PROGRAMS_MISSING").expect("where from"));
    let all = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/native_renderer/programs/skia.pack")).unwrap();
    for key in packed::keys(&all) {
        std::fs::write(missing.join(format!("{key:032x}")), packed::find(&all, key).unwrap()).unwrap();
    }
    pack("skia", missing, 64 << 10);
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
/// Skia puts together from what's drawn, which there are too many of to ask
/// for
#[test]
#[ignore = "takes minutes, and other tests fail where one's too slow"]
fn of_scenes() {
    met();
}

fn met() {
    let _one = watch();
    let only = std::env::var("LIGMA_VISUAL_SCENES").ok();
    // Those that asked for any with a GPU, before it's done without one: which
    // of Skia's parts a scene takes is the same, though what they compile to
    // may not be, and most take none that others don't, minutes each in all
    let asked = std::env::var_os("LIGMA_PROGRAMS").map(|to| PathBuf::from(to).join("asked"));
    let known = asked.clone().filter(|asked| software() && asked.exists());
    let mut drawn = 0;
    for vello in [false, true] {
        for (scene, views) in scenes::TESTED {
            if only.as_ref().is_some_and(|only| !only.split_whitespace().any(|name| name == *scene)) {
                continue;
            }
            let name = format!("{scene} by {}", if vello { "Vello" } else { "Skia" });
            if known.as_ref().is_some_and(|known| !known.join(&name).exists()) {
                continue;
            }
            // Each by whichever process comes to it first
            let taken = asked.as_ref().map(|asked| asked.with_file_name(if software() { "taken without" } else { "taken" }));
            if taken.is_some_and(|taken| std::fs::create_dir_all(&taken).is_err() || std::fs::File::create_new(taken.join(&name)).is_err()) {
                continue;
            }
            drawn += 1;
            let had = MADE.lock().unwrap().as_ref().unwrap().len();
            let since = std::time::Instant::now();
            open(&format!("scenes/{scene}"), vello, |open| {
                for at in *views {
                    let to = view(scene, at);
                    let at_onces = if vello { &[0][..] } else if software() { &AT_ONCES[..1] } else { &AT_ONCES[..] };
                    // With images as big as another view wanted them, and as
                    // they come for this one, of which Skia takes other texels
                    for (&at_once, afresh) in at_onces.iter().take(1).map(|at_once| (at_once, false)).chain(at_onces.iter().map(|at_once| (at_once, true))) {
                        let _as_many = Set::to(&AT_ONCE, at_once);
                        if afresh {
                            open.stage.forget();
                        }
                        open.start(to).still();
                        if !vello {
                            open.late(to);
                        }
                    }
                    for from in scenes::around(to).into_iter().filter(|_| vello && IN_PARTS.contains(scene)) {
                        let stage = open.start(from);
                        stage.still();
                        // At rest on the way too, so it's the same each time
                        for t in [0.35, 0.7, 1.0] {
                            let mix = |a: f64, b: f64| a + (b - a) * t;
                            stage.look(Look { x: mix(from.x, to.x), y: mix(from.y, to.y), scale: from.scale * (to.scale / from.scale).powf(t), ..to });
                            stage.still();
                        }
                    }
                }
            });
            let mut made = MADE.lock().unwrap();
            let new = &mut made.as_mut().unwrap()[had..];
            println!("  {name}: {} in {:.1} s", new.len(), since.elapsed().as_secs_f64());
            for made in &mut *new {
                made.what = format!("{} in {name}", made.what);
            }
            if let Some(asked) = asked.as_ref().filter(|_| !new.is_empty()) {
                let to = if software() { asked.with_extension("without") } else { asked.clone() };
                std::fs::create_dir_all(&to).unwrap();
                std::fs::write(to.join(&name), new.iter().map(|made| format!("{:032x}\n", made.key)).collect::<String>()).unwrap();
            }
        }
    }
    // Others took them all before this process came
    if drawn > 0 || asked.is_none() {
        told("of_scenes");
    }
}
