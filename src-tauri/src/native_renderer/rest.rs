//! What Ligma's threads wait on while nothing on screen changes, so that
//! takes next to nothing of the processor, and nothing's waited on once
//! something does

use std::sync::atomic::{fence, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// With nothing new for this long, nothing's about to come
pub const LULL: Duration = Duration::from_secs(1);

/// What a thread at rest waits on, told once there's something for it
pub struct Nudge {
    told: Mutex<bool>,
    changed: Condvar,
}

impl Nudge {
    pub const fn new() -> Self {
        Nudge { told: Mutex::new(false), changed: Condvar::new() }
    }

    pub fn tell(&self) {
        *self.told.lock().unwrap() = true;
        self.changed.notify_all();
    }

    /// Waits till told, `most` at most, and says whether it was, since it
    /// last waited or now
    pub fn wait(&self, most: Duration) -> bool {
        let told = self.told.lock().unwrap();
        let (mut told, _) = self.changed.wait_timeout_while(told, most, |told| !*told).unwrap();
        std::mem::take(&mut told)
    }
}

/// Windows rounds timed waits up to its timer tick, 15.6ms unless an app
/// asks for finer, so frames waited on would come late. A finer tick keeps
/// the whole processor from resting, so it's asked for only while frames
/// come or something's drawn
pub struct Ticks {
    running: bool,
    fine: bool,
    /// When the last frame came
    came: Option<Instant>,
    /// Something's drawn, or a tab's waited for
    drawing: bool,
    opening: bool,
    set: fn(bool),
}

pub static TICKS: Mutex<Ticks> = Mutex::new(Ticks::new(set));

fn set(fine: bool) {
    #[link(name = "winmm")]
    extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
        fn timeEndPeriod(period: u32) -> u32;
    }
    unsafe {
        if fine { timeBeginPeriod(1) } else { timeEndPeriod(1) };
    }
}

impl Ticks {
    const fn new(set: fn(bool)) -> Self {
        Ticks { running: false, fine: false, came: None, drawing: false, opening: false, set }
    }

    /// The renderer started, or stopped
    pub fn run(&mut self, running: bool) {
        // It draws till it says it doesn't
        *self = Ticks { running, fine: self.fine, drawing: running, ..Ticks::new(self.set) };
        self.came = running.then(Instant::now);
        self.look();
    }

    pub fn frame_came(&mut self) {
        self.came = Some(Instant::now());
        self.look();
    }

    pub fn draws(&mut self, drawing: bool) {
        self.drawing = drawing;
        self.look();
    }

    pub fn opens(&mut self, opening: bool) {
        self.opening = opening;
        self.look();
    }

    /// Lets go of the finer tick once it's not needed. Asked now and then,
    /// as nothing says so when frames stop coming
    pub fn look(&mut self) {
        let fine = self.running && (self.drawing || self.opening || self.came.is_some_and(|at| at.elapsed() < LULL));
        if fine != self.fine {
            self.fine = fine;
            (self.set)(fine);
        }
    }
}

/// Which of a ring's header's numbers says that its reader rests, and is to
/// be told of what's written (see `wake` in page_hook.js)
const RESTS: usize = 2;
/// How often a ring at rest is looked at all the same: three of Windows'
/// ticks, which a wait's rounded up to
const LOOK: Duration = Duration::from_millis(45);
/// Where this few came within `LULL`, as with someone else's edits now and
/// then, no more is about to once nothing has for `LONE`
const FEW: usize = 4;
const LONE: Duration = Duration::from_millis(50);

/// What the reader of a ring does while nothing comes: it looks at it again
/// and again, as there's no hearing of a write to it, till nothing has for a
/// while. Then it says so in the ring, and waits for the page to tell it of
/// the next
pub struct Resting {
    base: *mut u8,
    /// When something last came, or it was told something would
    since: Instant,
    /// When the last ones came, the latest first
    lately: [Option<Instant>; FEW],
    /// It's said it rests, and looked again since
    said: bool,
    settled: bool,
    /// Times in a row something came the page hadn't told it of. A page that
    /// doesn't is looked at as before
    untold: u32,
}

impl Resting {
    pub fn new(base: *mut u8) -> Self {
        let mut resting = Resting { base, since: Instant::now(), lately: [None; FEW], said: false, settled: false, untold: 0 };
        resting.say(false);
        resting
    }

    fn number(&self) -> *mut f64 {
        unsafe { (self.base as *mut f64).add(RESTS) }
    }

