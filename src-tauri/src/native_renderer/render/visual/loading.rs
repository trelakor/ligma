//! How even frames are as the view pans and zooms while a file's still
//! loading, from the first moment something's shown till all of it's in and
//! for a while after, by what was coming in then and what held up each late
//! frame. Not a test that fails, as each computer takes its own time:
//! `LIGMA_VISUAL_OWN="path"` for a recording of a page of your own, and
//! `LIGMA_VISUAL_RECORDED="path"` for the frames the app was sent as it
//! opened it, saved with `LIGMA_NATIVE_RECORD`. `LIGMA_VISUAL_BUSY` threads,
//! or 4, are kept busy meanwhile, as Figma's page does with its own loading.
//! With `LIGMA_VISUAL_PAN` it's one long pan, that much of the page a second

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::super::present::{CHANGES_SHOWN, COARSE_SHOWN, MISSING_SHOWN, SHOWN};
use super::super::super::shader_cache::ASKED;
use super::super::super::span::{Timed, PASSES};
use super::stage::{header, Stage, Till, FETCHES, PACE};
use super::steady::{moved, private_bytes, spread};
use super::touring::both;
use super::{gpu_times, open, Fixture, Look};

const STEP: Duration = Duration::from_millis(5);
/// Longer than this from one frame to the next is one missed, at 200 a second
const LATE: Duration = Duration::from_micros(7500);
/// With nothing more come in for as long, all of it's in
const QUIET: Duration = Duration::from_millis(1500);
/// How long it goes on for past that
const AFTER: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(90);
const OPENED: Duration = Duration::from_secs(10);

/// The frames of a recorded opening, and how long after the first each came,
/// up to where none did for `OPENED`
fn recorded() -> Vec<(Duration, Vec<u8>)> {
    let path = std::env::var_os("LIGMA_VISUAL_RECORDED").expect("LIGMA_VISUAL_RECORDED");
    let all = std::fs::read(path).unwrap();
    let mut left = &all[..];
    let mut frames = Vec::new();
    while let Some((length, rest)) = left.split_first_chunk::<4>() {
        let (body, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
        frames.push((header(body)["at"].as_f64().unwrap(), body.to_vec()));
        left = rest;
    }
    let first = frames[0].0;
    let mut frames: Vec<_> = frames.into_iter().map(|(at, body)| (Duration::from_secs_f64((at - first).max(0.0) / 1000.0), body)).collect();
    if let Some(end) = frames.windows(2).position(|two| two[1].0 > two[0].0 + OPENED) {
        frames.truncate(end + 1);
    }
    frames
}

/// What came in, and when it was last seen to
struct Coming {
    images: Vec<(Instant, usize)>,
    programs: Vec<(Instant, usize)>,
    /// Bytes of the GPU and of the process
    holds: Vec<(Instant, u64, u64)>,
}

impl Coming {
    fn look(&mut self, stage: &super::stage::Images) {
        let now = Instant::now();
        for (seen, count) in [(&mut self.images, stage.asked.load(Ordering::Relaxed)), (&mut self.programs, ASKED.load(Ordering::Relaxed) as usize)] {
            if seen.last().is_none_or(|(_, last)| *last != count) {
                seen.push((now, count));
            }
        }
    }
}

/// Out by a pan, a zoom in and another pan, and back the same way, so all
/// it comes past is asked for in the first round
fn here(start: Look, at: f64) -> Look {
    static PAN: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    if let Some(fast) = PAN.get_or_init(|| std::env::var("LIGMA_VISUAL_PAN").ok().map(|fast| fast.parse().unwrap())) {
        const ROUND: f64 = 6000.0;
        let turned = at * fast / ROUND;
        return start.moved(ROUND * turned.sin(), ROUND * (1.0 - turned.cos()));
    }
    const OUT: f64 = 3.49;
    let at = at % (OUT * 2.0);
    moved(start, at.min(OUT * 2.0 - at)).unwrap()
}

fn effects_run(passes: &[Timed]) -> Option<Instant> {
    passes.iter().filter(|pass| pass.thread == "native-effects").map(|pass| pass.began + pass.took).max()
}

#[test]
#[ignore = "only says how long things take"]
fn loading() {
    let number = |name: &str, or: u64| std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(or);
    let stamped = std::env::var_os("LIGMA_VISUAL_STAMPS").is_some();
    // As many as the app decodes at once
    FETCHES.store(8, Ordering::Relaxed);
    PACE.store(number("LIGMA_VISUAL_PACE", 25), Ordering::Relaxed);
    let bodies = recorded();
    let ox = |name: &str| header(&bodies[0].1)[name].as_f64().unwrap();
    let look = Look { dpr: ox("dpr"), ..Look::new(-ox("ox") / ox("scale"), -ox("oy") / ox("scale"), ox("scale"), (2560, 1300)) };
    let busy = number("LIGMA_VISUAL_BUSY", 4) as usize;
    if stamped {
        gpu_times::hook(&super::super::super::present::Device::open().expect("a GPU").device, 64);
    }
    if std::env::var_os("LIGMA_VISUAL_CALLS").is_some() {
        super::calls::in_steps();
    }
    let own = std::env::var("LIGMA_VISUAL_OWN").expect("LIGMA_VISUAL_OWN");
    open(own.split('|').next().unwrap(), true, |open| {
        std::thread::sleep(Duration::from_secs(4));
        let still = std::env::var_os("LIGMA_VISUAL_STILL").is_some();
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..busy {
                scope.spawn(|| while !stop.load(Ordering::Relaxed) { std::hint::spin_loop() });
            }
            load(open.tab(), &bodies, look, still);
            stop.store(true, Ordering::Relaxed);
        });
    });
}

