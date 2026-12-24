//! How even frames are as the view pans and zooms, a step every 5 ms, both
//! while a file opens, its images still coming, and once it's all there. Not
//! a test that fails, as each computer takes its own time:
//! `npm run test:renderer -- --steady` runs it

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::super::super::present::SHOWN;
use super::super::super::span::{Timed, PASSES};
use super::memory::gpu_used;
use super::stage::{Stage, Till};
use super::{open, Look, RAN_OUT};

const STEP: Duration = Duration::from_millis(5);
/// A pan, a zoom in, a pan, a zoom back out and a rest take this long
const ROUND: f64 = 4.0;

/// Where the view is `at` seconds on, or None while it rests
fn moved(start: Look, at: f64) -> Option<Look> {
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

/// Half, most of 20, of 100, and the longest
fn spread(mut all: Vec<f64>) -> String {
    all.sort_by(f64::total_cmp);
    let at = |part: f64| all.get(((all.len().max(1) - 1) as f64 * part).ceil() as usize).copied().unwrap_or(0.0);
    format!("p50 {:5.2}  p95 {:6.2}  p99 {:6.2}  worst {:6.2} ms of {}", at(0.5), at(0.95), at(0.99), at(1.0), all.len())
}

fn seconds(time: &windows::Win32::Foundation::FILETIME) -> f64 {
    (((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64) as f64 / 1e7
}

fn cpu_time() -> f64 {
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

fn moving(what: &str, stage: &mut Stage, start: Look, lasts: f64) {
    let since = |stage: &Stage| (stage.images.asked.load(Ordering::Relaxed), RAN_OUT.load(Ordering::Relaxed));
    let before = since(stage);
    PASSES.lock().unwrap().replace(Vec::new());
    SHOWN.lock().unwrap().replace(Vec::new());
    let (stop, most) = (AtomicBool::new(false), AtomicU64::new(0));
    let (mut sent, by_thread, cpu, began) = (Vec::new(), threads(), cpu_time(), Instant::now());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                most.fetch_max(gpu_used(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let mut next = began;
        while began.elapsed().as_secs_f64() < lasts {
            if let Some(look) = moved(start, (next - began).as_secs_f64()) {
                stage.look(look);
                sent.push((stage.sent(), Instant::now()));
            }
            next += STEP;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        stop.store(true, Ordering::Relaxed);
    });
    let cpu = (cpu_time() - cpu) / began.elapsed().as_secs_f64();
    let busiest = busiest(&by_thread, began.elapsed());
    let (gaps, passes): (Vec<Timed>, Vec<Timed>) = PASSES.lock().unwrap().take().unwrap_or_default().into_iter().partition(|pass| pass.shows);
    // Those as the view rested waited for it to move again
    let gaps: Vec<Timed> = gaps.into_iter().filter(|gap| moves(&sent, gap.began)).collect();
    let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
    let after = since(stage);
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    println!("{what}: {} steps, {} images had, {} MB of the GPU at most, {:.2} processors, {} drawn twice for room", sent.len(), after.0 - before.0, most.load(Ordering::Relaxed) >> 20, cpu, after.1 - before.1);
    println!("  busiest: {busiest}");
    // Between frames while the view moves, and how long each step took to
    // be on screen, or one after it
    println!("  frames   {}", spread(gaps.iter().map(|gap| ms(gap.took)).collect()));
    let mut frames = shown.iter().peekable();
    let mut late = Vec::new();
    for (seq, at) in &sent {
        while frames.next_if(|(_, shown, _)| shown < seq).is_some() {}
        late.extend(frames.peek().map(|(on, ..)| ms(on.saturating_duration_since(*at))));
    }
    println!("  late     {}", spread(late));
    println!("  drawing  {}", spread(shown.iter().map(|(.., took)| ms(*took)).collect()));
    println!("  passes   {}", spread(passes.iter().map(|pass| ms(pass.took)).collect()));
    println!("  what the slowest one in 20 passes did");
    slowest(began, &passes);
    println!("  what came before the frames that took the longest to come");
    slowest(began, &gaps);
}

/// What the slowest one in 20 of `passes` spent their time in, past what
/// steps within took, and the longest of each
fn slowest(began: Instant, passes: &[Timed]) {
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    let mut took: Vec<Duration> = passes.iter().map(|pass| pass.took).collect();
    took.sort();
    let slow = took.get(took.len() * 19 / 20).copied().unwrap_or_default();
    let mut steps: BTreeMap<&str, (Duration, usize, Duration)> = BTreeMap::new();
    for pass in passes.iter().filter(|pass| pass.took >= slow) {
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
    let mut worst: Vec<&Timed> = passes.iter().collect();
    worst.sort_by_key(|pass| std::cmp::Reverse(pass.took));
    for pass in worst.into_iter().take(6) {
        println!("    worst at {:5.2} s: {}", pass.began.saturating_duration_since(began).as_secs_f64(), pass.tree);
    }
}

/// Seconds of the processor each thread's taken, by name
fn threads() -> BTreeMap<String, f64> {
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
fn busiest(before: &BTreeMap<String, f64>, lasted: Duration) -> String {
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
            moving("opening", stage, look, lasts("LIGMA_VISUAL_OPENING", 16.0));
            stage.rest(Till::Shown);
            moving("settled", stage, look, lasts("LIGMA_VISUAL_SETTLED", 16.0));
            stage.rest(Till::Still);
            let (by_thread, cpu, began) = (threads(), cpu_time(), Instant::now());
            PASSES.lock().unwrap().replace(Vec::new());
            std::thread::sleep(Duration::from_secs(4));
            let passes = PASSES.lock().unwrap().take().unwrap_or_default();
            println!("still: {:.3} processors, {} passes in {:.1} s", (cpu_time() - cpu) / began.elapsed().as_secs_f64(), passes.len(), began.elapsed().as_secs_f64());
            println!("  busiest: {}", busiest(&by_thread, began.elapsed()));
        });
    }
}
