//! How even frames are as the view pans and zooms, a step every 5 ms, both
//! while a file opens, its images still coming, and once it's all there. Not
//! a test that fails, as each computer takes its own time:
//! `npm run test:renderer -- --steady` runs it

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::super::present::{COARSE_SHOWN, SHOWN};
use super::super::super::shader_cache::ASKED;
use super::super::super::span::{Timed, PASSES};
use super::super::super::vello::{SHELF_FROM, SKIA_DREW, WAITS_FOR_GPU};
use super::memory::gpu_used;
use super::super::{Device, Gpu, Img, ATLAS_IN_TEST, DRAWN_AGAIN, TILE, TILES_DRAWN, UPLOADED_HERE, WAITED_FOR_TILES};
use super::stage::{Stage, Till, DECODED, FETCHES, SMALLS};
use super::{check, near, open, Allow, Look, Set, RAN_OUT};

const STEP: Duration = Duration::from_millis(5);
/// A pan, a zoom in, a pan, a zoom back out and a rest take this long
const ROUND: f64 = 4.0;

/// Where the view is `at` seconds on, or None while it rests
pub(super) fn moved(start: Look, at: f64) -> Option<Look> {
    let (round, t) = ((at / ROUND).floor(), at % ROUND);
    let smooth = |t: f64| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let zoom = 2f64.powf(2.0 * (smooth((t - 1.0) / 0.5) - smooth((t - 3.0) / 0.5)));
    // Pixels a second, each round another way, back where it was after 4
    let turn = round * std::f64::consts::FRAC_PI_2 + 0.4;
    let far = 1500.0 * (t.min(1.0) + (t - 1.5).clamp(0.0, 1.5) / 4.0);
    let (mut x, mut y) = (0.0, 0.0);
    for before in 0..round as u32 {
        let turn = (before % 4) as f64 * std::f64::consts::FRAC_PI_2 + 0.4;
        x += turn.cos() * 1500.0 * 1.375;
        y += turn.sin() * 1500.0 * 1.375;
    }
    let look = start.moved(x + turn.cos() * far, y + turn.sin() * far);
    (t < 3.5).then(|| look.zoomed(start.scale * zoom))
}

/// Where the view is `at` seconds into a tour of what `start` shows, from
/// all of the page into one place, about it, out and on to the next
pub(super) fn toured(start: Look, at: f64) -> Option<Look> {
    const INTO: f64 = 0.65;
    const ABOUT: f64 = 1.4;
    const OUT: f64 = 0.5;
    // Parts of the view across and down
    const PLACES: [(f64, f64); 7] = [(0.1, 0.2), (0.4, 0.25), (0.75, 0.15), (0.85, 0.55), (0.5, 0.6), (0.2, 0.7), (0.6, 0.9)];
    let lap = INTO + ABOUT + OUT;
    let (across, down) = PLACES[(at / lap) as usize % PLACES.len()];
    let (t, near, far) = (at % lap, 1.0f64, 0.0156f64);
    let wide = (start.size.0 as f64, start.size.1 as f64);
    let (mut x, mut y) = (start.x + across * wide.0 / start.scale, start.y + down * wide.1 / start.scale);
    let scale = if t < INTO {
        far * (near / far).powf(t / INTO)
    } else if t < INTO + ABOUT {
        let turn = (t - INTO) / ABOUT * std::f64::consts::TAU;
        (x, y) = (x + 0.35 * 2500.0 * turn.sin(), y + 0.25 * 2500.0 * (2.0 * turn).sin());
        near
    } else {
        near * (0.05 / near).powf((t - INTO - ABOUT) / OUT)
    };
    Some(Look { x: x - wide.0 / 2.0 / scale, y: y - wide.1 / 2.0 / scale, scale, ..start })
}

/// `toured` a little at a time, at rest for `rests` seconds between: a little
/// past one, it sets off while what changed is drawn again
fn rested(start: Look, at: f64, rests: f64) -> Option<Look> {
    const MOVES: f64 = 0.35;
    let (round, t) = ((at / (MOVES + rests)).floor(), at % (MOVES + rests));
    (t < MOVES).then(|| toured(start, round * MOVES + t)).flatten()
}

/// Half, most of 20, of 100, and the longest
pub(super) fn spread(mut all: Vec<f64>) -> String {
    all.sort_by(f64::total_cmp);
    let at = |part: f64| all.get(((all.len().max(1) - 1) as f64 * part).ceil() as usize).copied().unwrap_or(0.0);
    format!("p50 {:5.2}  p95 {:6.2}  p99 {:6.2}  worst {:6.2} ms of {}", at(0.5), at(0.95), at(0.99), at(1.0), all.len())
}

fn seconds(time: &windows::Win32::Foundation::FILETIME) -> f64 {
    (((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64) as f64 / 1e7
}

pub(super) fn cpu_time() -> f64 {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut times = [windows::Win32::Foundation::FILETIME::default(); 4];
    let [made, ended, kernel, user] = &mut times;
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user) };
    seconds(kernel) + seconds(user)
}

/// Whether the view went on moving at `at`
fn moves(sent: &[(u64, Instant)], at: Instant) -> bool {
    let next = sent.partition_point(|(_, sent)| *sent <= at);
    sent.get(next).is_some_and(|(_, sent)| *sent - at < STEP * 3)
}

/// Memory this process has of its own
pub(super) fn private_bytes() -> u64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of_val(&memory) as u32;
    let _ = unsafe { GetProcessMemoryInfo(windows::Win32::System::Threading::GetCurrentProcess(), &mut memory as *mut _ as *mut _, size) };
    memory.PrivateUsage as u64
}

fn moving(what: &str, stage: &mut Stage, path: impl Fn(f64) -> Option<Look>, lasts: f64) {
    moving_from(what, stage, Instant::now(), path, lasts);
}