    fn say(&mut self, rests: bool) {
        (self.said, self.settled) = (rests, false);
        unsafe { std::ptr::write_volatile(self.number(), if rests { 1.0 } else { 0.0 }) };
        // Before the ring's looked at again
        fence(Ordering::SeqCst);
    }

    /// Something came
    pub fn came(&mut self) {
        self.since = Instant::now();
        self.lately.rotate_right(1);
        self.lately[0] = Some(self.since);
        if self.said {
            if self.settled {
                self.untold += 1;
            }
            self.say(false);
        }
    }

    /// How long nothing's to come before nothing's about to
    fn lull(&self) -> Duration {
        // Told of input, frames are about to follow it
        let told = self.lately[0] != Some(self.since);
        if told || self.lately[FEW - 1].is_some_and(|at| at.elapsed() < LULL) { LULL } else { LONE }
    }

    /// Nothing did. `look` waits as long as it does between looks while
    /// frames come
    pub fn wait(&mut self, nudge: &Nudge, look: impl FnOnce()) {
        if self.since.elapsed() < self.lull() || self.untold > 1 {
            return look();
        }
        if !self.said {
            // What was being written as it said so is seen by then
            self.say(true);
            return look();
        }
        self.settled = true;
        if nudge.wait(LOOK) {
            self.untold = 0;
            // Of what it had already, as it looked just before it was told
            if unsafe { std::ptr::read_volatile(self.number()) } != 0.0 {
                return;
            }
            self.since = Instant::now();
            self.say(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Arc;

    /// Processor cycles this thread's taken
    fn cycles() -> f64 {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
        }
        let mut cycles = 0;
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles as f64
    }

    /// Reads frames from a ring as `read_ring` in run.rs does, and says when
    /// it took each
    struct Reader {
        base: usize,
        nudge: Arc<Nudge>,
        stop: Arc<AtomicBool>,
        looks: Arc<AtomicUsize>,
        taken: std::sync::mpsc::Receiver<Instant>,
        thread: Option<std::thread::JoinHandle<f64>>,
        _ring: Box<[f64; 8]>,
    }

    impl Reader {
        /// `rests` off looks at it as often at rest as while frames come
        fn new(rests: bool) -> Self {
            let mut ring = Box::new([0f64; 8]);
            let base = ring.as_mut_ptr() as usize;
            let (nudge, stop, looks) = (Arc::new(Nudge::new()), Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
            let (send, taken) = std::sync::mpsc::channel();
            let (resting_on, stopped, looked) = (nudge.clone(), stop.clone(), looks.clone());
            let thread = std::thread::spawn(move || {
                let mut resting = Resting::new(base as *mut u8);
                resting.untold = if rests { 0 } else { 2 };
                while !stopped.load(Ordering::SeqCst) {
                    looked.fetch_add(1, Ordering::SeqCst);
                    let (written, read) = (Self::number(base, 0), Self::number(base, 1));
                    if unsafe { read.read_volatile() < written.read_volatile() } {
                        unsafe { read.write_volatile(written.read_volatile()) };
                        let _ = send.send(Instant::now());
                        resting.came();
                        continue;
                    }
                    resting.wait(&resting_on, || super::super::run::sleep_fine(Duration::from_micros(500)));
                }
                cycles()
            });
            Reader { base, nudge, stop, looks, taken, thread: Some(thread), _ring: ring }
        }

        fn number(base: usize, at: usize) -> *mut f64 {
            unsafe { (base as *mut f64).add(at) }
        }

        /// The cycles it took in all
        fn end(&mut self) -> f64 {
            self.stop.store(true, Ordering::SeqCst);
            self.nudge.tell();
            self.thread.take().map_or(0.0, |thread| thread.join().unwrap_or(0.0))
        }

        /// How often it looks in half a second, once nothing's come for long
        fn looks_at_rest(&self) -> usize {
            std::thread::sleep(LULL + Duration::from_millis(200));
            let before = self.looks.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(500));
            self.looks.load(Ordering::SeqCst) - before
        }

        /// How long after frame `nth` was written it's taken
        fn write(&self, nth: u32, tells: bool) -> Duration {
            let written = Instant::now();
            unsafe { Self::number(self.base, 0).write_volatile(nth as f64) };
            if tells {
                assert_eq!(unsafe { Self::number(self.base, RESTS).read_volatile() }, 1.0, "the page isn't to tell");
                unsafe { Self::number(self.base, RESTS).write_volatile(0.0) };
                self.nudge.tell();
            }
            self.taken.recv_timeout(Duration::from_secs(5)).expect("the frame") - written
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            self.end();
        }
    }

    /// A ring at rest is looked at a few times a second, not thousands, and
    /// what's told of is taken at once
    #[test]
    fn ring_rests() {
        let reader = Reader::new(true);
        for nth in 1..=3 {
            let looks = reader.looks_at_rest();
            assert!(looks <= 15, "looked at {looks} times in half a second at rest");
            println!("rest::ring_rests: looked at {looks} times in half a second, then a frame taken after {:?}", reader.write(nth, true));
        }
    }

    /// Nor is one looked at thousands of times for each frame that comes on its
    /// own, as while someone else edits something now and then. Told of input,
    /// it's looked at as often as while frames come
    #[test]
    fn ring_rests_between_lone_frames() {
        let reader = Reader::new(true);
        reader.looks_at_rest();
        let before = reader.looks.load(Ordering::SeqCst);
        for nth in 1..=4 {
            reader.write(nth, true);
            std::thread::sleep(Duration::from_millis(500));
        }
        let looks = (reader.looks.load(Ordering::SeqCst) - before) / 4;
        assert!(looks <= 140, "looked at {looks} times for each frame half a second apart");
        unsafe { Reader::number(reader.base, RESTS).write_volatile(0.0) };
        reader.nudge.tell();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(unsafe { Reader::number(reader.base, RESTS).read_volatile() }, 0.0, "rests though it's told of input");
        for nth in 5..=5 + FEW as u32 {
            reader.write(nth, false);
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(unsafe { Reader::number(reader.base, RESTS).read_volatile() }, 0.0, "rests between frames that keep coming");
        println!("rest::ring_rests_between_lone_frames: looked at {looks} times for each");
    }

    /// What reading a ring nothing's written to takes of the processor
    #[test]
    #[ignore = "only says how much of the processor it takes"]
    fn ring_cost() {
        const LASTS: Duration = Duration::from_secs(8);
        let (rate, began) = (unsafe { std::arch::x86_64::_rdtsc() }, Instant::now());
        let mut readers = [false, true].map(Reader::new);
        std::thread::sleep(LASTS);
        let looks = readers.each_ref().map(|reader| reader.looks.load(Ordering::SeqCst));
        let a_ms = (unsafe { std::arch::x86_64::_rdtsc() } - rate) as f64 / (began.elapsed().as_secs_f64() * 1000.0);
        for (reader, (looks, how)) in readers.iter_mut().zip(looks.into_iter().zip(["looking", "resting"])) {
            println!("rest::ring_cost: {how} {:.2} ms a second, {:.0} looks", reader.end() / a_ms / LASTS.as_secs_f64(), looks as f64 / LASTS.as_secs_f64());
        }
    }

    /// One whose page doesn't tell is looked at as often as before it rested
    #[test]
    fn ring_of_a_page_that_never_tells() {
        let reader = Reader::new(true);
        for nth in 1..=2 {
            assert!(reader.looks_at_rest() <= 15);
            reader.write(nth, false);
        }
        let looks = reader.looks_at_rest();
        // As often as that can be here, which with a coarse tick isn't often
        let (began, mut could) = (Instant::now(), 0);
        while began.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(1));
            could += 1;
        }
        assert!(looks > could.min(400) / 4, "looked at {looks} times in half a second, of {could} it could have, though the page tells nothing");
    }

    /// Told before it waits, it doesn't
    #[test]
    fn nudge_is_kept() {
        let nudge = Nudge::new();
        nudge.tell();
        assert!(nudge.wait(Duration::from_secs(60)));
        assert!(!nudge.wait(Duration::ZERO));
    }

    /// The finer tick is asked for only while the renderer runs and frames
    /// come or something's drawn, and let go of as often as it's asked for
    #[test]
    fn ticks_rest() {
        static FINE: AtomicUsize = AtomicUsize::new(0);
        let mut ticks = Ticks::new(|fine| {
            assert_eq!(FINE.swap(usize::from(fine), Ordering::SeqCst), usize::from(!fine));
        });
        let fine = || FINE.load(Ordering::SeqCst) == 1;
        ticks.frame_came();
        assert!(!fine(), "asked for with the renderer off");
        ticks.run(true);
        assert!(fine());
        ticks.came = Some(Instant::now() - LULL);
        ticks.look();
        assert!(fine(), "let go of while something's drawn");
        ticks.draws(false);
        assert!(!fine(), "kept at rest");
        ticks.frame_came();
        assert!(fine(), "not asked for as a frame came");
        ticks.run(false);
        assert!(!fine(), "kept with the renderer off");
        ticks.draws(true);
        assert!(!fine(), "asked for by what stops last");
    }
}
