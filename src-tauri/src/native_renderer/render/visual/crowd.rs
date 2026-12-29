//! How long a page with thousands of small photos in view takes to draw and
//! what of the GPU's memory it's drawn with: as its photos come, all of it
//! again, as it's panned and zoomed, and at rest. Not a test that fails, as
//! each computer takes its own time:
//! `npm run test:renderer -- --crowd` runs it, `LIGMA_VISUAL_CROWD` how many

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::super::super::{gpu_census, profile};
use super::super::super::span::PASSES;

use super::bursts::{Cards, APART, GRAY};
use super::page::{Fields, Page};
use super::stage::{Fixture, Look, Stage, Till, FETCHES};
use super::steady::{spent, threads};
use super::super::super::rt::Value;
use super::{data, Set};

fn gpu() -> u64 {
    super::touring::both()[0] >> 20
}

fn told(what: &str, began: Instant, times: usize) {
    let lasted = began.elapsed().as_secs_f64() * 1000.0;
    let passes = PASSES.lock().unwrap().take().unwrap_or_default();
    // Without what the GPU took, which is drawn at once with it
    let busy: Duration = passes.iter().flat_map(|pass| &pass.steps).filter(|(name, _)| !name.starts_with("GPU")).map(|(_, took)| *took).sum();
    println!("{what}: {:.0} ms each, {:.1} of them drawing, {} passes, {} MB", lasted / times as f64, busy.as_secs_f64() * 1000.0 / times as f64, passes.len(), gpu());
    spent(&passes);
    PASSES.lock().unwrap().replace(Vec::new());
}

/// How big the images had since were, and of how big, by how many
fn had() {
    let mut sizes = std::collections::BTreeMap::new();
    for (_, kept, whole, _) in super::stage::DECODED.lock().unwrap().replace(Vec::new()).unwrap() {
        *sizes.entry((whole, kept)).or_insert(0) += 1;
    }
    println!("  had as big, of how big: {sizes:?}");
}

#[test]
#[ignore = "only says how long things take"]
fn crowd() {
    let count: usize = std::env::var("LIGMA_VISUAL_CROWD").ok().and_then(|count| count.parse().ok()).unwrap_or(11_400);
    super::close();
    let _fetches = Set::to(&FETCHES, 8);
    let mut cards = Cards::new();
    // As those of avatars and thumbnails are, each whole in its place
    let page = &cards.page;
    let whole = |paint: &u32| page.painted_with(*paint).get("imageScaleMode").is_none_or(|mode| mode.str() == "FILL");
    let photos: Vec<u32> = cards.photos.iter().copied().filter(whole).collect();
    println!("{} of {} paints", photos.len(), cards.photos.len());
    cards.photos = photos;
    cards.whole = true;
    cards.fixture = std::sync::Arc::new(cards.fixture.jpegs(300));
    let size = (2648, 1395);
    let across = (count as f64 * size.0 as f64 / size.1 as f64).sqrt().ceil();
    let each = cards.cards(count, 0, GRAY, 0, across as usize);
    cards.show(&each);
    let look = Look::new(-10.0, -10.0, size.0 as f64 / (across * APART as f64 + 20.0), size);
    // Without what only tests have it do
    super::BARE.store(true, Ordering::Relaxed);
    let mut stage = Stage::open(&cards.fixture, true, None);
    super::stage::DECODED.lock().unwrap().replace(Vec::new());
    println!("{count} photos {:.1} pixels wide, {} MB before", look.scale * 24.0, gpu());
    PASSES.lock().unwrap().replace(Vec::new());
    let began = Instant::now();
    stage.tab("photos").send(&cards.page.whole(), |header| look.put(header));
    stage.rest(Till::Drawn);
    told("opened", began, 1);
    stage.rest(Till::Still);
    // Past when those bigger than the view needs are made smaller
    std::thread::sleep(Duration::from_secs(12));
    told("at rest", began, 1);
    had();
    println!("  small ones {:?} KB", super::super::super::committed::small_images());
    profile::reset();
    let began = Instant::now();
    const TIMES: usize = 10;
    let (mut shown, tiles) = (Duration::ZERO, super::super::TILES_DRAWN[0].load(Ordering::Relaxed));
    for time in 1..=TIMES {
        // Another zoom each time, so none of it's drawn yet
        stage.look(look.zoomed(look.scale * (1.0 + 0.004 * time as f64)));
        let since = Instant::now();
        stage.rest(Till::Drawn);
        shown += since.elapsed();
        // And what's drawn once the zoom settles
        stage.rest(Till::Still);
    }
    println!("all of it again: shown after {:.0} ms, {} tiles in all", shown.as_secs_f64() * 1000.0 / TIMES as f64, super::super::TILES_DRAWN[0].load(Ordering::Relaxed) - tiles);
    told("all of it again", began, TIMES);
    copied("all of it again");
    had();
    if std::env::var_os("LIGMA_NATIVE_PROFILE").is_some() {
        println!("{}", profile::report());
    }
    if gpu_census::on() {
        println!("{}", gpu_census::report());
    }
    stage.rest(Till::Still);
    // Side to side at the one zoom, as someone looking it over does
    PASSES.lock().unwrap().replace(Vec::new());
    let began = Instant::now();
    let mut steps = 0;
    while began.elapsed() < Duration::from_secs(3) {
        let at = began.elapsed().as_secs_f64();
        stage.look(look.moved((at * 1.2).sin() * 900.0, (at * 0.9).sin() * 500.0));
        std::thread::sleep(Duration::from_millis(5));
        steps += 1;
    }
    told("panning", began, steps);
    copied("panning");
    stage.look(look);
    stage.rest(Till::Still);
    PASSES.lock().unwrap().replace(Vec::new());
    let (began, sent) = (Instant::now(), stage.sent());
    let mut steps = 0;
    while began.elapsed() < Duration::from_secs(4) {
        let at = began.elapsed().as_secs_f64();
        stage.look(look.moved((at * 1.5).sin() * 300.0, 0.0).zoomed(look.scale * 2f64.powf((at * 1.1).sin() * 2.0)));
        std::thread::sleep(Duration::from_millis(5));
        steps += 1;
    }
    println!("moved {steps} steps from {sent}, {} shown behind", stage.sent() - stage.showing());
    told("moving", began, steps);
    if gpu_census::on() {
        println!("{}", gpu_census::report());
    }
    copied("moving");
    had();
    stage.look(look);
    stage.rest(Till::Still);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_secs(5));
        println!("back at rest {} MB", gpu());
    }
    if gpu_census::on() {
        println!("{}", gpu_census::report());
    }
    println!("{} waited for tiles", super::super::WAITED_FOR_TILES.load(Ordering::Relaxed));
}