/// `moving`, its seconds counted from `began`
fn moving_from(what: &str, stage: &mut Stage, began: Instant, path: impl Fn(f64) -> Option<Look>, lasts: f64) {
    let since = |stage: &Stage| (stage.images.asked.load(Ordering::Relaxed), RAN_OUT.load(Ordering::Relaxed), WAITS_FOR_GPU.load(Ordering::Relaxed));
    let before = since(stage);
    PASSES.lock().unwrap().replace(Vec::new());
    SHOWN.lock().unwrap().replace(Vec::new());
    let (stop, most, held) = (AtomicBool::new(false), AtomicU64::new(0), AtomicU64::new(0));
    let (mut sent, by_thread, cpu) = (Vec::new(), threads(), cpu_time());
    let (used, images) = (Mutex::new(Vec::new()), stage.images.clone());
    let standing = std::thread::scope(|scope| {
        let standing = std::env::var_os("LIGMA_VISUAL_STANDING").map(|_| scope.spawn(|| super::cpu::standing("native-render", &stop)));
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let now = (gpu_used(), private_bytes());
                most.fetch_max(now.0, Ordering::Relaxed);
                held.fetch_max(now.1, Ordering::Relaxed);
                used.lock().unwrap().push((Instant::now(), now, [images.asked.load(Ordering::Relaxed), ASKED.load(Ordering::Relaxed) as usize]));
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let mut next = Instant::now();
        while began.elapsed().as_secs_f64() < lasts {
            if let Some(look) = path((next - began).as_secs_f64()) {
                stage.look(look);
                sent.push((stage.sent(), Instant::now()));
            }
            next += STEP;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        stop.store(true, Ordering::Relaxed);
        standing.map(|standing| standing.join().unwrap())
    });
    let cpu = (cpu_time() - cpu) / began.elapsed().as_secs_f64();
    let busiest = busiest(&by_thread, began.elapsed());
    let (gaps, passes): (Vec<Timed>, Vec<Timed>) = PASSES.lock().unwrap().take().unwrap_or_default().into_iter().partition(|pass| pass.thread == "native-present");
    let (passes, others): (Vec<Timed>, Vec<Timed>) = passes.into_iter().partition(|pass| pass.thread == "native-render");
    // Those as the view rested waited for it to move again
    let gaps: Vec<Timed> = gaps.into_iter().filter(|gap| moves(&sent, gap.began)).collect();
    let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
    let after = since(stage);
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    println!("{what}: {} steps, {} images had, {} MB of the GPU and {} of the process at most, {:.2} processors, {} drawn twice for room, the GPU waited for {} times", sent.len(), after.0 - before.0, most.load(Ordering::Relaxed) >> 20, held.load(Ordering::Relaxed) >> 20, cpu, after.1 - before.1, after.2 - before.2);
    println!("  busiest: {busiest}");
    // Between frames while the view moves, and how long each step took to
    // be on screen, or one after it
    println!("  frames   {}", spread(gaps.iter().map(|gap| ms(gap.took)).collect()));
    if std::env::var_os("LIGMA_VISUAL_RAW").is_some() {
        println!("raw {what} {}", gaps.iter().map(|gap| format!("{:.2}", ms(gap.took))).collect::<Vec<_>>().join(" "));
    }
    let mut frames = shown.iter().peekable();
    let mut late = Vec::new();
    for (seq, at) in &sent {
        while frames.next_if(|(_, shown, _)| shown < seq).is_some() {}
        late.extend(frames.peek().map(|(on, ..)| (*at, on.saturating_duration_since(*at))));
    }
    println!("  late     {}", spread(late.iter().map(|(_, took)| ms(*took)).collect()));
    println!("  first frame after {:.0} ms", shown.first().map_or(f64::NAN, |(on, ..)| ms(on.saturating_duration_since(began))));
    // Where the view's far behind the hand
    for behind in late.chunk_by(|one, next| (one.1.as_millis() > 20) == (next.1.as_millis() > 20)).filter(|steps| steps[0].1.as_millis() > 20) {
        let (first, last) = (behind[0], behind[behind.len() - 1]);
        println!("  behind from {:.0} to {:.0} ms, {} steps, by {:.0} ms at first and {:.0} at last", ms(first.0 - began), ms(last.0 - began), behind.len(), ms(first.1), ms(last.1));
    }
    println!("  drawing  {}", spread(shown.iter().map(|(.., took)| ms(*took)).collect()));
    println!("  passes   {}", spread(passes.iter().map(|pass| ms(pass.took)).collect()));
    // What each of the longest frames had meanwhile, on every thread
    let mut longest: Vec<&Timed> = gaps.iter().collect();
    longest.sort_by_key(|gap| std::cmp::Reverse(gap.took));
    let all = [&passes[..], &others[..]].concat();
    for gap in longest.into_iter().take(6) {
        let since = |at: Instant| if at >= gap.began { ms(at - gap.began) } else { -ms(gap.began - at) };
        println!("  long frame at {:.2} s of {:.0} ms: {}", (gap.began - began).as_secs_f64(), ms(gap.took), gap.tree);
        for pass in all.iter().filter(|pass| pass.began < gap.began + gap.took && pass.began + pass.took > gap.began && pass.took.as_millis() >= 2) {
            println!("      {:6.1} to {:6.1} {}: {}", since(pass.began), since(pass.began + pass.took), pass.thread, pass.tree.chars().take(330).collect::<String>());
        }
    }
    // How long the thread that draws was still at it as the view set off
    // from a rest, before it took that in
    let set_off = sent.windows(2).filter(|two| two[1].1 - two[0].1 > STEP * 10).map(|two| two[1].1);
    let held: Vec<(f64, &Timed)> = set_off.map(|at| passes.iter().find(|pass| pass.began <= at && at < pass.began + pass.took).map_or((0.0, &passes[0]), |pass| (ms(pass.began + pass.took - at), pass))).collect();
    if !held.is_empty() {
        println!("  held up  {}", spread(held.iter().map(|(took, _)| *took).collect()));
        for (took, pass) in held.iter().filter(|(took, _)| *took > 8.0) {
            println!("    {took:.0} ms by {}", pass.tree.chars().take(260).collect::<String>());
        }
    }
    println!("  what the slowest one in 20 passes did");
    slowest(began, &passes);
    println!("  what came before the frames that took the longest to come");
    slowest(began, &gaps);
    by_seconds(began, &gaps, &sent, &shown, &passes, &others, &used.into_inner().unwrap());
    if let Some(stood) = standing {
        let slow = Duration::from_millis(8);
        let slow: Vec<&Timed> = passes.iter().filter(|pass| pass.took > slow).collect();
        super::cpu::stood_in("passes over 8 ms", &stood, |at| slow.iter().any(|pass| pass.began <= at && at <= pass.began + pass.took));
    }
    println!("  what the threads beside it did");
    spent(&others);
    beside(&gaps, &[passes, others].concat());
}

/// Frames as the first seconds go by, and what the thread that draws and
/// those beside it did meanwhile
fn by_seconds(began: Instant, gaps: &[Timed], sent: &[(u64, Instant)], shown: &[(Instant, u64, Duration)], passes: &[Timed], others: &[Timed], used: &[(Instant, (u64, u64), [usize; 2])]) {
    const PARTS: [(f64, f64); 4] = [(0.0, 3.0), (3.0, 10.0), (10.0, 20.0), (20.0, f64::MAX)];
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    for (from, to) in PARTS {
        let within = |at: Instant| (from..to).contains(&at.saturating_duration_since(began).as_secs_f64());
        let some = |all: &[Timed]| all.iter().filter(|pass| within(pass.began)).cloned().collect::<Vec<_>>();
        let gaps = some(gaps);
        if gaps.is_empty() {
            continue;
        }
        let mut frames = shown.iter().peekable();
        let mut late = Vec::new();
        for (seq, at) in sent {
            while frames.next_if(|(_, shown, _)| shown < seq).is_some() {}
            late.extend(frames.peek().filter(|_| within(*at)).map(|(on, ..)| ms(on.saturating_duration_since(*at))));
        }
        let now: Vec<_> = used.iter().filter(|(at, ..)| within(*at)).collect();
        let most = now.iter().fold((0, 0), |most, (_, now, _)| (most.0.max(now.0), most.1.max(now.1)));
        let [had, programs] = [0, 1].map(|what| now.last().map_or(0, |last| last.2[what]) - now.first().map_or(0, |first| first.2[what]));
        let to = if to == f64::MAX { "the end".into() } else { to.to_string() };
        println!("  seconds {from} to {to}: {} MB of the GPU and {} of the process at most, {had} images had, {programs} programs made", most.0 >> 20, most.1 >> 20);
        println!("    frames {}", spread(gaps.iter().map(|gap| ms(gap.took)).collect()));
        println!("    late   {}", spread(late));
        let passes = some(passes);
        println!("    passes {}", spread(passes.iter().map(|pass| ms(pass.took)).collect()));
        spent(&passes);
        println!("    beside it");
        spent(&some(others));
    }
}

/// What else was done for a millisecond or more as frames took over
/// `LONG` to come, more often than as any frame came
fn beside(gaps: &[Timed], passes: &[Timed]) {
    const LONG: Duration = Duration::from_micros(7500);
    let mut steps: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let long = gaps.iter().filter(|gap| gap.took > LONG).count();
    for gap in gaps {
        let at_once = passes.iter().filter(|pass| pass.began < gap.began + gap.took && pass.began + pass.took > gap.began);
        let did: std::collections::BTreeSet<&str> = at_once.flat_map(|pass| &pass.steps).filter(|(_, took)| took.as_millis() >= 1).map(|(name, _)| *name).collect();
        for name in did {
            let step = steps.entry(name).or_default();
            *step = (step.0 + usize::from(gap.took > LONG), step.1 + 1);
        }
    }
    let mut steps: Vec<_> = steps.into_iter().collect();
    steps.sort_by_key(|(_, (slow, _))| std::cmp::Reverse(*slow));
    println!("  what was drawn meanwhile, of {long} frames that took over {LONG:?} to come, and of all {}", gaps.len());
    for (name, (slow, all)) in steps.into_iter().take(12) {
        println!("    {slow:4} of {all:4}  {name}");
    }
}

/// What the slowest one in 20 of `passes` spent their time in, past what
/// steps within took, and the longest of each
pub(super) fn slowest(began: Instant, passes: &[Timed]) {
    let mut took: Vec<Duration> = passes.iter().map(|pass| pass.took).collect();
    took.sort();
    let slow = took.get(took.len() * 19 / 20).copied().unwrap_or_default();
    spent(&passes.iter().filter(|pass| pass.took >= slow).cloned().collect::<Vec<_>>());
    let mut worst: Vec<&Timed> = passes.iter().collect();
    worst.sort_by_key(|pass| std::cmp::Reverse(pass.took));
    for pass in worst.into_iter().take(6) {
        println!("    worst at {:5.2} s: {}", pass.began.saturating_duration_since(began).as_secs_f64(), pass.tree);
    }
}

/// What `passes` spent their time in, past what steps within took, and the
/// longest of each
pub(super) fn spent(passes: &[Timed]) {
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    let mut steps: BTreeMap<&str, (Duration, usize, Duration)> = BTreeMap::new();
    for pass in passes {
        for (name, took) in &pass.steps {
            let step = steps.entry(name).or_default();
            *step = (step.0 + *took, step.1 + 1, step.2.max(*took));
        }
    }
    let mut steps: Vec<_> = steps.into_iter().collect();
    steps.sort_by_key(|(_, (all, ..))| std::cmp::Reverse(*all));
    for (name, (all, count, longest)) in steps.into_iter().take(12) {
        println!("    {:7.1} ms in {count:4}, longest {:6.2}  {name}", ms(all), ms(longest));
    }
}

/// Seconds of the processor each thread's taken, by name
pub(super) fn threads() -> BTreeMap<String, f64> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Threading::*;
    let mut by = BTreeMap::new();
    let me = std::process::id();
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.unwrap();
    let mut entry = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut more = unsafe { Thread32First(all, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == me {
            if let Ok(thread) = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, entry.th32ThreadID) } {
                let mut times = [FILETIME::default(); 4];
                let [made, ended, kernel, user] = &mut times;
                let _ = unsafe { GetThreadTimes(thread, made, ended, kernel, user) };
                let name = unsafe { GetThreadDescription(thread) }.ok().and_then(|name| unsafe { name.to_string() }.ok()).unwrap_or_default();
                *by.entry(name).or_insert(0.0) += seconds(kernel) + seconds(user);
                let _ = unsafe { CloseHandle(thread) };
            }
        }
        more = unsafe { Thread32Next(all, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(all) };
    by
}

/// The busiest threads since `before`, in processors
pub(super) fn busiest(before: &BTreeMap<String, f64>, lasted: Duration) -> String {
    let mut by: Vec<(f64, String)> = threads().into_iter().map(|(name, took)| ((took - before.get(&name).unwrap_or(&0.0)) / lasted.as_secs_f64(), name)).filter(|(took, _)| *took >= 0.001).collect();
    by.sort_by(|a, b| b.0.total_cmp(&a.0));
    by.iter().take(7).map(|(took, name)| format!("{} {took:.3}", if name.is_empty() { "unnamed" } else { name })).collect::<Vec<_>>().join(", ")
}

/// `LIGMA_VISUAL_SPEED="photos" npm run test:renderer -- --steady`, or with
/// `LIGMA_VISUAL_OWN` as in `speed::waits`, for a recording of your own
#[test]
#[ignore = "only says how long things take"]
fn steady() {
    let only = std::env::var("LIGMA_VISUAL_SPEED").unwrap_or_default();
    let mut views: Vec<(String, Look)> = [("photos", 0.5), ("images", 0.5), ("dense", 0.2), ("interface", 0.5)]
        .into_iter()
        .filter(|(scene, _)| if only.is_empty() { *scene == "photos" } else { only.split_whitespace().any(|what| scene.contains(what)) })
        .map(|(scene, scale)| (format!("scenes/{scene}"), Look::new(0.0, 0.0, scale, (1600, 1000))))
        .collect();
    if let Ok(own) = std::env::var("LIGMA_VISUAL_OWN") {
        let parts: Vec<&str> = own.split('|').collect();
        let at = |index: usize| parts[index].parse::<f64>().unwrap();
        views = vec![(parts[0].to_string(), Look::new(at(1), at(2), at(3), (1600, 1000)))];
    }
    let lasts = |name: &str, or: f64| std::env::var(name).ok().and_then(|seconds| seconds.parse().ok()).unwrap_or(or);
    for (scene, look) in views {
        // Started with nothing of it drawn or had, as a file just opened
        open(&scene, true, |open| {
            let stage = open.start(look);
            moving("opening", stage, |at| moved(look, at), lasts("LIGMA_VISUAL_OPENING", 16.0));
            stage.rest(Till::Shown);
            moving("settled", stage, |at| moved(look, at), lasts("LIGMA_VISUAL_SETTLED", 16.0));
            let touring = lasts("LIGMA_VISUAL_TOUR", 0.0);
            if touring > 0.0 {
                stage.rest(Till::Shown);
                moving("tour", stage, |at| toured(look, at), touring);
            }
            stage.rest(Till::Still);
            let (by_thread, cpu, began) = (threads(), cpu_time(), Instant::now());
            PASSES.lock().unwrap().replace(Vec::new());
            std::thread::sleep(Duration::from_secs(4));
            let passes = PASSES.lock().unwrap().take().unwrap_or_default();
            println!("still: {:.3} processors, {} passes in {:.1} s", (cpu_time() - cpu) / began.elapsed().as_secs_f64(), passes.len(), began.elapsed().as_secs_f64());
            println!("  busiest: {}", busiest(&by_thread, began.elapsed()));
            slowest(began, &passes);
        });
    }
}

/// What `cold` and `sharp` open and from where, `LIGMA_VISUAL_OWN` as in
/// `speed::waits`, the renderer started already with `LIGMA_VISUAL_WARM`,
/// and beside something else that keeps the GPU busy with `LIGMA_VISUAL_LOADED`
fn opened_cold(test: impl FnOnce(&mut super::Open, Look)) {
    let own = std::env::var("LIGMA_VISUAL_OWN").unwrap_or("scenes/photos|0|0|0.1".into());
    let parts: Vec<&str> = own.split('|').collect();
    let at = |index: usize| parts[index].parse::<f64>().unwrap();
    let look = Look::new(at(1), at(2), at(3), (1600, 1000));
    // As many as the app decodes at once
    let _fetches = Set::to(&FETCHES, 8);
    open(parts[0], true, |open| {
        if std::env::var_os("LIGMA_VISUAL_WARM").is_some() {
            std::thread::sleep(Duration::from_secs(4));
        }
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            if std::env::var_os("LIGMA_VISUAL_LOADED").is_some() {
                scope.spawn(|| keep_gpu_busy(&stop, 2048, 0));
            }
            if let Some(every) = std::env::var("LIGMA_VISUAL_AWAKE").ok().and_then(|ms| ms.parse().ok()) {
                scope.spawn({ let stop = &stop; move || keep_gpu_busy(stop, 256, every) });
            }
            test(open, look);
            stop.store(true, Ordering::Relaxed);
        });
    });
}