/// How long the renderer takes to start, and to show a page that's sent as
/// soon as it has, and what it holds once that's at rest
#[test]
#[ignore = "only says how long things take"]
fn starting() {
    let frame = Stage::ready(&recorded()[0].1);
    let own = std::env::var("LIGMA_VISUAL_OWN").expect("LIGMA_VISUAL_OWN");
    let fixture = Fixture::open(std::path::Path::new(&format!("{own}.zip")));
    let header = &frame.0.header;
    let look = Look { dpr: header.dpr, ..Look::new(-header.ox / header.scale, -header.oy / header.scale, header.scale, (2560, 1300)) };
    let began = Instant::now();
    let mut stage = Stage::open(&fixture, true, None);
    let started = began.elapsed();
    SHOWN.lock().unwrap().replace(Vec::new());
    stage.send_ready(frame, look);
    let first = loop {
        if let Some((on, ..)) = SHOWN.lock().unwrap().as_ref().unwrap().first() {
            break *on - began;
        }
        assert!(began.elapsed() < LONGEST, "nothing shown");
        std::thread::sleep(Duration::from_millis(1));
    };
    stage.rest(Till::Drawn);
    let drawn = began.elapsed();
    std::thread::sleep(Duration::from_secs(8));
    let ms = |took: Duration| took.as_secs_f64() * 1e3;
    println!("starting: started in {:.0} ms, first shown at {:.0}, all drawn at {:.0}, then {} MB of the GPU and {} of the process at rest", ms(started), ms(first), ms(drawn), both()[0] >> 20, private_bytes() >> 20);
}

