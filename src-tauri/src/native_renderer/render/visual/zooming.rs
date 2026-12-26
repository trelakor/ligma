//! What images take while the view zooms from all of a page into places on it
//! and back out, by why each is held, and how sharp those on screen are
//! meanwhile. Not a test that fails, as it's for a recording of a big file of
//! your own, as `opening` is: `LIGMA_VISUAL_OWN="path|x|y|scale"`, looked at
//! where all of it shows

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use skia_safe::Rect;

use super::super::super::run::fitted;
use super::super::{Img, Painter, EFFECT, PLACEHOLDER, RENDER};
use super::stage::{Till, FETCHES};
use super::{open, Look, RAN_OUT};

/// Bytes of images copied to the GPU and not yet taken in
pub static COMING: AtomicUsize = AtomicUsize::new(0);

pub const WHY: [&str; 9] = ["shown", "too big", "near", "just seen", "seen", "small", "others", "coming", "replaced"];

#[derive(Default)]
pub struct Watched {
    passes: Vec<Pass>,
    came: Vec<Came>,
    /// Where each image is drawn, and all there is, from the first pass
    pub places: Vec<(u32, Rect)>,
    pub all: Rect,
    /// How wide each image on screen was the pass before
    widths: HashMap<String, i32>,
}

#[derive(Clone)]
struct Pass {
    at: Instant,
    bytes: [usize; WHY.len()],
    /// All the process has of the GPU's memory
    gpu: usize,
    /// Images on screen smaller than they show, how much of the view they
    /// are by how many times too small, and those smaller than a pass ago
    blurry: usize,
    blur: f64,
    lessened: usize,
}

struct Came {
    bytes: usize,
    /// Whether it's as big as it shows, None once it's left the screen
    shown: Option<bool>,
}

pub static WATCHED: Mutex<Option<Watched>> = Mutex::new(None);

impl Watched {
    pub fn passes(&self) -> impl Iterator<Item = (Instant, [usize; WHY.len()])> + '_ {
        self.passes.iter().map(|pass| (pass.at, pass.bytes))
    }
}