/// Images Vello's atlas took since the last time it was told
fn copied(what: &str) {
    let [images, afresh] = vello::low_level::vello_encoding::image_cache::COPIED.each_ref().map(|count| count.swap(0, Ordering::Relaxed));
    println!("  {what}: {images} images copied into the atlas, packed afresh {afresh} times");
}

/// The same of a page of layers with shadows, blurs, clips, text and photos in
/// them, as an app's screens are, and what of the processor drawing all of it
/// again takes, by thread
#[test]
#[ignore = "only says how long things take"]
fn busy() {
    const KINDS: [&str; 6] = ["shadows", "interface", "clips", "text", "layouts", "photos"];
    const ACROSS: usize = 12;
    super::close();
    let _fetches = Set::to(&FETCHES, 8);
    let fixtures = KINDS.map(|kind| Fixture::open(&data().join(format!("scenes/{kind}.zip"))));
    let pages = fixtures.each_ref().map(|fixture| Page::read(&fixture.frames[0]));
    let mut page = Page::read(&fixtures[0].frames[0]);
    let mut all = Vec::new();
    for at in 0..ACROSS * 7 {
        let kind = &pages[(at + at / ACROSS) % KINDS.len()];
        let Some(copy) = page.pasted(kind, kind.id(kind.root)) else { continue };
        let mut place = Fields::default();
        place.put(((at % ACROSS) as f32 * 800.0, (at / ACROSS) as f32 * 760.0));
        all.push(page.add("STATIC_TRANSFORM_BINDING", vec![("childIndex", Value::Uint(copy)), ("transform", place.get("transform").unwrap().clone())]));
    }
    println!("{} parts, {} nodes", all.len(), page.len());
    page.root = page.add("GROUP", vec![("childIndices", Value::Array(all.into_iter().map(Value::Uint).collect()))]);
    let fixture = fixtures[0].with(&fixtures[1..]);
    let size = (2648, 1395);
    let look = Look::new(-10.0, -10.0, size.0 as f64 / (ACROSS as f64 * 800.0), size);
    super::BARE.store(true, Ordering::Relaxed);
    let mut stage = Stage::open(&fixture, true, None);
    PASSES.lock().unwrap().replace(Vec::new());
    let began = Instant::now();
    stage.tab("busy").send(&page.whole(), |header| look.put(header));
    stage.rest(Till::Drawn);
    told("opened", began, 1);
    stage.rest(Till::Still);
    std::thread::sleep(Duration::from_secs(3));
    told("at rest", began, 1);
    if let Some(to) = std::env::var_os("LIGMA_VISUAL_SHOT") {
        stage.still().write(std::path::Path::new(&to));
    }
    profile::reset();
    const TIMES: usize = 10;
    let count = |what: &std::sync::atomic::AtomicUsize| what.load(Ordering::Relaxed);
    let work = || super::super::WORK.each_ref().map(count);
    let (began, was, tiles, did) = (Instant::now(), threads(), count(&super::super::TILES_DRAWN[0]), work());
    let mut shown = Duration::ZERO;
    for time in 1..=TIMES {
        stage.look(look.zoomed(look.scale * (1.0 + 0.004 * time as f64)));
        let since = Instant::now();
        stage.rest(Till::Drawn);
        shown += since.elapsed();
        stage.rest(Till::Still);
    }
    let each = |all: f64| all * 1000.0 / TIMES as f64;
    let now = threads();
    let mut took: Vec<(f64, &String)> = now.iter().map(|(name, all)| (each(all - was.get(name).copied().unwrap_or(0.0)), name)).collect();
    took.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("all of it again: shown after {:.0} ms, {} tiles, made, drew and pixels {:?} each", each(shown.as_secs_f64()), (count(&super::super::TILES_DRAWN[0]) - tiles) / TIMES, std::array::from_fn::<usize, 3, _>(|at| (work()[at] - did[at]) / TIMES));
    println!("  of the processor, ms each: {:.0} in all, {}", took.iter().map(|(took, _)| took).sum::<f64>(), took.iter().take(6).map(|(took, name)| format!("{name} {took:.1}")).collect::<Vec<_>>().join(", "));
    told("all of it again", began, TIMES);
    if std::env::var_os("LIGMA_NATIVE_PROFILE").is_some() {
        println!("{}", profile::report());
    }
    stage.look(look);
    stage.rest(Till::Still);
    // Photos that come one after another, as most of a file's do
    let (was, parts) = (threads(), count(&super::super::PARTS_DRAWN));
    for time in 0..TIMES {
        stage.sharpen(look, &[[200.0 + time as f64 * 200.0, 500.0, 40.0, 40.0]]);
        stage.rest(Till::Still);
    }
    let took = threads().iter().map(|(name, all)| each(all - was.get(name).copied().unwrap_or(0.0))).sum::<f64>();
    println!("a photo come: {took:.1} ms of the processor each, {} parts of all of it drawn again", count(&super::super::PARTS_DRAWN) - parts);
    // In and out over all of it, as fast as someone would
    PASSES.lock().unwrap().replace(Vec::new());
    let (began, was, mut steps) = (Instant::now(), threads(), 0);
    while began.elapsed() < Duration::from_secs(4) {
        let at = began.elapsed().as_secs_f64();
        stage.look(look.moved((at * 1.5).sin() * 300.0, 0.0).zoomed(look.scale * 2f64.powf((at * 1.1).sin() * 2.0)));
        std::thread::sleep(Duration::from_millis(5));
        steps += 1;
    }
    let (now, all) = (threads(), began.elapsed().as_secs_f64());
    let mut took: Vec<(f64, &String)> = now.iter().map(|(name, all)| (all - was.get(name).copied().unwrap_or(0.0), name)).collect();
    took.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("moving, of the processor, % of one: {}", took.iter().take(6).map(|(took, name)| format!("{name} {:.0}", took * 100.0 / all)).collect::<Vec<_>>().join(", "));
    told("moving", began, steps);
}

