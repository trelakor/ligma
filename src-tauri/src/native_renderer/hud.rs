//! Settings' Show stats: frames and GPU memory of whichever renderer draws
//! Figma's canvas, Ligma's or Figma's own, kept for each, so after switching
//! the one used before shows beside the one in use. A panel in the Figma
//! tab draws them (stats_panel.js), and times Figma's own frames there

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

use super::gpu_memory::GpuMemory;
use super::stats;

/// Frames in the frame graph
const FRAMES: usize = 200;
/// Memory samples, one a tick: the last minute
const SAMPLES: usize = 240;
/// How often everything is handed to the panel, memory sampled with it
const TICK: Duration = Duration::from_millis(250);
/// How often frames Ligma's renderer presented since are, for the panel's
/// graphs to move with them, as often as the panel's drawn. Each is a
/// script run on the page's main thread, which Figma's frames need
const FRAME_TICK: Duration = Duration::from_millis(33);
/// Gaps between frames longer than this are the view at rest, left out of
/// the frame rate
const IDLE_MS: f32 = 250.0;

const PANEL_JS: &str = include_str!("stats_panel.js");

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    /// How long each frame took to make, in ms: Figma's part, from the
    /// input it answers or the start of the page's frame to handing it over,
    /// and the renderer's, from then till it's on screen. Waiting for input
    /// isn't in it, so input that comes late doesn't make frames look slow.
    /// Then since the frame before, for the frame rate, or none after rest
    frames: VecDeque<(f32, f32, Option<f32>)>,
    #[serde(skip)]
    last: Option<Instant>,
    /// The renderer and the page, in MB. Figma's renderer is in its page,
    /// so it's what the page takes above what it took while Ligma's
    /// renderer drew, or below 0 before it ever did
    memory: VecDeque<(f32, f32)>,
    /// Ligma's renderer's draw times and counts
    numbers: Option<Value>,
    /// Frames ever recorded
    #[serde(skip)]
    total: u64,
}

impl Record {
    fn frame(&mut self, made: (f32, f32, Option<f32>)) {
        self.total += 1;
        self.frames.push_back(made);
        if self.frames.len() > FRAMES {
            self.frames.pop_front();
        }
    }
}

/// Ligma's renderer, then Figma's
static RECORDS: Mutex<[Option<Record>; 2]> = Mutex::new([None, None]);
/// A frame was added to them, or Show stats changed
static CHANGED: Condvar = Condvar::new();
static RUNNING: AtomicBool = AtomicBool::new(false);

/// A frame of Figma's Ligma's renderer presented, and how long Figma and
/// the renderer took to make it, in ms. `waiting` where it was already
/// waiting when the one before was presented, so the time between is a
/// stutter however long, not the view at rest
pub fn presented(figma: f32, ligma: f32, waiting: bool) {
    if !super::show_stats() {
        return;
    }
    let mut records = RECORDS.lock().unwrap();
    let record = records[0].get_or_insert_with(Record::default);
    let now = Instant::now();
    let since = record.last.replace(now).map(|last| (now - last).as_secs_f32() * 1000.0).filter(|ms| waiting || *ms < IDLE_MS);
    record.frame((figma, ligma, since));
    CHANGED.notify_all();
}

/// Waits till there are frames past the `sent` the panel has, or Show stats
/// is off, `most` at most, but never less than `FRAME_TICK`
fn wait_frame(records: &Mutex<[Option<Record>; 2]>, sent: u64, most: Duration) {
    std::thread::sleep(FRAME_TICK);
    let none = |records: &mut [Option<Record>; 2]| super::show_stats() && records[0].as_ref().map_or(0, |record| record.total) <= sent;
    drop(CHANGED.wait_timeout_while(records.lock().unwrap(), most.saturating_sub(FRAME_TICK), none));
}

/// Another tab's drawn: its frames are timed from now, not with the last
/// tab's, nor the wait for it as a frame
pub fn tab_drawn() {
    if let Some(record) = RECORDS.lock().unwrap()[0].as_mut() {
        record.frames.clear();
        record.last = None;
    }
}

/// Show stats was turned on or off. Locked, so it's not missed between a look
/// at that and a wait for it
fn changed() {
    let _records = RECORDS.lock().unwrap();
    CHANGED.notify_all();
}

/// Shows the panel while Show stats is on, from when it's turned on
pub fn follow(app: &AppHandle) {
    changed();
    if super::show_stats() && !RUNNING.swap(true, Ordering::Relaxed) {
        let app = app.clone();
        let _ = std::thread::Builder::new().name("native-stats".into()).spawn(move || run(app));
    }
}