/// A big page opened with the view on the move from its first frame, as by a
/// hand that doesn't wait: all of it, into a place, about it, out and on to
/// the next. Then the same once all of it's there, to hold the first seconds
/// against
#[test]
#[ignore = "only says how long things take"]
fn cold() {
    let lasts = std::env::var("LIGMA_VISUAL_OPENING").ok().and_then(|seconds| seconds.parse().ok()).unwrap_or(24.0);
    opened_cold(|open, look| {
        for what in ["cold", "loaded"] {
            let began = Instant::now();
            if what == "cold" {
                open.start(look);
            }
            let stage = &mut open.stage;
            println!("\n{what}: sent after {:.0} ms", began.elapsed().as_secs_f64() * 1000.0);
            let rests = std::env::var("LIGMA_VISUAL_RESTS").ok().and_then(|seconds| seconds.parse().ok());
            moving_from(what, stage, began, |at| rests.map_or_else(|| toured(look, at), |rests| rested(look, at, rests)), lasts);
            let stopped = Instant::now();
            stage.look(look);
            stage.rest(Till::Drawn);
            let drawn = stopped.elapsed();
            stage.rest(Till::Shown);
            println!("{what}: all drawn {:.0} ms after it stopped, and shown {:.0}", drawn.as_secs_f64() * 1000.0, stopped.elapsed().as_secs_f64() * 1000.0);
        }
    });
}

/// Stretches of `moved` as a hand makes them, from rest to rest: a pan, a
/// zoom in, a pan up close and a zoom out
const STRETCHES: [(&str, f64, f64); 4] = [("pan", 0.0, 1.0), ("zoom in", 1.0, 2.0), ("pan close", 2.0, 3.0), ("zoom out", 3.0, 3.499)];