fn load(stage: &mut Stage, bodies: &[(Duration, Vec<u8>)], look: Look, still: bool) {
    let mut ready: std::collections::VecDeque<_> = bodies.iter().map(|(at, body)| (*at, Stage::ready(body))).collect();
    PASSES.lock().unwrap().replace(Vec::new());
    SHOWN.lock().unwrap().replace(Vec::new());
    CHANGES_SHOWN.lock().unwrap().replace(Vec::new());
    COARSE_SHOWN.lock().unwrap().replace(Vec::new());
    gpu_times::timed(true);
    let (images, stop) = (stage.images.clone(), AtomicBool::new(false));
    let coming = Mutex::new(Coming { images: Vec::new(), programs: Vec::new(), holds: Vec::new() });
    let (mut sent, mut whole, mut changed, mut stamps) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let began = Instant::now();
    let mut last_sent = began;
    let (mut moves_from, mut all_in): (Option<Instant>, Option<Instant>) = (None, None);
    let drawn = std::thread::scope(|scope| {
        let watching = scope.spawn(|| {
            let (mut stamps, mut looks) = (Vec::new(), 0u32);
            while !stop.load(Ordering::Relaxed) {
                coming.lock().unwrap().look(&images);
                stamps.extend(gpu_times::timed(false));
                if looks % 16 == 0 {
                    let now = (Instant::now(), both()[0], private_bytes());
                    coming.lock().unwrap().holds.push(now);
                }
                looks += 1;
                std::thread::sleep(Duration::from_millis(3));
            }
            stamps
        });
        let mut next = began;
        loop {
            // Where the hand is by now
            let here = match moves_from {
                Some(from) if !still => Some(here(look, (next - from).as_secs_f64())),
                _ => None,
            };
            if ready.front().is_some_and(|(at, _)| next - began >= *at) {
                let (_, frame) = ready.pop_front().unwrap();
                let is_whole = frame.0.header.mode == 0;
                stage.send_ready(frame, here.unwrap_or(look));
                last_sent = Instant::now();
                if is_whole {
                    whole.push((stage.sent(), Instant::now()));
                } else {
                    changed.push((stage.sent(), Instant::now()));
                }
            } else if let Some(here) = here {
                stage.look(here);
            }
            if here.is_some() {
                sent.push((stage.sent(), Instant::now()));
            }
            if moves_from.is_none() && SHOWN.lock().unwrap().as_ref().is_some_and(|shown| !shown.is_empty()) {
                moves_from = Some(next + STEP);
            }
            if still && ready.is_empty() {
                break;
            }
            let quiet = || {
                let coming = coming.lock().unwrap();
                let last = coming.images.last().unwrap().0.max(coming.programs.last().unwrap().0).max(last_sent);
                last.max(effects_run(PASSES.lock().unwrap().as_ref().unwrap()).unwrap_or(last))
            };
            if all_in.is_none() && ready.is_empty() && (next - began).as_millis() % 50 < 5 {
                all_in = Some(quiet()).filter(|last| last.elapsed() > QUIET);
            }
            assert!(began.elapsed() < LONGEST, "it was never all in");
            if all_in.is_some_and(|at| at.elapsed() > AFTER) {
                break;
            }
            next += STEP;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        let stopped = Instant::now();
        stage.look(look);
        stage.rest(Till::Drawn);
        let drawn = stopped.elapsed();
        stop.store(true, Ordering::Relaxed);
        stamps = watching.join().unwrap();
        drawn
    });
    stamps.extend(gpu_times::timed(true));
    let passes = PASSES.lock().unwrap().take().unwrap_or_default();
    let shown = SHOWN.lock().unwrap().take().unwrap_or_default();
    let changes = CHANGES_SHOWN.lock().unwrap().take().unwrap_or_default();
    let looked = COARSE_SHOWN.lock().unwrap().take().unwrap_or_default();
    let coming = coming.into_inner().unwrap();
    let s = |at: Instant| at.saturating_duration_since(began).as_secs_f64();
    let first = shown.first().map(|(on, ..)| *on).expect("something shown");
    let second = whole.get(1).map_or(first, |(_, at)| *at);
    let second_shown = whole.get(1).and_then(|(seq, _)| changes.iter().find(|(_, changes, _)| changes >= seq)).map_or(second, |(at, ..)| *at);
    let before = all_in.unwrap_or_else(Instant::now);
    let images_in = coming.images.iter().map(|(at, _)| *at).filter(|at| *at <= before).max().unwrap_or(second_shown).max(second_shown);
    let all_in = all_in.unwrap_or(images_in).max(images_in);
    println!("loading: first shown at {:.2} s, the second scene sent at {:.2} and shown at {:.2}, the last image at {:.2}, all in at {:.2}, drawn {:.0} ms after it stopped", s(first), s(second), s(second_shown), s(images_in), s(all_in), drawn.as_secs_f64() * 1e3);
    println!("  {} images, {} programs, {} MB of the GPU and {} of the process before", coming.images.last().unwrap().1 - coming.images[0].1, coming.programs.last().unwrap().1 - coming.programs[0].1, coming.holds[0].1 >> 20, coming.holds[0].2 >> 20);
    let each: Vec<String> = (0..s(all_in) as u64 + 5).map(|second| {
        let to = began + Duration::from_secs(second + 1);
        let count = |to: Instant| coming.images.iter().rev().find(|(at, _)| *at <= to).map_or(0, |(_, count)| *count);
        (count(to) - count(to - Duration::from_secs(1))).to_string()
    }).collect();
    println!("  images asked for each second: {}", each.join(" "));
    say_slow(&passes, began, all_in);
    let shown_after = |(seq, at): &(u64, Instant)| changes.iter().find(|(_, changes, _)| changes >= seq).map(|(on, ..)| on.saturating_duration_since(*at).as_secs_f64() * 1e3);
    println!("  each change shown after {}", spread(changed.iter().filter_map(shown_after).collect()));
    if still {
        // Drawing tiles till there's nothing more to for half a second
        let drew = passes.iter().filter(|pass| pass.thread == "native-render" && pass.took.as_millis() >= 2 && pass.began > second_shown);
        let sharp = drew.fold(second_shown, |till, pass| if pass.began.saturating_duration_since(till).as_millis() < 500 { till.max(pass.began + pass.took) } else { till });
        println!("still: all that's in view in and sharp at {:.2} s", s(sharp));
        return;
    }
    let phases = [("the first scene there", first.min(second), second), ("the second scene", second, second_shown), ("images coming", second_shown, images_in), ("changes and effects", images_in, all_in), ("after", all_in, all_in + AFTER)];
    let ms = |took: Duration| took.as_secs_f64() * 1e3;
    // Only while the hand moves
    let moves = |at: Instant| {
        let next = sent.partition_point(|(_, sent)| *sent <= at);
        next > 0 && sent.get(next).is_some_and(|(_, sent)| *sent - at < STEP * 3) && at - sent[next - 1].1 < STEP * 3
    };
    let on: Vec<Instant> = shown.iter().map(|(on, ..)| *on).collect();
    let gaps: Vec<(Instant, Instant)> = on.windows(2).map(|two| (two[0], two[1])).filter(|(from, _)| moves(*from)).collect();
    let mut frames = shown.iter().peekable();
    let late: Vec<(Instant, Duration)> = sent.iter().filter_map(|(seq, at)| {
        while frames.next_if(|(_, shown, _)| shown < seq).is_some() {}
        frames.peek().map(|(on, ..)| (*at, on.saturating_duration_since(*at)))
    }).collect();
    let mut causes: BTreeMap<String, (usize, Duration, Duration)> = BTreeMap::new();
    for (what, from, to) in phases {
        let within = |at: Instant| from <= at && at < to;
        let these: Vec<_> = gaps.iter().filter(|(from, _)| within(*from)).collect();
        let long: Vec<_> = these.iter().filter(|(from, to)| *to - *from > LATE).collect();
        let holds = |of: fn(&(Instant, u64, u64)) -> u64| coming.holds.iter().filter(|(at, ..)| within(*at)).map(of).max().unwrap_or(0) >> 20;
        println!("phase|{what}|{:.2}|{:.2}|frames {}|over 7.5 ms {}|longest {:.1}|behind {}|{} MB of the GPU and {} of the process at most", s(from), s(to), these.len(), long.len(), these.iter().map(|(from, to)| ms(*to - *from)).fold(0.0, f64::max), spread(late.iter().filter(|(at, _)| within(*at)).map(|(_, took)| ms(*took)).collect()), holds(|(_, gpu, _)| *gpu), holds(|(.., process)| *process));
        // Of the view as shown, each frame till the next: how much had
        // nothing, and how much coarser than it the rest was
        let seen: Vec<_> = looked.windows(2).filter(|two| within(two[0].0)).map(|two| (two[0], ms(two[1].0 - two[0].0))).collect();
        let time = seen.iter().map(|(_, took)| took).sum::<f64>().max(1.0);
        let mean = |of: fn(&(Instant, f64, f64)) -> f64| seen.iter().map(|(look, took)| of(look) * took).sum::<f64>() / time * 100.0;
        let bare = |look: &(Instant, f64, f64)| look.2 > 0.005;
        let runs: Vec<f64> = seen.chunk_by(|a, b| bare(&a.0) == bare(&b.0)).filter(|run| bare(&run[0].0)).map(|run| run.iter().map(|(_, took)| took).sum()).collect();
        println!("seen|{what}|{:.0} ms|with nothing somewhere {:.0} ms in {} spells, the longest {:.0}|nothing {:.2} %|coarser {:.2} %", time, runs.iter().sum::<f64>(), runs.len(), runs.iter().copied().fold(0.0, f64::max), mean(|look| look.2), mean(|look| look.1));
        let mut worst: Vec<_> = long.iter().map(|gap| (gap.1 - gap.0, gap.0)).collect();
        worst.sort_by_key(|(took, _)| std::cmp::Reverse(*took));
        for (at, gap) in long.iter().enumerate() {
            let (cause, all) = held_by(gap.0, gap.1, &passes, &stamps);
            let row = causes.entry(format!("{what}|{cause}")).or_default();
            *row = (row.0 + 1, row.1 + (gap.1 - gap.0 - STEP), row.2.max(gap.1 - gap.0));
            if worst.iter().take(4).any(|(_, from)| *from == gap.0) {
                println!("  {} of {}: {:.1} ms at {:.3} s: {cause}", at + 1, long.len(), ms(gap.1 - gap.0), s(gap.0));
                all.iter().for_each(|line| println!("      {line}"));
            }
        }
    }
    let mut causes: Vec<_> = causes.into_iter().collect();
    causes.sort_by_key(|(_, (_, lost, _))| std::cmp::Reverse(*lost));
    for (what, (count, lost, longest)) in causes {
        println!("cause|{what}|{count} frames|{:.0} ms lost|longest {:.1}", ms(lost), ms(longest));
    }
}

/// The passes over `SLOW` of the thread that draws, from `began` till `till`:
/// when, how long, how long the thread ran in it, and its longest steps. Then
/// by the step that was the longest
fn say_slow(passes: &[Timed], began: Instant, till: Instant) {
    const SLOW: Duration = Duration::from_millis(8);
    let ms = |took: Duration| took.as_secs_f64() * 1e3;
    let drew: Vec<_> = passes.iter().filter(|pass| pass.thread == "native-render" && pass.began >= began && pass.began < till && pass.took.as_micros() >= 500).collect();
    // Cycles go at one rate however fast the processor runs, had whole by the
    // passes that waited for nothing
    let mut rates: Vec<f64> = drew.iter().map(|pass| pass.cycles.iter().sum::<u64>() as f64 / ms(pass.took)).collect();
    rates.sort_by(f64::total_cmp);
    let rate = rates.get(rates.len() * 9 / 10).copied().unwrap_or(1.0);
    let ran = |cycles: u64| cycles as f64 / rate;
    let took: Vec<f64> = drew.iter().map(|pass| ms(pass.took)).collect();
    let over = |least: f64| took.iter().filter(|took| **took > least).count();
    println!("slow|{} passes, {:.0} ms in all, {}|over 8 ms {}, over 16 ms {}, over 33 ms {}", took.len(), took.iter().sum::<f64>(), spread(took.clone()), over(8.0), over(16.0), over(33.0));
    let mut by: BTreeMap<&str, (usize, f64, f64, f64, f64)> = BTreeMap::new();
    for pass in drew.iter().filter(|pass| pass.took > SLOW) {
        let mut sums: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
        for ((name, took), cycles) in pass.steps.iter().zip(&pass.cycles) {
            let sum = sums.entry(name).or_default();
            *sum = (sum.0 + ms(*took), sum.1 + ran(*cycles));
        }
        let mut sums: Vec<_> = sums.into_iter().collect();
        sums.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        let (longest, (step, step_ran)) = sums[0];
        let row = by.entry(longest).or_default();
        *row = (row.0 + 1, row.1 + ms(pass.took), row.2 + step, row.3 + step_ran, row.4.max(ms(pass.took)));
        println!("slow|{:.3} s|{:.1} ms, ran {:.1}|{}", (pass.began - began).as_secs_f64(), ms(pass.took), ran(pass.cycles.iter().sum()), sums.iter().take(5).filter(|(_, (took, _))| *took >= 0.7).map(|(name, (took, ran))| format!("{name} {took:.1} ({ran:.1})")).collect::<Vec<_>>().join(", "));
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
    for (what, (count, all, step, ran, most)) in by {
        println!("slow by|{what}|{count} passes|{all:.0} ms|{step:.0} of it in that, {ran:.0} run|longest {most:.1}");
    }
}

/// What a frame that was long to come waited for: the step most of it went by
/// in on the thread that shows them, and if that's the GPU, whose work it was
/// at most. And all that was at it meanwhile
fn held_by(from: Instant, to: Instant, passes: &[Timed], stamps: &[(Instant, Instant, String)]) -> (String, Vec<String>) {
    let ms = |took: Duration| took.as_secs_f64() * 1e3;
    let at = |when: Instant| if when >= from { ms(when - from) } else { -ms(from - when) };
    let within = |began: Instant, ended: Instant| ended.min(to).saturating_duration_since(began.max(from));
    // A pass of that thread is from one frame presented to the next
    let own = passes.iter().filter(|pass| pass.thread == "native-present").max_by_key(|pass| within(pass.began, pass.began + pass.took));
    let step = own.and_then(|pass| pass.steps.iter().max_by_key(|(_, took)| *took)).map_or("nothing timed", |(name, _)| name);
    let mut by: BTreeMap<&str, Duration> = BTreeMap::new();
    for (began, ended, what) in stamps {
        *by.entry(what).or_default() += within(*began, *ended);
    }
    let gpu = by.iter().max_by_key(|(_, took)| **took).filter(|(_, took)| took.as_micros() > 1500);
    let whose = gpu.map_or("none of it ours".into(), |(what, _)| what.to_string());
    let cause = if step == "room in the swap chain" && !stamps.is_empty() { format!("{step}, the GPU at {whose}") } else { step.to_string() };
    let mut all: Vec<(Instant, String)> = own.map(|pass| (pass.began, format!("shows them, {:.1} ms: {}", ms(pass.took), pass.steps.iter().filter(|(_, took)| took.as_micros() > 500).map(|(name, took)| format!("{name} {:.1}", ms(*took))).collect::<Vec<_>>().join(", ")))).into_iter().collect();
    all.extend(passes.iter().filter(|pass| pass.thread != "native-present" && within(pass.began, pass.began + pass.took).as_micros() >= 1000).map(|pass| (pass.began, format!("{:.1} to {:.1} {}: {}", at(pass.began), at(pass.began + pass.took), pass.thread, pass.tree.chars().take(260).collect::<String>()))));
    all.extend(stamps.iter().filter(|(began, ended, _)| within(*began, *ended).as_micros() >= 300).map(|(began, ended, what)| (*began, format!("{:.1} to {:.1} on the GPU: {what}", at(*began), at(*ended)))));
    all.sort_by_key(|(at, _)| *at);
    all.truncate(40);
    (cause, all.into_iter().map(|(_, line)| line).collect())
}

/// How long what's shown is coarser than the view, out of date or missing as
/// it zooms out, stays, and zooms back in, each `LIGMA_VISUAL_AT` seconds into
/// the opening in one of its own
#[test]
#[ignore = "only says how long things take"]
fn zoomed() {
    FETCHES.store(super::super::super::run::FETCHES, Ordering::Relaxed);
    PACE.store(std::env::var("LIGMA_VISUAL_PACE").ok().and_then(|pace| pace.parse().ok()).unwrap_or(0), Ordering::Relaxed);
    let bodies = recorded();
    let first = header(&bodies[0].1);
    let ox = |name: &str| first[name].as_f64().unwrap();
    let look = Look::new(-ox("ox") / ox("scale"), -ox("oy") / ox("scale"), ox("scale"), (1920, 1080));
    let own = std::env::var("LIGMA_VISUAL_OWN").expect("LIGMA_VISUAL_OWN");
    let ats: Vec<f64> = std::env::var("LIGMA_VISUAL_AT").unwrap_or("2 4 6".into()).split(' ').map(|at| at.parse().unwrap()).collect();
    let out: f64 = std::env::var("LIGMA_VISUAL_OUT").ok().and_then(|out| out.parse().ok()).unwrap_or(16.0);
    for at in ats {
        open(own.split('|').next().unwrap(), true, |open| {
            let stage = open.tab();
            std::thread::sleep(Duration::from_millis(1500));
            let mut ready: std::collections::VecDeque<_> = bodies.iter().map(|(at, body)| (*at, Stage::ready(body))).collect();
            // Out in 0.4 s, there for 0.6, back in 0.4, in 4 times in 0.3 and
            // there for 0.6
            let phases = [("out", 0.4, 1.0 / out), ("there", 0.6, 1.0 / out), ("back", 0.4, 1.0), ("in", 0.3, 4.0), ("there", 0.6, 4.0)];
            let zoom = |since: f64| {
                let (mut from, mut was) = (0.0, 1.0f64);
                for (_, takes, to) in phases {
                    if since < from + takes {
                        return Some(was * (to / was).powf((since - from) / takes));
                    }
                    (from, was) = (from + takes, to);
                }
                None
            };
            let began = Instant::now();
            let mut next = began;
            let center = (look.x + 960.0 / look.scale, look.y + 540.0 / look.scale);
            let mut watching = false;
            loop {
                let since = (next - began).as_secs_f64() - at;
                let here = match since >= 0.0 {
                    true => match zoom(since) {
                        Some(by) => Look { x: center.0 - 960.0 / look.scale / by, y: center.1 - 540.0 / look.scale / by, scale: look.scale * by, ..look }.on_pixels(),
                        None => break,
                    },
                    false => look,
                };
                if since >= 0.0 && !watching {
                    watching = true;
                    SHOWN.lock().unwrap().replace(Vec::new());
                    COARSE_SHOWN.lock().unwrap().replace(Vec::new());
                    MISSING_SHOWN.lock().unwrap().replace(Vec::new());
                }
                if ready.front().is_some_and(|(at, _)| next - began >= *at) {
                    stage.send_ready(ready.pop_front().unwrap().1, here);
                } else if since >= 0.0 {
                    stage.look(here);
                }
                next += STEP;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
            SHOWN.lock().unwrap().take();
            let coarse: Vec<_> = COARSE_SHOWN.lock().unwrap().take().unwrap_or_default().into_iter().map(|(at, coarse, _)| (at, coarse)).collect();
            let missing = MISSING_SHOWN.lock().unwrap().take().unwrap_or_default();
            let mut from = began + Duration::from_secs_f64(at);
            for (what, takes, _) in phases {
                let to = from + Duration::from_secs_f64(takes);
                // Each frame's on screen till the next
                let sum = |values: Vec<(Instant, f64)>| {
                    let of: Vec<_> = values.windows(2).filter(|two| two[0].0 >= from && two[0].0 < to).map(|two| (two[0].1, (two[1].0 - two[0].0).as_secs_f64() * 1e3)).collect();
                    let last = values.iter().rev().find(|(at, value)| *at >= from && *at < to && *value > 0.01).map_or(0.0, |(at, _)| (*at - from).as_secs_f64() * 1e3);
                    format!("{:.0} ms, most {:.2}, last {last:.0}", of.iter().map(|(value, took)| value * took).sum::<f64>(), of.iter().map(|one| one.0).fold(0.0, f64::max))
                };
                let frames: Vec<_> = coarse.iter().filter(|one| one.0 >= from && one.0 < to).collect();
                let longest = frames.windows(2).map(|two| (two[1].0 - two[0].0).as_secs_f64() * 1e3).fold(0.0, f64::max);
                println!("zoomed|{at}|{what}|coarse {}|missing {}|old {}|{} frames, longest {longest:.1}", sum(coarse.clone()), sum(missing.iter().map(|one| (one.0, one.1)).collect()), sum(missing.iter().map(|one| (one.0, one.2)).collect()), frames.len());
                from = to;
            }
        });
    }
}