fn run(app: AppHandle) {
    let mut memory = GpuMemory::new();
    let mut shown: Option<Webview> = None;
    let mut tab: Option<Webview> = None;
    let mut ticked: Option<Instant> = None;
    // Ligma's frames the panel has
    let mut sent = 0;
    while super::show_stats() {
        // Ligma's renderer only once it's taken over the tab, as a tab just
        // opened is Figma's own till then
        let ligma = super::ON.load(Ordering::Relaxed) && tab.as_ref().is_some_and(|tab| super::run::draws(tab.label()));
        if ticked.is_some_and(|at| at.elapsed() < TICK) {
            // Only the frames presented since
            let frames: Vec<(f32, f32, Option<f32>)> = {
                let records = RECORDS.lock().unwrap();
                let record = records[0].as_ref().filter(|_| ligma);
                let new = record.map_or(0, |record| (record.total - sent).min(record.frames.len() as u64) as usize);
                let frames = record.map(|record| record.frames.iter().skip(record.frames.len() - new).copied().collect()).unwrap_or_default();
                if let Some(record) = record {
                    sent = record.total;
                }
                frames
            };
            if let (false, Some(tab)) = (frames.is_empty(), &tab) {
                let _ = tab.eval(format!("window.__ligmaStats?.tick({})", json!({ "active": "ligma", "frames": frames })));
            }
            wait_frame(&RECORDS, sent, TICK.saturating_sub(ticked.map_or(TICK, |at| at.elapsed())));
            continue;
        }
        ticked = Some(Instant::now());
        tab = crate::tabs::active_file_in(&app, crate::tabs::MAIN).filter(|file| file.editor == "design").map(|file| file.webview);
        let ligma = super::ON.load(Ordering::Relaxed) && tab.as_ref().is_some_and(|tab| super::run::draws(tab.label()));
        let active = usize::from(!ligma);
        let sample = memory.as_mut().map(GpuMemory::sample);
        // Figma's renderer draws in the browser's GPU process with the rest
        // of the page, so it's what the page counts it made (see gpu_count.js)
        let figma = if ligma { None } else { tab.as_ref().and_then(|tab| super::run::eval_value(tab, "window.__ligmaGpuBytes ?? null")).and_then(|value| value.as_f64()) };
        let model = {
            let mut records = RECORDS.lock().unwrap();
            let record = records[active].get_or_insert_with(Record::default);
            if let Some(sample) = &sample {
                let (own, page) = (sample.ligma as f32 / 1e6, sample.webview as f32 / 1e6);
                record.memory.push_back(match figma {
                    _ if ligma => (own, page),
                    Some(figma) => {
                        let figma = (figma as f32 / 1e6).clamp(0.0, page);
                        (figma, page - figma)
                    }
                    None => (-1.0, page),
                });
                if record.memory.len() > SAMPLES {
                    record.memory.pop_front();
                }
            }
            if ligma {
                let stats = stats().lock().unwrap();
                record.numbers = Some(json!({
                    "presentMs": stats.frame_ms,
                    "tilesMs": stats.vello_tiles_ms.max(stats.tile_record_ms + stats.tile_play_ms + stats.tile_gpu_ms),
                    "wholeMs": stats.whole_ms,
                    "drawn": stats.native,
                    "approximate": stats.approximate,
                    "tiles": stats.tiles,
                    "zoom": stats.zoom,
                }));
            }
            sent = records[0].as_ref().map_or(0, |record| record.total);
            json!({ "active": if ligma { "ligma" } else { "figma" }, "records": &*records })
        };
        // The panel moves with the active tab
        if let Some(before) = shown.take_if(|before| tab.as_ref().is_none_or(|tab| tab.label() != before.label())) {
            let _ = before.eval("window.__ligmaStats?.remove()");
        }
        if let Some(tab) = tab.clone() {
            // The panel's script only when it isn't there, as the page parses
            // all of what it's sent on its main thread
            let mut answer = eval(&tab, &format!("window.__ligmaStats?.tick({model}) ?? false"));
            if answer == Some(Value::Bool(false)) {
                answer = eval(&tab, &format!("(window.__ligmaStats || {PANEL_JS}).tick({model})"));
            }
            if let Some(Value::Array(frames)) = answer {
                if !ligma {
                    let mut records = RECORDS.lock().unwrap();
                    let record = records[1].get_or_insert_with(Record::default);
                    for frame in frames {
                        if let Some(ms) = frame[0].as_f64() {
                            record.frame((ms as f32, 0.0, frame[1].as_f64().map(|since| since as f32)));
                        }
                    }
                }
            }
            shown = Some(tab);
        }
        std::thread::sleep(FRAME_TICK);
    }
    for tab in crate::tabs::scriptable_tabs(&app) {
        let _ = tab.eval("window.__ligmaStats?.remove()");
    }
    RUNNING.store(false, Ordering::Relaxed);
    // Turned on again as it stopped
    follow(&app);
}

fn eval(webview: &Webview, script: &str) -> Option<Value> {
    let (send, receive) = mpsc::channel();
    webview
        .eval_with_callback(script, move |result| {
            let _ = send.send(result);
        })
        .ok()?;
    serde_json::from_str(&receive.recv_timeout(Duration::from_secs(1)).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no frame shown the panel's thread sleeps till all it has is due,
    /// and a frame, or Show stats turned off, wakes it at once
    #[test]
    fn frames_are_waited_for() {
        let on = |on: bool| super::super::SHOW_STATS.store(on, Ordering::SeqCst);
        let waits = |records: &Mutex<[Option<Record>; 2]>, most: u64, act: fn()| {
            let sent = records.lock().unwrap()[0].as_ref().map_or(0, |record| record.total);
            let began = Instant::now();
            let acting = std::thread::spawn(move || {
                std::thread::sleep(FRAME_TICK * 3);
                act();
            });
            wait_frame(records, sent, Duration::from_secs(most));
            let took = began.elapsed();
            acting.join().unwrap();
            took
        };
        on(true);
        // Its own, as other tests may show frames meanwhile
        let idle = waits(&Mutex::new([None, None]), 2, || {});
        // Far longer than a busy computer keeps a thread from running, so
        // it's clear what ended it
        let frame = waits(&RECORDS, 30, || presented(1.0, 1.0, true));
        let off = waits(&RECORDS, 30, || {
            super::super::SHOW_STATS.store(false, Ordering::SeqCst);
            changed();
        });
        on(false);
        assert!(idle >= Duration::from_millis(1900), "woken after {idle:?} with nothing to show");
        assert!(frame < Duration::from_secs(10), "a frame was seen {frame:?} on");
        assert!(off < Duration::from_secs(10), "Show stats turned off was seen {off:?} on");
    }
}