/// The first second of each of `STRETCHES` begun after rests as long as
/// `LIGMA_VISUAL_RESTS` says, one after another, those of 0 without any, all
/// over the same places: what's let go of at rest is made again then
#[test]
#[ignore = "only says how long things take"]
fn setting_off() {
    let rests = std::env::var("LIGMA_VISUAL_RESTS").unwrap_or("0 1 5".into());
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    opened_cold(|open, look| {
        let start = toured(look, 0.65).unwrap().zoomed(0.25);
        open.start(start);
        let stage = &mut open.stage;
        // Once about it first, for its images
        for (count, rest) in std::iter::once("0").chain(rests.split_whitespace()).enumerate() {
            let rest: f64 = rest.parse().unwrap();
            stage.rest(Till::Shown);
            if count == 0 {
                std::thread::sleep(Duration::from_secs(2));
            }
            PASSES.lock().unwrap().replace(Vec::new());
            SHOWN.lock().unwrap().replace(Vec::new());
            // On the way there already, where it never rests
            for step in (1..80).rev().filter(|_| rest == 0.0) {
                let far = -1500.0 * STEP.as_secs_f64() * step as f64;
                stage.look(start.moved(0.4f64.cos() * far, 0.4f64.sin() * far));
                std::thread::sleep(STEP);
            }
            let mut stretches = Vec::new();
            for (kind, from, to) in STRETCHES {
                let stopped = Instant::now();
                // How long it takes till sharp, where it's not to set
                // off before
                let mut sharp = None;
                if rest >= 3.0 {
                    stage.rest(Till::Drawn);
                    sharp = Some(ms(stopped.elapsed()));
                }
                std::thread::sleep(Duration::from_secs_f64(rest).saturating_sub(stopped.elapsed()));
                let (gpu, asked) = (if rest > 0.0 { gpu_used() } else { 0 }, ASKED.load(Ordering::Relaxed));
                let began = Instant::now();
                println!("at|{rest}|{kind}|{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
                let (mut sent, mut next) = (Vec::new(), began);
                while (next - began).as_secs_f64() < to - from {
                    stage.look(moved(start, from + (next - began).as_secs_f64()).unwrap());
                    sent.push((stage.sent(), Instant::now()));
                    next += STEP;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
                stretches.push((kind, sent, sharp, gpu, gpu_used(), ASKED.load(Ordering::Relaxed) - asked));
            }
            stage.rest(Till::Shown);
            let passes = PASSES.lock().unwrap().take().unwrap_or_default();
            let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
            if count == 0 {
                continue;
            }
            println!("\nafter rests of {rest} s");
            for (kind, sent, sharp, before, after, asked) in stretches {
                let (began, ended) = (sent[0].1, sent[sent.len() - 1].1);
                let mut frames = shown.iter().peekable();
                let late: Vec<f64> = sent.iter().filter_map(|(seq, at)| {
                    while frames.next_if(|(_, shown, _)| shown < seq).is_some() {}
                    frames.peek().map(|(on, ..)| ms(on.saturating_duration_since(*at)))
                }).collect();
                // From one frame on screen to the next, the first from
                // when it set off
                let on: Vec<Instant> = std::iter::once(began).chain(shown.iter().map(|(on, ..)| *on).filter(|on| *on > began && *on <= ended)).collect();
                let gaps: Vec<f64> = on.windows(2).map(|two| ms(two[1] - two[0])).collect();
                let within: Vec<&Timed> = passes.iter().filter(|pass| pass.began < ended && pass.began + pass.took > began).collect();
                let held = within.iter().find(|pass| pass.thread == "native-render" && pass.began <= began).map_or(0.0, |pass| ms(pass.began + pass.took - began));
                println!("off|{rest}|{kind}|first {:.1}|held {held:.1}|sharp {:.0}|gpu {} to {} MB|programs {asked}|over 7.5 ms {}", late[0], sharp.unwrap_or(f64::NAN), before >> 20, after >> 20, gaps.iter().filter(|gap| **gap > 7.5).count());
                println!("  frames {}", spread(gaps.clone()));
                println!("  late   {}", spread(late));
                for on in ["GPU, frames", "GPU, tiles"] {
                    println!("gpu|{rest}|{kind}|{on}|{}", within.iter().filter(|pass| pass.thread == on).map(|pass| format!("{:.1}:{:.1}", ms(pass.began.saturating_duration_since(began)), ms(pass.took))).collect::<Vec<_>>().join(" "));
                }
                println!("raw|{rest}|{kind}|{}", gaps.iter().map(|gap| format!("{gap:.1}")).collect::<Vec<_>>().join(" "));
                let mut steps: BTreeMap<(&str, &str), (Duration, usize, Duration)> = BTreeMap::new();
                for pass in &within {
                    for (name, took) in &pass.steps {
                        let step = steps.entry((&pass.thread, name)).or_default();
                        *step = (step.0 + *took, step.1 + 1, step.2.max(*took));
                    }
                }
                for ((thread, name), (all, count, longest)) in steps.into_iter().filter(|(_, (all, ..))| all.as_micros() > 200) {
                    println!("step|{rest}|{kind}|{thread}|{name}|{:.2}|{count}|{:.2}", ms(all), ms(longest));
                }
                // What was at it as the longest frames took to come
                let mut longest: Vec<usize> = (0..gaps.len()).filter(|at| gaps[*at] > 7.5).collect();
                longest.sort_by(|one, other| gaps[*other].total_cmp(&gaps[*one]));
                for at in longest.into_iter().take(4) {
                    println!("  long frame at {:.0} ms of {:.1}", ms(on[at] - began), gaps[at]);
                    for pass in within.iter().filter(|pass| pass.began < on[at + 1] && pass.began + pass.took > on[at] && pass.took.as_micros() >= 1500) {
                        println!("      {:6.1} to {:6.1} {}: {}", ms(pass.began.saturating_duration_since(began)), ms((pass.began + pass.took).saturating_duration_since(began)), pass.thread, pass.tree.chars().take(300).collect::<String>());
                    }
                }
            }
        }
    });
}

/// Draws on a device of its own, `size` pixels wide with `every` milliseconds
/// between, as another app does
fn keep_gpu_busy(stop: &AtomicBool, size: i32, every: u64) {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let mut surface = gpu.own_surface(size, size, 1).unwrap();
    let mut paint = skia_safe::Paint::new(skia_safe::Color4f::new(1.0, 0.5, 0.0, 0.5), None);
    paint.set_image_filter(skia_safe::image_filters::blur((40.0, 40.0), None, None, None));
    while !stop.load(Ordering::Relaxed) {
        for _ in 0..4 {
            surface.canvas().draw_circle((size as f32 / 2.0, size as f32 / 2.0), size as f32 * 0.44, &paint);
        }
        let _ = gpu.context.flush_submit_and_sync_cpu();
        std::thread::sleep(Duration::from_millis(every));
    }
}

/// How long all in view takes to be sharp in a page just opened, the view
/// still, from far out and then up close: how many pixels of each frame are
/// off from those of the last
#[test]
#[ignore = "only says how long things take"]
fn sharp() {
    opened_cold(|open, look| {
        for look in [look, toured(look, 0.65).unwrap()] {
            open.stage.forget();
            let fixture = open.fixture.clone();
            let stage = open.tab();
            let mut frames = Vec::new();
            let mut began = Instant::now();
            stage.watch(
                |stage| {
                    began = Instant::now();
                    stage.send(&fixture.frames[0], |header| look.put(header));
                },
                |frame| {
                    frames.extend(frame.map(|(.., picture)| (Instant::now(), picture)));
                    false
                },
            );
            let last = frames.last().unwrap().1.clone();
            let off: Vec<(u128, f64)> = frames
                .iter()
                .map(|(at, picture)| {
                    let off = picture.rgba.chunks_exact(4).zip(last.rgba.chunks_exact(4)).filter(|(one, other)| one.iter().zip(*other).any(|(a, b)| a.abs_diff(*b) > super::picture::LINE)).count();
                    ((*at - began).as_millis(), off as f64 * 1000.0 / (last.width * last.height) as f64)
                })
                .collect();
            let from = |most: f64| off.iter().rposition(|(_, off)| *off > most).map_or(off[0].0, |at| off[at + 1].0);
            println!("\nsharp at {:.3}: something after {} ms, all but one in 100 pixels {}, in 1000 {}, all {}", look.scale, off[0].0, from(10.0), from(1.0), from(0.0));
            println!("  off of 1000 {}", off.iter().map(|(at, off)| format!("{at}:{off:.1}")).collect::<Vec<_>>().join(" "));
        }
    });
}

/// Every level of `image`'s pixels, as they are on the GPU
fn levels(gpu: &mut Gpu, image: &skia_safe::Image) -> Vec<Vec<u8>> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D12::*;
    let (texture, _) = skia_safe::gpu::images::get_backend_texture_from_image(image, true).unwrap();
    let _ = gpu.context.flush_and_submit();
    let info = texture.d3d_texture_resource_info().unwrap();
    let texture = info.resource.clone();
    unsafe {
        let desc = texture.GetDesc();
        let count = desc.MipLevels as usize;
        let mut places = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); count];
        let mut total = 0;
        gpu.device.GetCopyableFootprints(&desc, 0, count as u32, 0, Some(places.as_mut_ptr()), None, None, Some(&mut total));
        let buffer = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: total, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default() };
        let mut read: Option<ID3D12Resource> = None;
        gpu.device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut read).unwrap();
        let read = read.unwrap();
        let allocator: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        let state = info.resource_state;
        let moved = |from, to| list.ResourceBarrier(&[super::super::super::committed::transition(&texture, from, to)]);
        moved(state, D3D12_RESOURCE_STATE_COPY_SOURCE);
        for (index, place) in places.iter().enumerate() {
            let from = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&texture), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index as u32 } };
            let to = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&read), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *place } };
            list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        }
        moved(D3D12_RESOURCE_STATE_COPY_SOURCE, state);
        list.Close().unwrap();
        gpu.queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        let fence: ID3D12Fence = gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        gpu.queue.Signal(&fence, 1).unwrap();
        fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
        let mut at = std::ptr::null_mut();
        read.Map(0, None, Some(&mut at)).unwrap();
        places
            .iter()
            .map(|place| {
                let one = &place.Footprint;
                (0..one.Height).flat_map(|y| std::slice::from_raw_parts((at as *const u8).add(place.Offset as usize + (y * one.RowPitch) as usize), one.Width as usize * 4).to_vec()).collect()
            })
            .collect()
    }
}

/// Images copied to the GPU on the threads that had them are the same there
/// as Skia copies them, each smaller copy too
#[test]
fn images_are_copied_as_skia_does() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&gpu.device);
    let mut seed = 7u32;
    // Again at the end where those before were. The big ones take several
    // times what's copied at once, one with rows of an odd length
    for (width, height) in [(2600, 1900), (1237, 2311), (1, 1), (2, 1), (1, 7), (3, 3), (5, 1), (64, 64), (101, 37), (300, 2), (257, 640), (1023, 511), (128, 128), (64, 64), (100, 100)] {
        let pixels: Vec<u8> = (0..width * height)
            .flat_map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let [a, colors @ ..] = seed.to_be_bytes();
                let [r, g, b] = colors.map(|color| (color as u32 * a as u32 / 255) as u8);
                [r, g, b, a]
            })
            .collect();
        let info = skia_safe::ImageInfo::new((width, height), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&pixels), width as usize * 4).unwrap();
        let mut img = Img { image: image.with_default_mipmaps().unwrap_or(image), original: (width as u32, height as u32), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
        let image = img.image.clone();
        uploads.upload(&mut img);
        let ours = img.uploaded.take().expect("copied").wrap(&mut gpu.context).unwrap();
        let skias = super::super::upload(&mut gpu.context, image);
        assert_eq!(ours.has_mipmaps(), skias.has_mipmaps());
        let (ours, skias) = (levels(&mut gpu, &ours), levels(&mut gpu, &skias));
        assert_eq!(ours.len(), skias.len(), "{width}x{height}");
        for (level, (ours, skias)) in ours.iter().zip(&skias).enumerate() {
            assert!(ours == skias, "{width}x{height}'s level {level} isn't as Skia makes it");
        }
    }
}