impl Painter {
    /// How many pixels wide each image on screen is needed, and how much of
    /// the view it's drawn over
    fn on_screen(&self) -> HashMap<&str, (f64, f64)> {
        let mut out: HashMap<&str, (f64, f64)> = HashMap::new();
        let Some(view) = &self.view else { return out };
        let seen = Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32);
        for (px, uses) in self.vello_uses.values() {
            for (key, width, at) in uses {
                let mut over = *at;
                if !over.intersect(seen) {
                    continue;
                }
                let entry = out.entry(key).or_default();
                entry.0 = entry.0.max(width * (view.zoom / px.max(1e-6) as f64));
                entry.1 = (entry.1 + (over.width() * over.height()) as f64 / (view.w * view.h)).min(1.0);
            }
        }
        out
    }

    pub(in crate::native_renderer::render) fn watch_images(&mut self, gone: usize) {
        let mut watched = WATCHED.lock().unwrap();
        let Some(watched) = watched.as_mut() else { return };
        if watched.places.is_empty() {
            watched.places = self.vello_uses.values().flat_map(|(_, uses)| uses).filter_map(|(key, _, at)| Some((self.images.get(key).filter(|_| !key.starts_with(EFFECT))?.original.0, *at))).collect();
            for unit in &self.units {
                watched.all.join(unit.bounds);
            }
        }
        let shown = self.on_screen();
        let near = self.view.as_ref().map_or(Rect::default(), |view| Rect::from_xywh(view.x as f32, view.y as f32, view.w as f32, view.h as f32).with_outset((view.w as f32, view.h as f32)));
        let around: std::collections::HashSet<&str> = self.vello_uses.values().flat_map(|(_, uses)| uses).filter(|(.., at)| Rect::intersects2(at, &near)).map(|(key, ..)| key.as_str()).collect();
        let mut bytes = [0; WHY.len()];
        let (mut blurry, mut blur, mut lessened) = (0, 0.0, 0);
        let mut widths = HashMap::new();
        let mut once = std::collections::HashSet::new();
        for (key, img) in &self.images {
            let side = img.image.width().max(img.image.height());
            if let Some((width, over)) = shown.get(key.as_str()) {
                let fits = fitted(img.original, *width) as i32;
                if side < fits && !key.starts_with(EFFECT) {
                    blurry += 1;
                    blur += over * (fits as f64 / side as f64).log2();
                    lessened += usize::from(watched.widths.get(key).is_some_and(|was| *was > side));
                }
                widths.insert(key.clone(), side);
            }
            if !once.insert(img.image.unique_id()) {
                continue;
            }
            if key.starts_with(EFFECT) || key.starts_with(RENDER) {
                bytes[6] += img.bytes();
            } else if let Some((width, _)) = shown.get(key.as_str()) {
                let fits = fitted(img.original, *width) as f64 / side as f64;
                let needs = (img.bytes() as f64 * (fits * fits).min(1.0)) as usize;
                bytes[0] += needs;
                bytes[1] += img.bytes() - needs;
            } else if side <= PLACEHOLDER {
                bytes[5] += img.bytes();
            } else if self.vello_in_view.get(key).is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(300)) {
                bytes[3] += img.bytes();
            } else if around.contains(key.as_str()) {
                bytes[2] += img.bytes();
            } else {
                bytes[4] += img.bytes();
            }
        }
        self.watch_ages(&shown.keys().map(|key| key.to_string()).collect());
        bytes[7] = COMING.load(Ordering::Relaxed);
        bytes[8] = gone;
        watched.widths = widths;
        watched.passes.push(Pass { at: Instant::now(), bytes, gpu: self.gpu.used() as usize, blurry, blur, lessened });
    }

    /// Image `key` is taken in
    pub(in crate::native_renderer::render) fn watch_came(&self, key: &str, img: &Img) {
        COMING.fetch_sub(img.bytes(), Ordering::Relaxed);
        if let Some(watched) = WATCHED.lock().unwrap().as_mut() {
            let side = img.image.width().max(img.image.height()) as u32;
            let shown = self.on_screen().get(key).map(|(width, _)| fitted(img.original, *width) == side);
            watched.came.push(Came { bytes: img.bytes(), shown });
        }
    }
}

/// The middles of `count` places far apart with the most images about them
pub fn places(images: &[(u32, Rect)], count: usize) -> Vec<(f64, f64)> {
    let about = |x: f32, y: f32, (w, h): (f32, f32)| images.iter().filter(|(_, at)| Rect::intersects2(at, &Rect::from_xywh(x - w / 2.0, y - h / 2.0, w, h))).count();
    let mut by: Vec<(usize, f32, f32)> = images.iter().map(|(_, at)| (at.center_x(), at.center_y())).map(|(x, y)| (about(x, y, (1920.0, 1080.0)).min(6) * 4 + about(x, y, (7680.0, 4320.0)), x, y)).collect();
    by.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (_, x, y) in by {
        let (x, y) = (x as f64, y as f64);
        if out.len() < count && out.iter().all(|(a, b)| (a - x).hypot(b - y) > 6000.0) {
            out.push((x, y));
        }
    }
    out
}
const STEP: Duration = Duration::from_millis(5);