/// What a page takes to draw while its photos come one after another, as
/// they do from Figma, and the view's still
#[test]
#[ignore = "only says how long things take"]
fn coming() {
    const PHOTOS: usize = 3000;
    super::close();
    let _fetches = Set::to(&FETCHES, 8);
    // About 200 a second
    let _pace = Set::to(&super::stage::PACE, 40);
    let mut cards = Cards::new();
    cards.whole = true;
    cards.fixture = std::sync::Arc::new(cards.fixture.jpegs(300));
    let size = (2648, 1395);
    let across = (PHOTOS as f64 * size.0 as f64 / size.1 as f64).sqrt().ceil();
    let each = cards.cards(PHOTOS, 0, GRAY, 0, across as usize);
    cards.show(&each);
    let look = Look::new(-10.3, -10.4, size.0 as f64 / (across * APART as f64 + 20.0), size);
    super::BARE.store(true, Ordering::Relaxed);
    let mut stage = Stage::open(&cards.fixture, true, None);
    PASSES.lock().unwrap().replace(Vec::new());
    let count = |what: &std::sync::atomic::AtomicUsize| what.load(Ordering::Relaxed);
    let (began, was, parts, drew) = (Instant::now(), threads(), count(&super::super::PARTS_DRAWN), count(&super::super::WORK[2]));
    stage.tab("photos").send(&cards.page.whole(), |header| look.put(header));
    stage.rest(Till::Still);
    let took = |thread: &str| threads().get(thread).copied().unwrap_or(0.0) - was.get(thread).copied().unwrap_or(0.0);
    let views = (count(&super::super::WORK[2]) - drew) as f64 / (size.0 * size.1) as f64;
    println!("{PHOTOS} photos came in {:.1} s: {:.2} s of the processor to draw them, {views:.0} times the view drawn, {} parts of it at rest", began.elapsed().as_secs_f64(), took("native-render"), count(&super::super::PARTS_DRAWN) - parts);
    told("coming", began, 1);
}