/// Photos in perspective are the same at rest once made smaller on the GPU as
/// those decoded that small. They were crisp rather than smooth till had again
#[test]
fn in_perspective_the_same_made_smaller() {
    let test = "steady::in_perspective_the_same_made_smaller";
    let look = super::view("turned_things", "x2");
    open("scenes/turned_things", true, |open| {
        open.stage.forget();
        let shown = open.start(look).still();
        open.stage.forget();
        // As big as they're shown close up
        let stage = open.start(look.zoomed(look.scale * 4.0));
        stage.still();
        stage.look(look);
        stage.still();
        let had = super::super::stats().lock().unwrap().image_bytes >> 10;
        let left = stage.sleep() >> 10;
        println!("{test}: {left} KB of images at rest, of {had}");
        assert!(left < had, "{test}: no image was made smaller");
        stage.soil(look, &[[0.0, 0.0, look.size.0 as f64, look.size.1 as f64]]);
        check(test, &stage.still(), "drawn there from nothing", &shown, &super::near("turned_things"));
    });
}

/// One made smaller has every level the bigger one had from there on, and so
/// does one made smaller again. Without them, a photo zoomed out on and back
/// in was drawn crisp in perspective, where it's drawn from those, and stayed
/// so at rest
#[test]
fn made_smaller_with_its_levels() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let mut sheet = None;
    let mut kept = Vec::new();
    for (width, height) in [(1600, 1200), (1237, 611), (200, 200), (64, 3)] {
        let pixels: Vec<u8> = (0..width * height * 4).map(|at: i32| if at % 4 == 3 { 255 } else { (at.wrapping_mul(7919) >> 3) as u8 }).collect();
        let info = skia_safe::ImageInfo::new((width, height), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&pixels), width as usize * 4).unwrap();
        let image = super::super::upload(&mut gpu.context, image);
        let whole = levels(&mut gpu, &image);
        let mut img = Img { image, original: (width as u32, height as u32), area: None, opaque: true, stale: false, uploaded: None, known: None, cell: None };
        for down in [1, 3] {
            // Drawn from meanwhile, which leaves it in another state
            let mut surface = gpu.surface(64, 64, 1).unwrap();
            surface.canvas().draw_image(&img.image, (0, 0), None);
            img = super::super::halved(&mut gpu, &mut sheet, &img, if down == 1 { 1 } else { 2 }, false).unwrap();
            assert_eq!((img.image.width(), img.image.height()), ((width >> down).max(1), (height >> down).max(1)));
            assert!(levels(&mut gpu, &img.image) == whole[down..], "{width}x{height} made smaller {down} times hasn't its levels");
            kept.push(img.image.clone());
        }
    }
    // Still there once all that copied them is let go of
    let _ = gpu.context.flush_submit_and_sync_cpu();
    gpu.smaller.tidy(u64::MAX);
    assert!(kept.iter().all(|image| levels(&mut gpu, image).len() > 1));
}

/// One of `size` with what's in `rows` of RGBA, its rows coming in seven goes
fn interlaced((w, h): (usize, usize), rgba: &[u8]) -> Vec<u8> {
    let mut rows = Vec::new();
    for (x0, y0, dx, dy) in [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)] {
        for y in (y0..h).step_by(dy).filter(|_| x0 < w) {
            rows.push(0);
            (x0..w).step_by(dx).for_each(|x| rows.extend_from_slice(&rgba[(y * w + x) * 4..][..4]));
        }
    }
    let mut packed = vec![0x78, 1];
    let blocks = rows.chunks(65535).count();
    for (at, block) in rows.chunks(65535).enumerate() {
        packed.push((at + 1 == blocks) as u8);
        packed.extend((block.len() as u16).to_le_bytes());
        packed.extend((!(block.len() as u16)).to_le_bytes());
        packed.extend(block);
    }
    let (a, b) = rows.iter().fold((1u32, 0u32), |(a, b), &byte| ((a + byte as u32) % 65521, (b + a + byte as u32) % 65521));
    packed.extend((b << 16 | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let head = [&(w as u32).to_be_bytes()[..], &(h as u32).to_be_bytes(), &[8, 6, 0, 0, 1]].concat();
    for (name, data) in [(b"IHDR", &head[..]), (b"IDAT", &packed), (b"IEND", &[])] {
        let named = [&name[..], data].concat();
        let crc = named.iter().fold(!0u32, |crc, &byte| (0..8).fold(crc ^ byte as u32, |crc, _| if crc & 1 == 1 { crc >> 1 ^ 0xedb8_8320 } else { crc >> 1 }));
        png.extend((data.len() as u32).to_be_bytes());
        png.extend(&named);
        png.extend((!crc).to_be_bytes());
    }
    png
}

/// PNGs copied to the GPU as they're decoded are there to the byte as those
/// decoded whole first, their smaller copies too, whatever they hold and
/// however they're broken: every image of the scenes, and kinds of their own
#[test]
fn pngs_copied_by_rows() {
    use super::super::super::{run, uploads};
    use image::{DynamicImage, ImageEncoder};
    let test = "steady::pngs_copied_by_rows";
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let uploads = uploads::Uploads::default();
    uploads.start(&gpu.device);
    let _all = Set::to(&uploads::BY_ROWS_IN_TEST, 0);
    let mut check = |name: &str, bytes: &[u8]| -> [usize; 2] {
        let mut by_rows = [0; 2];
        for width in [1e6, 150.0] {
            let whole = run::ready_keeping(bytes, width, None, None, None);
            let rows = run::ready_keeping(bytes, width, None, None, Some(&uploads));
            let ((mut whole, all), (mut rows, all_too)) = match (whole, rows) {
                (Ok(whole), Ok(rows)) => (whole, rows),
                (Err(whole), Err(rows)) => {
                    assert_eq!(whole, rows, "{name}");
                    by_rows[1] += 1;
                    continue;
                }
                (whole, rows) => panic!("{name}: {:?} whole, {:?} by rows", whole.err(), rows.err()),
            };
            by_rows[rows.uploaded.is_none() as usize] += 1;
            assert_eq!((whole.original, whole.opaque, all, whole.image.dimensions()), (rows.original, rows.opaque, all_too, rows.image.dimensions()), "{name}");
            let [whole, rows] = [&mut whole, &mut rows].map(|img| {
                uploads.upload(img);
                img.uploaded.take().expect("copied").wrap(&mut gpu.context).unwrap()
            });
            assert_eq!(whole.image_info(), rows.image_info(), "{name}");
            let (whole, rows) = (levels(&mut gpu, &whole), levels(&mut gpu, &rows));
            assert!(whole == rows, "{test}: {name} at {width} isn't the same by rows");
        }
        by_rows
    };
    let mut seen = crate::native_renderer::fast::HashSet::default();
    let mut count = [0; 2];
    for scene in std::fs::read_dir(super::data().join("scenes")).unwrap() {
        let path = scene.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "zip") {
            continue;
        }
        let fixture = super::stage::Fixture::open(&path);
        for hash in fixture.hashes().filter(|hash| seen.insert((*hash).clone())) {
            let had = check(hash, fixture.image(hash).unwrap());
            (0..2).for_each(|at| count[at] += had[at]);
        }
    }
    println!("{test}: {} images, {} by rows and {} not", seen.len(), count[0], count[1]);
    assert!(count[0] > 0, "{test}: none were copied by rows");
    let noise = |w: u32, h: u32| {
        image::ImageBuffer::from_fn(w, h, |x, y| {
            let noise = |k: u32| (x.wrapping_mul(7919 + k) ^ y.wrapping_mul(104729 * (k + 1))).wrapping_mul(2654435761) as u16;
            image::Rgba([noise(1), noise(2), noise(3), [u16::MAX, 0, noise(4)][(x * 3 / w) as usize]])
        })
    };
    let written = |image: &DynamicImage| {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(vec![7; 300]).unwrap();
        encoder.write_image(image.as_bytes(), image.width(), image.height(), image.color().into()).unwrap();
        bytes
    };
    // Past what's copied at once
    for (w, h) in [(1801, 1203), (1800, 1204)] {
        let whole = DynamicImage::ImageRgba16(noise(w, h));
        for kind in [DynamicImage::from(whole.to_rgba8()), whole.to_rgb8().into()] {
            assert_eq!(check(&format!("{w}x{h} {:?}", kind.color()), &written(&kind))[0], 2);
        }
    }
    for (w, h) in [(1, 1), (1, 9), (9, 1), (301, 217), (302, 218)] {
        let whole = DynamicImage::ImageRgba16(noise(w, h));
        let kinds: [DynamicImage; 8] = [whole.to_rgba8().into(), whole.to_rgb8().into(), whole.to_luma8().into(), whole.to_luma_alpha8().into(), whole.to_rgb16().into(), whole.to_luma16().into(), whole.to_luma_alpha16().into(), whole.clone()];
        for kind in kinds {
            let name = format!("{w}x{h} {:?}", kind.color());
            let had = check(&name, &written(&kind));
            assert!(had[0] == 2 || matches!(kind, DynamicImage::ImageLuma16(_) | DynamicImage::ImageLumaA16(_)), "{test}: {name} wasn't copied by rows");
        }
        for depth in [png::BitDepth::Four, png::BitDepth::Eight] {
            for clear in [false, true] {
                let mut bytes = Vec::new();
                let mut encoder = png::Encoder::new(&mut bytes, w, h);
                encoder.set_color(png::ColorType::Indexed);
                encoder.set_depth(depth);
                encoder.set_palette((0..48).map(|at| at * 5).collect::<Vec<u8>>());
                if clear {
                    encoder.set_trns((0..16).map(|at| at * 17).collect::<Vec<u8>>());
                }
                let four = depth == png::BitDepth::Four;
                let row = if four { w.div_ceil(2) } else { w } as usize;
                let indices: Vec<u8> = (0..row * h as usize).map(|at| (at * 7 / 3) as u8 & if four { 0xff } else { 0xf }).collect();
                encoder.write_header().unwrap().write_image_data(&indices).unwrap();
                assert_eq!(check(&format!("{w}x{h} of a palette, {depth:?} {clear}"), &bytes)[0], 2, "{test}: one of a palette wasn't copied by rows");
            }
        }
        let had = check(&format!("{w}x{h} interlaced"), &interlaced((w as usize, h as usize), &whole.to_rgba8()));
        assert_eq!(had, [0, 2], "{test}: one interlaced was copied by rows");
    }
    let good = written(&DynamicImage::ImageRgba16(noise(701, 450)).to_rgba8().into());
    for part in 1..12 {
        check(&format!("cut short at {part} of 12"), &good[..good.len() * part / 12]);
        let mut bytes = good.clone();
        bytes[good.len() * part / 12] ^= 0x55;
        check(&format!("wrong at {part} of 12"), &bytes);
    }
    for left in 1..40 {
        check(&format!("{left} bytes short"), &good[..good.len() - left]);
        let mut bytes = good.clone();
        bytes[good.len() - left] ^= 0x55;
        check(&format!("wrong {left} bytes from the end"), &bytes);
    }
}