#[test]
#[ignore = "only says what it takes"]
fn zooming() {
    let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") else { return };
    let parts: Vec<&str> = own.split('|').collect();
    let number = |index: usize| parts[index].parse::<f64>().unwrap();
    let out = Look::new(number(1), number(2), number(3), (1920, 1080));
    let set = |name: &str, or: f64| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(or);
    let (into, close) = (set("LIGMA_VISUAL_INTO", 0.5), set("LIGMA_VISUAL_CLOSE", 1.0));
    FETCHES.store(8, Ordering::Relaxed);
    open(parts[0], true, |open| {
        let stage = open.start(out);
        stage.rest(Till::Shown);
        // Where things are, from the first pass
        *WATCHED.lock().unwrap() = Some(Watched::default());
        stage.look(out.moved(1.0, 0.0));
        stage.rest(Till::Shown);
        let first = WATCHED.lock().unwrap().take().unwrap();
        let all = first.all;
        let far = (1920.0 / all.width().max(1.0) as f64).min(1080.0 / all.height().max(1.0) as f64).max(0.0156);
        let whole = Look { x: all.center_x() as f64 - 960.0 / far, y: all.center_y() as f64 - 540.0 / far, scale: far, ..out };
        stage.look(whole.on_pixels());
        stage.rest(Till::Shown);
        *WATCHED.lock().unwrap() = Some(Watched::default());
        stage.look(whole.on_pixels().moved(1.0, 0.0));
        stage.rest(Till::Shown);
        let first = WATCHED.lock().unwrap().take().unwrap();
        let places: Vec<(f64, f64)> = std::env::var("LIGMA_VISUAL_AT").map(|at| at.split(' ').map(|at| at.split_once(',').unwrap()).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect()).unwrap_or_else(|_| places(&first.places, set("LIGMA_VISUAL_PLACES", 6.0) as usize));
        println!("zooming: LIGMA_VISUAL_AT=\"{}\"", places.iter().map(|(x, y)| format!("{x:.0},{y:.0}")).collect::<Vec<_>>().join(" "));
        println!("zooming: {} images over {:.0}x{:.0}, out at {far:.4}, into {} places", first.places.len(), all.width(), all.height(), places.len());
        let asked = stage.images.asked.load(Ordering::Relaxed);
        *WATCHED.lock().unwrap() = Some(Watched::default());
        let mut stops = Vec::new();
        for (x, y) in places {
            let zoom = |stage: &mut super::Stage, from: f64, to: f64, lasts: f64| {
                let began = Instant::now();
                let mut next = began;
                loop {
                    let part = (began.elapsed().as_secs_f64() / lasts).min(1.0);
                    let scale = from * (to / from).powf(part);
                    stage.look(Look { x: x - 960.0 / scale, y: y - 540.0 / scale, scale, ..out }.on_pixels());
                    if part >= 1.0 {
                        break (began, Instant::now());
                    }
                    next += STEP;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            };
            let zoomed = zoom(stage, far, close, into);
            std::thread::sleep(Duration::from_millis(1200));
            let had = stage.images.asked.load(Ordering::Relaxed);
            let left = Instant::now();
            let back = zoom(stage, close, far, into);
            std::thread::sleep(Duration::from_millis(700));
            stops.push((zoomed, left, back, Instant::now(), had, stage.images.asked.load(Ordering::Relaxed)));
        }
        let asked = stage.images.asked.load(Ordering::Relaxed) - asked;
        stage.rest(Till::Shown);
        let watched = WATCHED.lock().unwrap().take().unwrap();
        let mb = |bytes: usize| bytes as f64 / 1048576.0;
        let all = |pass: &Pass| pass.bytes.iter().sum::<usize>();
        let say = |what: &str, pass: &Pass| {
            let by: Vec<String> = WHY.iter().zip(pass.bytes).filter(|(_, bytes)| *bytes >> 20 > 0).map(|(why, bytes)| format!("{why} {:.0}", mb(bytes))).collect();
            println!("  {what} {:4.0} MB of {:.0}: {}", mb(all(pass)), mb(pass.gpu), by.join(", "));
        };
        println!("zooming: {asked} images had, {} MB on the GPU at most, {} ran out of room", watched.passes.iter().map(|pass| pass.gpu).max().unwrap_or(0) >> 20, RAN_OUT.load(Ordering::Relaxed));
        let kinds: [&dyn Fn(&Came) -> bool; 3] = [&|came| came.shown == Some(true), &|came| came.shown == Some(false), &|came| came.shown.is_none()];
        let [right, other, left] = kinds.map(|kind| (watched.came.iter().filter(|came| kind(came)).count(), mb(watched.came.iter().filter(|came| kind(came)).map(|came| came.bytes).sum())));
        println!("  came as big as shown {} {:.0} MB, at another size {} {:.0} MB, off the screen {} {:.0} MB", right.0, right.1, other.0, other.1, left.0, left.1);
        let (mut peaks, mut sharp, mut blurred) = (Vec::new(), Vec::new(), Vec::new());
        let blur_of = |during: &[&Pass]| during.windows(2).map(|two| two[0].blur * (two[1].at - two[0].at).as_secs_f64() * 1000.0).sum::<f64>();
        let (mut outs, mut whole, mut gpus) = (Vec::new(), Vec::new(), Vec::new());
        for (index, ((began, stopped), left, (_, back), next, had, has)) in stops.iter().enumerate() {
            let after: Vec<&Pass> = watched.passes.iter().filter(|pass| pass.at > *left && pass.at <= *next).collect();
            let sharp_out = after.iter().rev().find(|pass| pass.blurry > 0).map_or(0.0, |pass| pass.at.saturating_duration_since(*back).as_secs_f64() * 1000.0);
            let out_peak = after.iter().map(|pass| all(pass)).max().unwrap_or(0);
            outs.push(blur_of(&after));
            whole.push(mb(out_peak));
            println!("  out of {index}: most {:.0} MB, sharp {sharp_out:.0} ms after, blur {:.0}, {} had", mb(out_peak), blur_of(&after), has - had);
            let during: Vec<&Pass> = watched.passes.iter().filter(|pass| pass.at >= *began && pass.at <= *left).collect();
            let peak = during.iter().max_by_key(|pass| all(pass)).unwrap();
            let last = during.iter().rev().find(|pass| pass.blurry > 0).map_or(0.0, |pass| pass.at.saturating_duration_since(*stopped).as_secs_f64() * 1000.0);
            let blur = blur_of(&during);
            println!("  into {index}: most {:.0} ms in, sharp {last:.0} ms after, blur {blur:.0}, {} shown smaller than before", (peak.at - *began).as_secs_f64() * 1000.0, during.iter().map(|pass| pass.lessened).sum::<usize>());
            say("  then", peak);
            let fullest = during.iter().max_by_key(|pass| pass.gpu).unwrap();
            say(&format!("  GPU's, {:.0} ms in", (fullest.at - *began).as_secs_f64() * 1000.0), fullest);
            gpus.push((mb(peak.gpu), mb(fullest.gpu)));
            if std::env::var_os("LIGMA_VISUAL_EACH").is_some() {
                let mut next = *began;
                for pass in during.iter() {
                    if pass.at >= next {
                        next = pass.at + Duration::from_millis(40);
                        say(&format!("    {:4.0} ms, {} blurry", (pass.at - *began).as_secs_f64() * 1000.0, pass.blurry), pass);
                    }
                }
            }
            peaks.push(mb(all(peak)));
            sharp.push(last);
            blurred.push(blur);
        }
        let mean = |all: &[f64]| all.iter().sum::<f64>() / all.len() as f64;
        let gpus = [mean(&gpus.iter().map(|gpu| gpu.0).collect::<Vec<_>>()), mean(&gpus.iter().map(|gpu| gpu.1).collect::<Vec<_>>())];
        println!("zooming: GPU {:.0} MB on average as images peak, {:.0} at most", gpus[0], gpus[1]);
        println!("zooming: images at most {:.0} MB, {:.0} on average over places, sharp after {:.0} ms, blur {:.0} and {:.0} back out, most back out {:.0} on average, {} shown smaller in all", peaks.iter().fold(0.0f64, |a, b| a.max(*b)), mean(&peaks), mean(&sharp), mean(&blurred), mean(&outs), mean(&whole), watched.passes.iter().map(|pass| pass.lessened).sum::<usize>());
    });
}