/// An image's pixels are in ordinary memory no longer than till the GPU has
/// them, though the render thread's still to take it in
#[test]
fn pixels_go_once_copied() {
    struct Pixels(Vec<u8>, #[allow(dead_code)] std::sync::Arc<()>);
    impl AsRef<[u8]> for Pixels {
        fn as_ref(&self) -> &[u8] {
            &self.0
        }
    }
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&gpu.device);
    let info = skia_safe::ImageInfo::new((640, 480), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let held = std::sync::Arc::new(());
    let pixels = skia_safe::Data::new_with_owner(Pixels(vec![200; 640 * 480 * 4], held.clone()));
    let image = skia_safe::images::raster_from_data(&info, pixels, 640 * 4).unwrap();
    let mut img = Img { image, original: (640, 480), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
    uploads.upload(&mut img);
    assert_eq!(std::sync::Arc::strong_count(&held), 1, "the pixels are still held");
    assert_eq!((img.image.width(), img.image.height()), (640, 480));
    let image = img.uploaded.take().expect("copied").wrap(&mut gpu.context).unwrap();
    assert_eq!(image.image_info(), &info);
    let levels = levels(&mut gpu, &image);
    assert!(levels.iter().flatten().all(|&channel| channel == 200), "drawn otherwise than its pixels");
}

/// Images kept small, of which a page has hundreds, don't each take a page of
/// the GPU's memory
#[test]
fn small_images_share_memory() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&gpu.device);
    let info = skia_safe::ImageInfo::new((64, 64), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let mut kept = Vec::new();
    let mut before = 0;
    // The first few have what's made once made
    for count in 0..410u32 {
        if count == 10 {
            let _ = gpu.context.flush_submit_and_sync_cpu();
            before = gpu.used();
        }
        let pixels = count.to_le_bytes().repeat(64 * 64);
        let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&pixels), 64 * 4).unwrap();
        let mut img = Img { image: image.with_default_mipmaps().unwrap_or(image), original: (64, 64), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
        uploads.upload(&mut img);
        kept.push(img.uploaded.take().expect("copied").wrap(&mut gpu.context).unwrap());
    }
    let _ = gpu.context.flush_submit_and_sync_cpu();
    // What tests before let go of can still be going back
    let took_up = gpu.used().saturating_sub(before) >> 10;
    assert!(took_up < 400 * 40, "400 images of 22 KiB with their mipmaps take {took_up} KiB");
    // And it's given back
    drop(kept);
    let _ = gpu.context.flush_submit_and_sync_cpu();
    gpu.context.free_gpu_resources();
    super::super::super::committed::trim();
    let left = gpu.used().saturating_sub(before) >> 10;
    assert!(left < 5 << 10, "{left} KiB left once the images are gone");
}

/// Images are all copied through the same buffer, as making one for each
/// took as long as copying it
#[test]
fn images_share_a_buffer() {
    let device = Device::open().unwrap().device;
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&device);
    for (width, height) in [(64, 64), (2600, 1900), (300, 200), (1024, 1024), (8, 3000)] {
        let info = skia_safe::ImageInfo::new((width, height), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&vec![7; (width * height * 4) as usize]), width as usize * 4).unwrap();
        let mut img = Img { image, original: (width as u32, height as u32), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
        uploads.upload(&mut img);
        assert!(img.uploaded.is_some(), "{width}x{height} wasn't copied");
    }
    assert_eq!(uploads.buffers_made(), 1, "buffers made to copy 5 images");
}

/// The driver takes no more of the process's memory for images that come on
/// many threads, with rests between, than for those of one: each that ever
/// made what copies them kept 5 MB of its own
#[test]
fn threads_share_what_copies() {
    let device = Device::open().unwrap().device;
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&device);
    let (go, wait): (Vec<_>, Vec<_>) = (0..8).map(|_| std::sync::mpsc::channel::<()>()).unzip();
    let (done, came) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        for wait in wait {
            let (done, uploads) = (done.clone(), &uploads);
            scope.spawn(move || {
                for () in wait {
                    let info = skia_safe::ImageInfo::new((300, 200), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
                    let image = skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&[7; 300 * 200 * 4]), 300 * 4).unwrap();
                    let mut img = Img { image, original: (300, 200), area: None, opaque: false, stale: false, uploaded: None, known: None, cell: None };
                    uploads.upload(&mut img);
                    done.send(img.uploaded.is_some()).unwrap();
                }
            });
        }
        let mut before = 0;
        for turn in 0..16 {
            go[turn % 8].send(()).unwrap();
            assert!(came.recv().unwrap(), "an image wasn't copied");
            uploads.rest();
            assert!(uploads.at_rest());
            if turn == 0 {
                before = super::heap::drivers();
            }
        }
        drop(go);
        let grown = super::heap::drivers().saturating_sub(before) >> 10;
        println!("threads_share_what_copies: the driver took {grown} KB more for 15 more on 8 threads");
        assert!(grown < 6 << 10, "the driver took {grown} KB more for images on other threads");
    });
}

/// What effects wait to read goes before the photos that wait to be copied,
/// and as the renderer stops, those waiting learn it won't be done
#[test]
fn copies_wait_their_turn() {
    let device = Device::open().unwrap().device;
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&device);
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ask = |read, what| {
        let order = order.clone();
        uploads.in_turn(read, move || order.lock().unwrap().push(what))
    };
    let held = || {
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let (begun, begins) = std::sync::mpsc::channel();
        uploads.in_turn(false, move || {
            let _ = begun.send(());
            let _ = gate.recv();
        });
        begins.recv().unwrap();
        open
    };
    let open = held();
    let asked = [ask(false, "one"), ask(false, "another"), ask(true, "read")];
    drop(open);
    asked.iter().for_each(|asked| asked.recv().unwrap());
    assert_eq!(*order.lock().unwrap(), ["read", "one", "another"]);
    let open = held();
    let asked = [ask(false, "late"), ask(true, "read late")];
    std::thread::scope(|scope| {
        let stopped = scope.spawn(|| uploads.stop());
        while uploads.started() {
            std::thread::yield_now();
        }
        drop(open);
        stopped.join().unwrap();
    });
    assert!(asked.iter().all(|asked| asked.recv().is_err()), "done after it's stopped");
    assert!(ask(false, "after").recv().is_err());
    assert_eq!(order.lock().unwrap().len(), 3);
}

/// What effects run on is read by their thread as it was drawn, though the
/// render thread's let go of it and drawn more since
#[test]
fn whats_drawn_is_read_elsewhere() {
    let mut gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let uploads = super::super::super::uploads::Uploads::default();
    uploads.start(&gpu.device);
    let mut drawn = Vec::new();
    for (step, (width, height)) in [(1, 1), (300, 200), (300, 200), (77, 512), (1500, 900)].into_iter().enumerate() {
        let mut surface = gpu.own_surface(width, height, 1).unwrap();
        surface.canvas().clear(skia_safe::Color4f::new(0.2 * step as f32, 0.0, 1.0, 1.0));
        surface.canvas().draw_circle((width as f32 / 3.0, height as f32 / 2.0), height as f32 / 3.0, &skia_safe::Paint::new(skia_safe::Color4f::new(1.0, 0.5, 0.0, 0.5), None));
        let info = skia_safe::ImageInfo::new((width, height), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        assert!(surface.read_pixels(&info, &mut pixels, width as usize * 4, (0, 0)));
        drawn.push((gpu.hand_over(surface).unwrap(), pixels));
    }
    std::thread::spawn(move || {
        for (index, (drawn, pixels)) in drawn.into_iter().enumerate() {
            assert!(uploads.read(drawn).unwrap() == pixels, "the one drawn {index} from the first isn't read as it was drawn");
        }
    })
    .join()
    .unwrap();
}

/// How long Vello takes to start, beside `LIGMA_VISUAL_BUSY` threads that
/// keep the processor busy
#[test]
#[ignore = "only says how long things take"]
fn starting() {
    let busy = std::env::var("LIGMA_VISUAL_BUSY").ok().and_then(|threads| threads.parse().ok()).unwrap_or(0);
    let gpu = Gpu::new(&Device::open().unwrap(), 64, 64).unwrap();
    let stop = AtomicBool::new(false);
    let took: Vec<f64> = std::thread::scope(|scope| {
        for _ in 0..busy {
            scope.spawn(|| while !stop.load(Ordering::Relaxed) { std::hint::spin_loop() });
        }
        let took = (0..8).map(|_| {
            let began = Instant::now();
            super::super::super::vello::start(&gpu.device, gpu.adapters.vello.clone(), None).recv().unwrap().unwrap();
            began.elapsed().as_secs_f64() * 1000.0
        }).collect();
        stop.store(true, Ordering::Relaxed);
        took
    });
    println!("Vello started beside {busy} busy threads: {}", spread(took));
}

/// None of the images a file has as it opens is copied to the GPU by the
/// render thread, which draws nothing meanwhile
#[test]
fn images_come_without_the_render_thread() {
    let before = UPLOADED_HERE.load(Ordering::Relaxed);
    open("scenes/photos", true, |open| {
        open.stage.forget();
        open.start(Look::new(0.0, 0.0, 0.5, (1100, 900))).still();
    });
    assert_eq!(UPLOADED_HERE.load(Ordering::Relaxed), before, "images the render thread copied to the GPU itself");
}

/// While the view moves the render thread goes on taking in frames and
/// images as the GPU draws tiles, rather than waiting for it
#[test]
fn tiles_arent_waited_for() {
    if super::software() {
        return;
    }
    open("scenes/dense", true, |open| {
        open.stage.forget();
        let start = Look::new(0.0, 0.0, 0.2, (1100, 900));
        let stage = open.start(start);
        stage.rest(Till::Shown);
        let counts = || [&TILES_DRAWN[0], &WAITED_FOR_TILES].map(|count| count.load(Ordering::Relaxed));
        let before = counts();
        for step in 0..400 {
            stage.look(moved(start, step as f64 * 0.005).unwrap());
            std::thread::sleep(STEP);
        }
        let [drawn, waited] = [0, 1].map(|at| counts()[at] - before[at]);
        assert!(drawn >= 4, "only {drawn} tiles drawn as the view moved");
        assert_eq!(waited, 0, "times the render thread waited for the GPU to draw tiles, of {drawn} drawn");
    });
}

/// Of tiles in which images come sharper, only where those are is drawn
/// again, however far apart, and comes out as drawing all of it does
#[test]
fn only_what_changed_is_drawn_again() {
    if super::software() {
        return;
    }
    let test = "steady::only_what_changed_is_drawn_again";
    for scene in ["photos", "interface", "blurs"] {
        let look = super::scenes::first(scene).on_pixels();
        open(&format!("scenes/{scene}"), true, |open| {
            let stage = open.start(look);
            let shown = stage.still();
            let counts = || DRAWN_AGAIN.each_ref().map(|count| count.load(Ordering::Relaxed));
            let before = counts();
            let (w, h) = (look.size.0 as f64, look.size.1 as f64);
            stage.sharpen(look, &[[40.0, 40.0, 30.0, 30.0], [w - 70.0, h - 70.0, 30.0, 30.0]]);
            let again = stage.still();
            let [tiles, pixels] = [0, 1].map(|at| counts()[at] - before[at]);
            let whole = tiles * (TILE * TILE) as usize;
            println!("{test}: {scene}: {tiles} tiles drawn again, {pixels} pixels of their {whole}");
            assert!(tiles > 0, "{test}: {scene}: nothing drawn again");
            assert!(pixels * 10 < whole, "{test}: {scene}: {pixels} pixels of tiles drawn again, of the {whole} in them");
            check(test, &again, "before", &shown, &near(scene));
        });
    }
}

/// What's in perspective is the same to the pixel wherever in the atlas it's
/// drawn and however much of it is: as each photo came those of others were
/// drawn again with it, and a view at rest was another each time
#[test]
fn in_perspective_the_same_anywhere() {
    let test = "steady::in_perspective_the_same_anywhere";
    let look = super::view("turned_things", "half");
    open("scenes/turned_things", true, |open| {
        let stage = open.start(look);
        let shown = stage.still();
        let (w, h) = (look.size.0 as f64, look.size.1 as f64);
        for (from, place) in [(0, [0.0, 0.0, w, h]), (101, [0.0, 0.0, w, h]), (0, [30.0, 25.0, 270.0, 17.0]), (333, [170.0, 300.0, 20.0, 18.0])] {
            let _elsewhere = Set::to(&SHELF_FROM, from);
            let before = SKIA_DREW.load(Ordering::Relaxed);
            stage.sharpen(look, &[place]);
            let again = stage.still();
            assert!(SKIA_DREW.load(Ordering::Relaxed) > before, "{test}: nothing drawn again at {place:?}");
            let off = again.rgba.chunks_exact(4).zip(shown.rgba.chunks_exact(4)).filter(|(a, b)| a != b).count();
            println!("{test}: {off} pixels off drawn {from} further on, of {place:?}");
            check(test, &again, "before", &shown, &Allow { most: 0, some: 0, line: 0 });
        }
    });
}

/// Images drawn coarser as there was no room for them are drawn as they're
/// to be once there is, though little of their tiles changed since: only
/// that was drawn again, and the rest stayed as it was
#[test]
fn sharp_again_with_room() {
    if super::software() {
        return;
    }
    let test = "steady::sharp_again_with_room";
    let look = super::scenes::first("photos").on_pixels();
    open("scenes/photos", true, |open| {
        ATLAS_IN_TEST[1].store(0, Ordering::Relaxed);
        let whole = open.start(look).still();
        let took = ATLAS_IN_TEST[1].load(Ordering::Relaxed);
        let room = Set::to(&ATLAS_IN_TEST[0], took / 2);
        let stage = open.start(look);
        let (w, h) = (look.size.0 as f64, look.size.1 as f64);
        // One in each tile
        let corner = |at: f64| [(at, at), (w - at - 20.0, at), (at, h - at - 20.0), (w - at - 20.0, h - at - 20.0)].map(|(x, y)| [x, y, 20.0, 20.0]);
        let same = Allow { most: 16, some: 1000, line: 8 };
        let apart = |shown: &super::picture::Picture| shown.apart(&whole, super::picture::LINE);
        let coarse = stage.still();
        println!("{test}: without room {}", apart(&coarse));
        assert!(!apart(&coarse).within(&same), "{test}: as sharp without room, so nothing's tested");
        let before = DRAWN_AGAIN.each_ref().map(|count| count.load(Ordering::Relaxed));
        stage.sharpen(look, &corner(40.0));
        println!("{test}: a part drawn again {}", apart(&stage.still()));
        let [tiles, pixels] = [0, 1].map(|at| DRAWN_AGAIN[at].load(Ordering::Relaxed) - before[at]);
        assert!(tiles > 0 && pixels * 4 < tiles * (TILE * TILE) as usize, "{test}: {pixels} pixels of {tiles} tiles drawn again without room, where more is no better");
        drop(room);
        // Each finds there's room for a level finer, for the one after it
        for at in [70.0, 100.0, 130.0] {
            stage.sharpen(look, &corner(at));
            println!("{test}: with room {}", apart(&stage.still()));
        }
        check(test, &stage.still(), "all of it drawn with room", &whole, &same);
    });
}

/// Moves right after others, after a rest that Vello's memory is let go of
/// in, and after one all that's only kept in case is: how late each step is
/// on screen, how long till all of it's sharp, and what's done meanwhile.
/// `LIGMA_VISUAL_WOKEN` is which of `small`, `far`, `zoom` and `into`, with
/// `LIGMA_VISUAL_OWN` as in `speed::waits`
#[test]
#[ignore = "only says how long things take"]
fn woken() {
    const STEPS: usize = 20;
    let which = std::env::var("LIGMA_VISUAL_WOKEN").unwrap_or("small".into());
    // Pixels, how much closer, and in how many steps
    let (by, closer, steps) = match which.as_str() {
        "small" => (80.0, 1.0, 30),
        "far" => (1400.0, 1.0, 80),
        "zoom" => (0.0, 2.5f64, 60),
        "into" => (0.0, 20.0, 80),
        _ => panic!("no such move: {which}"),
    };
    let rounds = std::env::var("LIGMA_VISUAL_ROUNDS").ok().and_then(|rounds| rounds.parse().ok()).unwrap_or(6);
    const RESTS: [(&str, f64); 3] = [("no rest", 0.0), ("3.7 s", 3.7), ("long", 11.0)];
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    let median = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        all.get(all.len() / 2).copied().unwrap_or(f64::NAN)
    };
    // Without them most of what's decoded again here isn't in the app
    SMALLS.lock().unwrap().replace(Default::default());
    opened_cold(|open, look| {
        let stage = open.start(look);
        stage.rest(Till::Still);
        let mut found: Vec<Vec<(Vec<f64>, [f64; 11])>> = vec![Vec::new(); RESTS.len()];
        let mut did: Vec<Vec<Timed>> = vec![Vec::new(); RESTS.len()];
        // There and back in turn, so what's beside is as often the same
        for round in 0..rounds {
            let order = if round % 2 == 0 { [0, 1, 2] } else { [2, 1, 0] };
            for rest in order {
                // On from where the lead up to it ends
                let at = |step: f64| {
                    let part = step / steps as f64;
                    look.moved(by * part, by * part * 0.4).zoomed(look.scale * closer.powf(part))
                };
                const LEAD: usize = 40;
                stage.look(at(-(LEAD as f64)));
                stage.rest(Till::Still);
                let mut next = Instant::now();
                let mut go = |stage: &mut Stage, step: f64| {
                    next = (next + STEP).max(Instant::now());
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                    stage.look(at(step));
                    (stage.sent(), Instant::now())
                };
                for step in 0..LEAD {
                    go(stage, step as f64 - LEAD as f64);
                }
                if RESTS[rest].1 > 0.0 {
                    stage.rest(Till::Still);
                    std::thread::sleep(Duration::from_secs_f64(RESTS[rest].1));
                    if rest == 2 {
                        // What's done 30 s after the last frame
                        stage.sleep();
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
                let (held, card) = (private_bytes(), gpu_used());
                let before = [stage.images.asked.load(Ordering::Relaxed), WAITS_FOR_GPU.load(Ordering::Relaxed), ASKED.load(Ordering::Relaxed) as usize, TILES_DRAWN[0].load(Ordering::Relaxed) + TILES_DRAWN[1].load(Ordering::Relaxed), UPLOADED_HERE.load(Ordering::Relaxed)];
                PASSES.lock().unwrap().replace(Vec::new());
                SHOWN.lock().unwrap().replace(Vec::new());
                COARSE_SHOWN.lock().unwrap().replace(Vec::new());
                DECODED.lock().unwrap().replace(Vec::new());
                let (began, cpu) = (Instant::now(), cpu_time());
                let sent: Vec<(u64, Instant)> = (1..=steps).map(|step| go(stage, step as f64)).collect();
                let ended = Instant::now();
                stage.rest(Till::Drawn);
                let drawn = ended.elapsed();
                stage.rest(Till::Shown);
                let sharp = ended.elapsed();
                let cpu = cpu_time() - cpu;
                let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
                let passes = PASSES.lock().unwrap().take().unwrap_or_default();
                let decoded = DECODED.lock().unwrap().take().unwrap_or_default();
                let took = |only: &dyn Fn(usize) -> bool| {
                    let of: Vec<f64> = (0..decoded.len()).filter(|&at| only(at)).map(|at| ms(decoded[at].3)).collect();
                    format!("{} in {:.0} ms", of.len(), of.iter().sum::<f64>())
                };
                let again = |at: usize| decoded[at + 1..].iter().any(|later| later.0 == decoded[at].0);
                println!("  images decoded {}, bigger again within the move {}, 512 or less {}, past it {}, whole {}", took(&|_| true), took(&again), took(&|at| decoded[at].1 <= 512), took(&|at| decoded[at].1 > 512), took(&|at| decoded[at].1 == decoded[at].2));
                // How much coarser than the view what's shown was, for how
                // long: each frame's is on screen till the next
                let coarse = COARSE_SHOWN.lock().unwrap().take().unwrap_or_default();
                let blurry: f64 = coarse.windows(2).map(|two| two[0].1 * ms(two[1].0 - two[0].0)).sum();
                let clear = coarse.iter().rev().find(|(_, part, ..)| *part > 0.01).map_or(0.0, |(at, ..)| ms(at.saturating_duration_since(ended)));
                let after = [stage.images.asked.load(Ordering::Relaxed), WAITS_FOR_GPU.load(Ordering::Relaxed), ASKED.load(Ordering::Relaxed) as usize, TILES_DRAWN[0].load(Ordering::Relaxed) + TILES_DRAWN[1].load(Ordering::Relaxed), UPLOADED_HERE.load(Ordering::Relaxed)];
                let mut frames = shown.iter().peekable();
                let late: Vec<f64> = sent
                    .iter()
                    .map(|(seq, at)| {
                        while frames.next_if(|(_, shown, _)| shown < seq).is_some() {}
                        frames.peek().map_or(f64::NAN, |(on, ..)| ms(on.saturating_duration_since(*at)))
                    })
                    .collect();
                let counts: Vec<f64> = after.iter().zip(before).map(|(after, before)| (after - before) as f64).collect();
                let one = [ms(drawn), ms(sharp), cpu * 1000.0, counts[0], counts[1], counts[2], counts[3], counts[4], late.iter().copied().fold(0.0, f64::max), blurry, clear];
                println!("woken {which} {}: first {:.1} most {:.1}, {} frames, drawn {:.0} sharp {:.0} ms after the move's {:.0}, {:.0} ms cpu, coarse {:.0}, last {:.0}, at rest {} MB, GPU {}", RESTS[rest].0, late[0], one[8], shown.len(), one[0], one[1], ms(ended - began), one[2], one[9], one[10], held >> 20, card >> 20);
                // What ended last, from when the move did
                let since = |at: Instant| if at > ended { ms(at - ended) } else { -ms(ended - at) };
                let mut last: Vec<&Timed> = passes.iter().filter(|pass| pass.thread != "native-present" && ms(pass.took) > 1.0 && since(pass.began + pass.took) > 0.0).collect();
                last.sort_by_key(|pass| std::cmp::Reverse(pass.began + pass.took));
                for pass in last.iter().take(14) {
                    println!("    till {:.0} from {:.0} {}: {}", since(pass.began + pass.took), since(pass.began), pass.thread, pass.tree.chars().take(150).collect::<String>());
                }
                println!("    decoded {}", decoded.iter().map(|one| format!("{}/{} {:.0}", one.1, one.2, ms(one.3))).collect::<Vec<_>>().join(", "));
                found[rest].push((late, one));
                did[rest].extend(passes);
                stage.rest(Till::Still);
            }
        }
        for (rest, (name, _)) in RESTS.iter().enumerate() {
            let of = &found[rest];
            let steps: Vec<String> = (0..STEPS.min(steps)).map(|step| format!("{:.1}", median(of.iter().map(|(late, _)| late[step]).collect()))).collect();
            println!("{which}, {name}: each step late by {} ms", steps.join(" "));
            let whats = ["drawn after ms", "sharp after ms", "ms of the processor", "images asked for", "waits for the GPU", "programs", "tiles drawn", "uploaded here", "most late", "ms a halving too coarse", "last coarse after ms"];
            println!("  {}", whats.iter().enumerate().map(|(at, what)| format!("{what} {:.0}", median(of.iter().map(|(_, one)| one[at]).collect()))).collect::<Vec<_>>().join(", "));
            let mut by: BTreeMap<String, Vec<Timed>> = BTreeMap::new();
            for pass in std::mem::take(&mut did[rest]) {
                by.entry(pass.thread.clone()).or_default().push(pass);
            }
            for (thread, passes) in by {
                println!("  {thread}, {} passes a move, {:.1} ms:", passes.len() / rounds, passes.iter().map(|pass| ms(pass.took)).sum::<f64>() / rounds as f64);
                spent(&passes);
                let mut worst: Vec<&Timed> = passes.iter().collect();
                worst.sort_by_key(|pass| std::cmp::Reverse(pass.took));
                for pass in worst.into_iter().take(3) {
                    println!("    worst {}", pass.tree.chars().take(420).collect::<String>());
                }
            }
        }
    });
}
