//! The thread custom effects run on: each node's effects in order, the
//! file's own code for each, run natively by `effect_host` over the node as
//! drawn without them, and sent back to the render thread as the node's
//! image. What they draw is kept whole, compressed once the thread's idle,
//! so another size of it doesn't run them again

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use skia_safe::{AlphaType, ColorType, Data, ImageInfo, Rect};

use super::draw::Img;
use super::effect_host::Host;
use super::render::{trace, Msg};
use super::uploads::Drawn;

pub enum Job {
    Run(Run),
    /// What node `key`'s effects drew, kept, at a size for `width` pixels.
    /// Images made of it up to `gone`, if any, aren't there anymore for it
    /// to share, see `Msg::Shared`
    Resize { key: String, width: f64, gone: u64 },
}

impl Job {
    fn key(&self) -> &str {
        match self {
            Job::Run(run) => &run.key,
            Job::Resize { key, .. } => key,
        }
    }
}

/// What nodes' effects drew, whole, until they change
#[derive(Default)]
pub struct Results {
    kept: HashMap<String, Full>,
    /// Those of `kept` whose node has gone, there till the view's been left
    /// alone for long. Figma sends nodes again as others as a file loads,
    /// whose effects would run again on the same
    gone: std::collections::HashSet<String>,
    clock: u64,
    /// Runs asked for of what's since changed or gone, not to be run
    pub stale: std::collections::HashSet<String>,
    /// The last run asked for of each key that's yet to end, by number
    coming: HashMap<String, u64>,
    /// And the last asked for before what it draws changed, as an image came
    /// sharper. Up to it, what comes is shown till the next has run, not kept
    outdated: HashMap<String, u64>,
    asked: u64,
    /// Jobs answered, for tests to wait for what's still in the channel
    #[cfg(test)]
    pub answered: u64,
    pub uploads: Arc<super::uploads::Uploads>,
}

pub type Kept = Arc<Mutex<Results>>;

#[derive(Clone)]
struct Full {
    data: Pixels,
    /// What it was drawn from, unless it could be drawn otherwise again
    from: Option<Arc<Source>>,
    /// And as the tree has that, see `RanOn`
    of: Option<Arc<RanOn>>,
    /// Times it's halved for the image last sent of it, and when that was
    /// made, 0 if it's one others share
    sent: (u32, u64),
    width: u32,
    height: u32,
    scale: f32,
    used: u64,
}

/// All that says what a run draws, as effects are given nothing else that
/// differs, and start afresh each time. Copies of a node, as of one
/// component, each run theirs on the same, which were most of what a file ran
/// as it opened, so what one drew is every one's
#[derive(PartialEq)]
struct Source {
    /// See `told_apart`
    input: [u64; 2],
    /// Each effect's code by name, and its settings
    chain: Vec<(String, String)>,
    width: u32,
    height: u32,
    scale: f32,
}

/// What a node's effects run on, by what the tree has in it rather than
/// its pixels, so another node that has the same needn't be drawn for them,
/// nor any image in it had at its full size
#[derive(PartialEq)]
pub struct RanOn {
    /// Its octaves of noise are its own
    pub tab: Option<Arc<str>>,
    /// See `Tree::content`
    pub content: u64,
    pub chain: Vec<(String, serde_json::Value)>,
    /// The box they cover, and its place on the node, as bits
    pub area: [u32; 4],
    pub to: [u32; 9],
}

#[derive(Clone)]
enum Pixels {
    /// As they are till the thread's idle, as one run after another while an
    /// effect's edited replaces them each time
    Raw(Arc<Vec<u8>>),
    Compressed(Arc<Vec<u8>>),
    /// Compressed, in a file once nothing's run for a while, as they're only
    /// needed to show the node bigger or smaller
    Put(Arc<Put>),
}

/// Bytes in a file of their own, which Windows removes as it's closed, also
/// where Ligma's stopped before it could
struct Put {
    file: std::fs::File,
    bytes: usize,
}

impl Put {
    fn new(bytes: &[u8]) -> std::io::Result<Self> {
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("ligma-effect-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0).open(std::env::temp_dir().join(name))?;
        file.write_all(bytes)?;
        Ok(Self { file, bytes: bytes.len() })
    }

    fn read(&self) -> std::io::Result<Vec<u8>> {
        use std::os::windows::fs::FileExt;
        let mut bytes = vec![0; self.bytes];
        let mut at = 0;
        while at < bytes.len() {
            match self.file.seek_read(&mut bytes[at..], at as u64)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                read => at += read,
            }
        }
        Ok(bytes)
    }
}

/// Compressed results kept, past which the longest unused go, to be run
/// again if needed
const KEPT_BUDGET: usize = 48 << 20;

impl Pixels {
    /// Whether these are the very bytes of `one`, not others alike
    fn is(&self, one: &Arc<Vec<u8>>) -> bool {
        matches!(self, Pixels::Raw(bytes) | Pixels::Compressed(bytes) if Arc::ptr_eq(bytes, one))
    }

    /// Where they are, which tells them from others
    fn at(&self) -> usize {
        match self {
            Pixels::Raw(bytes) | Pixels::Compressed(bytes) => Arc::as_ptr(bytes) as usize,
            Pixels::Put(put) => Arc::as_ptr(put) as usize,
        }
    }

    /// As they are
    fn whole(self) -> Result<Arc<Vec<u8>>, String> {
        let unpacked = |bytes: &[u8]| lz4_flex::decompress_size_prepended(bytes).map(Arc::new).map_err(|error| error.to_string());
        match self {
            Pixels::Raw(pixels) => Ok(pixels),
            Pixels::Compressed(bytes) => unpacked(&bytes),
            Pixels::Put(put) => unpacked(&put.read().map_err(|error| error.to_string())?),
        }
    }
}

impl Full {
    /// What it counts for against the budget: as it'll be once compressed,
    /// about a quarter its size, so one left as it is for now doesn't put
    /// out others kept
    fn counted(&self) -> usize {
        match &self.data {
            Pixels::Raw(pixels) => pixels.len() / 4,
            Pixels::Compressed(bytes) => bytes.len(),
            Pixels::Put(put) => put.bytes,
        }
    }

    /// For `shown` pixels wide
    fn image(self, shown: f64) -> Result<Img, String> {
        shrunk(&self.data.whole()?, self.width, self.height, self.scale, shown)
    }
}

impl Results {
    /// Whether what `key`'s effects drew can be had at any size without
    /// running them again: it's kept, or will be once the run on its way ends
    pub fn has(&self, key: &str) -> bool {
        self.kept.contains_key(key) && !self.gone.contains(key) || !self.stale.contains(key) && self.coming.get(key).is_some_and(|run| !self.is_outdated(key, *run))
    }

    fn is_outdated(&self, key: &str, run: u64) -> bool {
        self.outdated.get(key).is_some_and(|last| run <= *last)
    }

    /// Numbers a run of `key`, about to be asked for
    pub fn ask(&mut self, key: &str) -> u64 {
        self.asked += 1;
        self.coming.insert(key.to_string(), self.asked);
        self.asked
    }

    /// Run `run` of `key` ended, however it did. Whether what it drew is to
    /// be kept
    pub fn end(&mut self, key: &str, run: u64) -> bool {
        #[cfg(test)]
        {
            self.answered += 1;
        }
        let current = !self.is_outdated(key, run);
        if self.coming.get(key) == Some(&run) {
            self.coming.remove(key);
            self.outdated.remove(key);
        }
        current
    }

    /// Runs yet to end
    #[cfg(test)]
    pub fn runs(&self) -> usize {
        self.coming.len()
    }

    /// Bytes of them in memory, and in files
    #[cfg(test)]
    pub fn bytes(&self) -> [usize; 2] {
        // Once each, however many share them
        let mut all = std::collections::HashSet::new();
        self.kept.values().fold([0; 2], |[memory, files], full| match &full.data {
            Pixels::Raw(bytes) | Pixels::Compressed(bytes) => [memory + bytes.len() * all.insert(Arc::as_ptr(bytes) as usize) as usize, files],
            Pixels::Put(put) => [memory, files + put.bytes * all.insert(Arc::as_ptr(put) as usize) as usize],
        })
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.kept.len() - self.gone.len()
    }

    /// `retain`, where what those draw has changed: nor is what runs on
    /// their way draw kept
    pub fn outdate(&mut self, mut keep: impl FnMut(&str) -> bool) {
        for (key, run) in &self.coming {
            if !keep(key) {
                self.outdated.insert(key.clone(), *run);
            }
        }
        self.retain(keep);
    }

    /// Drops what's kept for keys `keep` says no to
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.kept.retain(|key, _| keep(key));
        self.gone.retain(|key| self.kept.contains_key(key));
    }

    /// Keeps what those `gone` says went drew only for others that run on
    /// the same, the first to be put out. As much of it as there's room for,
    /// as a whole page's nodes go and come again as others as it loads. Not
    /// what isn't compressed yet, as an edit drew it just before
    pub fn part(&mut self, gone: impl Fn(&str) -> bool) {
        for (key, full) in self.kept.iter_mut().filter(|(key, _)| gone(key)) {
            if full.from.is_some() && !matches!(full.data, Pixels::Raw(_)) {
                // Nor is there an image of it for others to share
                (full.used, full.sent) = (0, (u32::MAX, 0));
                self.gone.insert(key.clone());
            }
        }
        let parted = std::mem::take(&mut self.gone);
        self.retain(|key| parted.contains(key) || !gone(key));
        self.gone = parted;
    }

    /// Whether what `key`'s effects would draw is kept of another node that
    /// has the same in it, from now on kept for `key` too
    pub fn has_as_another(&mut self, key: &str, of: &RanOn) -> bool {
        let Some(mut full) = self.kept.values().find(|full| full.of.as_deref() == Some(of)).cloned() else {
            return false;
        };
        full.sent = (u32::MAX, 0);
        self.stale.remove(key);
        self.put(key, full);
        true
    }

    /// Drops those `part` kept
    pub fn drop_gone(&mut self) {
        for key in std::mem::take(&mut self.gone) {
            self.kept.remove(&key);
        }
    }

    /// What another node's effects drew from the same as `from`
    fn drawn_from(&self, from: &Source) -> Option<(Pixels, Arc<Source>)> {
        self.kept.values().find_map(|full| full.from.as_ref().filter(|drawn| ***drawn == *from).map(|drawn| (full.data.clone(), drawn.clone())))
    }

    /// Has an image of what `key`'s effects drew sent, for `shown` pixels
    /// wide: that of others who share it, if one was made as big, and after
    /// `gone`. Or else one made of what's returned
    fn send(&mut self, key: &str, shown: f64, gone: u64) -> Result<Full, Msg> {
        let mut full = self.kept[key].clone();
        full.sent = (halvings((full.width, full.height), shown), self.clock);
        let has = |other: &Full| other.sent.0 == full.sent.0 && (gone == 0 || other.sent.1 > gone) && full.from.as_ref().zip(other.from.as_ref()).is_some_and(|(from, other)| Arc::ptr_eq(from, other));
        let others: Vec<String> = self.kept.iter().filter(|(other, full)| *other != key && has(full)).map(|(other, _)| other.clone()).collect();
        if !others.is_empty() {
            full.sent.1 = 0;
        }
        self.kept.insert(key.to_string(), full.clone());
        if others.is_empty() {
            return Ok(full);
        }
        let size = (0..full.sent.0).fold((full.width, full.height), |(w, h), _| (w.div_ceil(2), h.div_ceil(2)));
        Err(Msg::Shared { key: key.to_string(), others, size, shown, at: self.clock })
    }

    /// When any of what shares `pixels` was last used
    fn last_used(&self, pixels: &Arc<Vec<u8>>) -> u64 {
        self.kept.values().filter(|full| full.data.is(pixels)).map(|full| full.used).max().unwrap_or(0)
    }

    fn put(&mut self, key: &str, mut full: Full) {
        self.clock += 1;
        full.used = self.clock;
        self.gone.remove(key);
        let own = full.data.at();
        self.kept.insert(key.to_string(), full);
        // Once each, however many nodes share it, as each counted for its own
        // put out what the others would have shared, to be run again
        let mut all: HashMap<usize, (u64, usize)> = HashMap::new();
        for full in self.kept.values() {
            let (used, _) = all.entry(full.data.at()).or_insert((0, full.counted()));
            *used = full.used.max(*used);
        }
        let mut bytes: usize = all.values().map(|(_, counted)| counted).sum();
        while bytes > KEPT_BUDGET {
            let Some((&oldest, &(_, counted))) = all.iter().filter(|(at, _)| **at != own).min_by_key(|(_, (used, _))| *used) else {
                break;
            };
            all.remove(&oldest);
            self.kept.retain(|_, full| full.data.at() != oldest);
            bytes -= counted;
        }
    }
}

/// A node's effects to run
pub struct Run {
    pub key: String,
    /// See `Results::ask`
    pub number: u64,
    pub node: String,
    /// The tab it's in, whose page has their code
    pub tab: Option<Arc<str>>,
    /// Each effect's code by name, and its settings
    pub chain: Vec<(String, serde_json::Value)>,
    /// The node as drawn without its effects, all transparent if there's
    /// nothing to draw, as for a shader fill
    pub drawn: Option<Drawn>,
    /// Its pixels, premultiplied RGBA, once this thread's read them
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Pixels a unit of the node's own space
    pub scale: f32,
    /// What it runs on, unless what's drawn for that can change
    pub of: Option<Arc<RanOn>>,
    /// Pixels wide it's shown at, which its result is kept about the size of
    pub shown: f64,
    /// Its input counted as in memory till it's run
    pub _input: Option<Input>,
}

/// An input's bytes, counted in what all those not run yet take till it's
/// dropped
pub struct Input {
    bytes: usize,
    all: Arc<AtomicUsize>,
}

impl Input {
    pub fn new(bytes: usize, all: &Arc<AtomicUsize>) -> Self {
        all.fetch_add(bytes, Ordering::Relaxed);
        Self { bytes, all: all.clone() }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.all.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// Effect code by name, from the page of the tab it's used in
pub type Fetch = Box<dyn Fn(&str, Option<&str>) -> Result<String, String> + Send>;

/// Why code wasn't had where another tab's been drawn since
pub const LEFT: &str = "another tab's drawn";

/// Runs jobs from `jobs` as they come, on the GPU `adapter`, and sends each
/// result, or that it failed, to `messages`
pub fn spawn(jobs: Receiver<Job>, messages: Sender<Msg>, adapter: Result<wgpu::Adapter, String>, fetch: Fetch, kept: Kept) {
    let started = std::thread::Builder::new()
        .name("native-effects".into())
        // QuickJS and the shader compiler both go deep
        .stack_size(16 << 20)
        .spawn(move || {
            super::shader_cache::install();
            run(Hosted { adapter, host: None, code: HashMap::new() }, jobs, messages, fetch, kept);
        });
    if let Err(error) = started {
        log::warn!("native renderer: effects thread: {error}");
    }
}

/// What runs effects, there only while there are some to run: its device
/// and what it keeps take 25 MB of GPU memory and as much of the
/// processor's, which files without effects have no use for, nor those
/// whose effects have all run
struct Hosted {
    adapter: Result<wgpu::Adapter, String>,
    /// Or why it couldn't be set up
    host: Option<Result<Host, String>>,
    /// Effects' code by name, for when it's set up again
    code: HashMap<String, String>,
}

/// How many have been set up, and let go
#[cfg(test)]
pub static HOSTS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// How long it's kept with nothing to run, as editing an effect runs it
/// again and again
const HOST_KEPT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 20 });

impl Hosted {
    fn get(&mut self) -> Result<&mut Host, String> {
        let adapter = &self.adapter;
        let host = self.host.get_or_insert_with(|| {
            let start = Instant::now();
            let host = adapter.as_ref().map_err(String::clone).and_then(Host::new);
            #[cfg(test)]
            HOSTS[0].fetch_add(host.is_ok() as usize, Ordering::SeqCst);
            match &host {
                Ok(_) => trace(|| format!("effects set up {:.0}ms", start.elapsed().as_secs_f64() * 1000.0)),
                Err(error) => log::warn!("native renderer: effects: {error}"),
            }
            host
        });
        host.as_mut().map_err(|error| error.clone())
    }

    /// Lets it go, unless it's one that couldn't be set up, which isn't
    /// tried again
    fn rest(&mut self) {
        if let Some(Ok(host)) = self.host.take_if(|host| host.is_ok()) {
            let start = Instant::now();
            drop(host);
            #[cfg(test)]
            HOSTS[1].fetch_add(1, Ordering::SeqCst);
            trace(|| format!("effects let go {:.0}ms", start.elapsed().as_secs_f64() * 1000.0));
        }
    }
}

/// Holds back the shaders a test asks for, to see what stands in for them
/// meanwhile
#[cfg(test)]
pub static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Holds back the end of runs at least this big on their longer side, if any,
/// for a test to have more asked for meanwhile
#[cfg(test)]
pub static HELD_RUNNING: AtomicUsize = AtomicUsize::new(0);

/// How many times it's come to be held by either
#[cfg(test)]
pub static HELD_TIMES: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
fn wait_while(held: impl Fn() -> bool) {
    HELD_TIMES.fetch_add(held() as usize, Ordering::SeqCst);
    while held() {
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn run(mut hosted: Hosted, jobs: Receiver<Job>, messages: Sender<Msg>, fetch: Fetch, kept: Kept) {
    // Code that couldn't be had, and when: not asked for again for a while,
    // as a tab that didn't answer may have crashed and loaded again since
    let mut missing: HashMap<String, (String, Instant)> = HashMap::new();
    loop {
        let first = match jobs.try_recv() {
            Ok(job) => job,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // Idle: one result compressed at a time, then back to any
                // job that's come meanwhile
                if compress_one(&kept, false) {
                    continue;
                }
                let next = match &hosted.host {
                    Some(Ok(_)) => jobs.recv_timeout(HOST_KEPT),
                    _ => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match next {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        hosted.rest();
                        put_away(&kept);
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        #[cfg(test)]
        wait_while(|| HELD.load(Ordering::SeqCst));
        // Only the latest for each node, when several came meanwhile
        let mut latest: Vec<Job> = vec![first];
        while let Ok(job) = jobs.try_recv() {
            // A run isn't put off for a resize, which needs it first, and
            // draws what's come of it at that size
            if let Job::Resize { key, width, .. } = &job {
                if let Some(run) = latest.iter_mut().find_map(|other| match other {
                    Job::Run(run) if run.key == *key => Some(run),
                    _ => None,
                }) {
                    run.shown = *width;
                    continue;
                }
            }
            latest.retain(|other| other.key() != job.key());
            latest.push(job);
        }
        // Those whose code is here first, as others' may be a while coming
        // while a file opens
        latest.sort_by_key(|job| matches!(job, Job::Run(run) if run.chain.iter().any(|(id, _)| !hosted.code.contains_key(id))));
        for job in latest {
            let key = job.key().to_string();
            // Moving a node asks again each frame, and what it was a frame
            // ago would show it going back there once it's stopped
            if let Job::Run(run) = &job {
                let mut results = kept.lock().unwrap();
                if results.stale.remove(&key) {
                    results.end(&key, run.number);
                    drop(results);
                    drop(job);
                    let _ = messages.send(Msg::Skipped(key));
                    continue;
                }
            }
            let ran = matches!(job, Job::Run(_));
            let done = match job {
                Job::Run(run) => {
                    let (number, shown) = (run.number, run.shown);
                    #[cfg(test)]
                    let longest = run.width.max(run.height) as usize;
                    let done = one(&mut hosted, &fetch, &mut missing, &kept, run);
                    #[cfg(test)]
                    wait_while(|| (1..=longest).contains(&HELD_RUNNING.load(Ordering::SeqCst)));
                    let mut results = kept.lock().unwrap();
                    let current = results.end(&key, number);
                    let sent = done.map(|full| {
                        if !current {
                            return Ok(full);
                        }
                        results.put(&key, full);
                        results.send(&key, shown, 0)
                    });
                    drop(results);
                    image(sent, shown)
                }
                Job::Resize { key, width, gone } => {
                    let done = resize(&kept, &key, width, gone);
                    #[cfg(test)]
                    {
                        kept.lock().unwrap().answered += 1;
                    }
                    done
                }
            };
            match done {
                Ok(sent) => {
                    let _ = messages.send(sent.unwrap_or_else(|mut img| {
                        let uploads = kept.lock().unwrap().uploads.clone();
                        uploads.upload(&mut img);
                        Msg::Image(key, img, None)
                    }));
                    // Once it's sent, those before it, so no more than the
                    // latest is left as it is while runs keep coming
                    while ran && compress_one(&kept, true) {}
                }
                Err(error) => {
                    log::warn!("native renderer: effects of {key}: {error}");
                    trace(|| format!("effects of {key} failed: {error}"));
                    let _ = messages.send(Msg::Failed(key));
                }
            }
        }
    }
    hosted.rest();
}

fn one(hosted: &mut Hosted, fetch: &Fetch, missing: &mut HashMap<String, (String, Instant)>, kept: &Kept, mut job: Run) -> Result<Full, String> {
    hosted.get()?;
    let Hosted { host: Some(Ok(host)), code, .. } = hosted else { return Err("not set up".into()) };
    for (id, _) in &job.chain {
        if host.has(id) {
            continue;
        }
        if let Some(code) = code.get(id) {
            host.load(id, code)?;
            continue;
        }
        if let Some((error, _)) = missing.get(id).filter(|(_, at)| at.elapsed() < std::time::Duration::from_secs(10)) {
            return Err(error.clone());
        }
        let start = Instant::now();
        let fetched = fetch(id, job.tab.as_deref()).inspect_err(|error| {
            // Asked for again as soon as its tab's back
            if error != LEFT {
                missing.insert(id.clone(), (error.clone(), Instant::now()));
            }
        })?;
        host.load(id, &fetched)?;
        code.insert(id.clone(), fetched);
        trace(|| format!("effect {id} loaded {:.0}ms", start.elapsed().as_secs_f64() * 1000.0));
    }
    let chain: Vec<(String, String)> = job.chain.iter().map(|(id, params)| (id.clone(), params.to_string())).collect();
    #[cfg(test)]
    let _timed = super::span::alone("run effects");
    job.pixels = match job.drawn.take() {
        Some(drawn) => {
            let uploads = kept.lock().unwrap().uploads.clone();
            uploads.read(drawn).map_err(|error| format!("couldn't read what they run on: {error}"))?
        }
        None => vec![0; (job.width * job.height * 4) as usize],
    };
    let start = Instant::now();
    dump(&job, "in", &job.pixels);
    let from = Source { input: told_apart(&job.pixels), chain, width: job.width, height: job.height, scale: job.scale };
    let drawn = kept.lock().unwrap().drawn_from(&from);
    if let Some((data, from)) = drawn {
        trace(|| format!("effects {} {}x{} {:.1}ms as another's", job.key, job.width, job.height, start.elapsed().as_secs_f64() * 1000.0));
        return Ok(Full { data, from: Some(from), of: job.of, sent: (0, 0), width: job.width, height: job.height, scale: job.scale, used: 0 });
    }
    let chain = &from.chain;
    #[cfg(test)]
    RAN.fetch_add(1, Ordering::SeqCst);
    let pixels = host.run(&job.node, chain, std::mem::take(&mut job.pixels), job.width, job.height, job.scale, 0.0)?;
    let ran = start.elapsed();
    dump(&job, "out", &pixels);
    trace(|| format!("effects {} {}x{} {:.1}ms run={:.1} shown={:.0}", job.key, job.width, job.height, start.elapsed().as_secs_f64() * 1000.0, ran.as_secs_f64() * 1000.0, job.shown));
    let from = (!host.varies).then(|| Arc::new(from));
    Ok(Full { data: Pixels::Raw(pixels.into()), of: job.of.filter(|_| from.is_some()), from, sent: (0, 0), width: job.width, height: job.height, scale: job.scale, used: 0 })
}

/// Runs there have been on the GPU
#[cfg(test)]
pub static RAN: AtomicUsize = AtomicUsize::new(0);

/// 128 bits for `pixels` that no others have, but by a chance too small to
/// ever come. Two hashes of 64, each of them all, 16 bytes at a time as
/// wyhash has it, as the standard one takes a few milliseconds for each of
/// these, and they're run by the dozen
fn told_apart(pixels: &[u8]) -> [u64; 2] {
    const BY: [[u64; 2]; 2] = [[0xa076_1d64_78bd_642f, 0xe703_7ed1_a0b4_28db], [0x8ebc_6af0_9c88_c6e3, 0x5899_65cc_7537_4cc3]];
    let mixed = |a: u64, b: u64| {
        let product = a as u128 * b as u128;
        product as u64 ^ (product >> 64) as u64
    };
    let mut hashes = [pixels.len() as u64; 2];
    let mut add = |part: [u8; 16]| {
        let [a, b] = [0, 8].map(|at| u64::from_le_bytes(part[at..at + 8].try_into().unwrap()));
        for (hash, by) in hashes.iter_mut().zip(BY) {
            *hash = mixed(a ^ by[0], b ^ by[1] ^ *hash);
        }
    };
    let (parts, rest) = pixels.as_chunks::<16>();
    parts.iter().for_each(|part| add(*part));
    let mut last = [0; 16];
    last[..rest.len()].copy_from_slice(rest);
    add(last);
    hashes
}

/// Compresses one result left as it is, but the latest where `older`, if
/// there's one, and whether there was. Those that share it share what comes
fn compress_one(kept: &Kept, older: bool) -> bool {
    // Copied out, so what draws isn't held up while it's compressed
    let (pixels, used) = {
        let results = kept.lock().unwrap();
        let raw = results.kept.values().find_map(|full| match &full.data {
            Pixels::Raw(pixels) => Some((pixels.clone(), results.last_used(pixels))).filter(|(_, used)| !(older && *used == results.clock)),
            _ => None,
        });
        let Some(raw) = raw else { return false };
        raw
    };
    let compressed = Arc::new(lz4_flex::compress_prepend_size(&pixels));
    let mut results = kept.lock().unwrap();
    // Unless it's been used since
    if results.last_used(&pixels) == used {
        for full in results.kept.values_mut().filter(|full| full.data.is(&pixels)) {
            full.data = Pixels::Compressed(compressed.clone());
        }
    }
    true
}

/// Puts what's kept compressed in files, one at a time so what draws isn't
/// held up. What can't be stays in memory
fn put_away(kept: &Kept) {
    let mut compressed: Vec<Arc<Vec<u8>>> = Vec::new();
    for full in kept.lock().unwrap().kept.values() {
        match &full.data {
            Pixels::Compressed(bytes) if !compressed.iter().any(|other| Arc::ptr_eq(other, bytes)) => compressed.push(bytes.clone()),
            _ => {}
        }
    }
    for bytes in compressed {
        let put = match Put::new(&bytes) {
            Ok(put) => Arc::new(put),
            Err(error) => {
                log::warn!("native renderer: what effects drew stays in memory: {error}");
                return;
            }
        };
        // Unless it's gone or been run again since
        for full in kept.lock().unwrap().kept.values_mut().filter(|full| full.data.is(&bytes)) {
            full.data = Pixels::Put(put.clone());
        }
    }
}

/// What node `key`'s effects drew, as kept, for `width` pixels
fn resize(kept: &Kept, key: &str, width: f64, gone: u64) -> Result<Result<Msg, Img>, String> {
    let sent = {
        let mut results = kept.lock().unwrap();
        results.clock += 1;
        let used = results.clock;
        results.kept.get_mut(key).ok_or("not kept")?.used = used;
        results.send(key, width, gone)
    };
    image(Ok(sent), width)
}

/// What says others' image is to be had, or one made of what was drawn, for
/// `shown` pixels wide
fn image(sent: Result<Result<Full, Msg>, String>, shown: f64) -> Result<Result<Msg, Img>, String> {
    Ok(match sent? {
        Ok(full) => Err(full.image(shown)?),
        Err(shared) => Ok(shared),
    })
}

/// Times what effects drew, `width` by `height`, is halved to show `shown`
/// pixels wide
pub fn halvings((width, height): (u32, u32), shown: f64) -> u32 {
    let longest = width.max(height);
    super::run::halvings(longest, longest as f64 * shown * 1.25 / width.max(1) as f64)
}

/// Times it's halved further for that, kept `kept` pixels on its longer side.
/// An odd size is halved rounded up here and down on the GPU, so it's been
/// halved as many times as leave no more than that rounded down
pub fn halvings_left((width, height): (u32, u32), kept: u32, shown: f64) -> u32 {
    let longest = width.max(height);
    let made = (0..32).find(|&times| longest >> times <= kept).unwrap_or(0);
    halvings((width, height), shown).saturating_sub(made)
}

/// `pixels`, `width` by `height` at `scale` pixels a unit, smaller where
/// they show at `shown` pixels wide, filtered on premultiplied colors
pub(super) fn shrunk(pixels: &[u8], width: u32, height: u32, scale: f32, shown: f64) -> Result<Img, String> {
    if pixels.len() != (width * height * 4) as usize {
        return Err("wrong size".into());
    }
    let (mut kw, mut kh) = (width, height);
    let mut small: Option<Vec<u8>> = None;
    for _ in 0..halvings((width, height), shown) {
        if kw == 1 && kh == 1 {
            break;
        }
        let (half, hw, hh) = halve(small.as_deref().unwrap_or(pixels), kw, kh);
        (small, kw, kh) = (Some(half), hw, hh);
    }
    let data = small.map_or_else(|| Data::new_copy(pixels), Data::new_with_owner);
    let info = ImageInfo::new((kw as i32, kh as i32), ColorType::RGBA8888, AlphaType::Premul, None);
    let image = skia_safe::images::raster_from_data(&info, data, (kw * 4) as usize).ok_or("couldn't make the image")?;
    // A pixel to a pixel at its scale, so the last column and row, which the
    // box only partly covers, reach a little past it
    let area = Rect::from_wh(width as f32 / scale, height as f32 / scale);
    Ok(Img { image, original: (width, height), area: Some(area), opaque: false, stale: false, uploaded: None })
}

/// Premultiplied `pixels`, `width` by `height`, half the size, each pixel
/// the mean of those 2 by 2 under it, or of those there are at an odd edge
fn halve(pixels: &[u8], width: u32, height: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (width as usize, height as usize);
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; hw * hh * 4];
    for y in 0..hh {
        let rows = [y * 2, (y * 2 + 1).min(h - 1)];
        let rows = &rows[..if rows[0] == rows[1] { 1 } else { 2 }];
        // Those of 2 by 2, all but at an odd edge
        let whole = if rows.len() == 2 { w / 2 } else { 0 };
        let row = |row: usize| &pixels[row * w * 4..][..whole * 8];
        let (upper, lower) = (row(rows[0]), row(rows[rows.len() - 1]));
        super::texels::mean(upper, lower, &mut out[y * hw * 4..][..whole * 4], false);
        for x in whole..hw {
            let columns = [x * 2, (x * 2 + 1).min(w - 1)];
            let columns = &columns[..if columns[0] == columns[1] { 1 } else { 2 }];
            let n = (rows.len() * columns.len()) as u32;
            let mut sum = [0u32; 4];
            for &row in rows {
                for &column in columns {
                    let at = (row * w + column) * 4;
                    for (total, &value) in sum.iter_mut().zip(&pixels[at..at + 4]) {
                        *total += value as u32;
                    }
                }
            }
            let to = (y * hw + x) * 4;
            for (out, total) in out[to..to + 4].iter_mut().zip(sum) {
                *out = ((total + n / 2) / n) as u8;
            }
        }
    }
    (out, hw as u32, hh as u32)
}

/// Dev tools: with LIGMA_NATIVE_EFFECT_DUMP set to a folder, each run's
/// input and output go there as raw premultiplied RGBA, and its chain as JSON
fn dump(job: &Run, what: &str, pixels: &[u8]) {
    let Some(dir) = std::env::var_os("LIGMA_NATIVE_EFFECT_DUMP").filter(|_| super::dev()) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let name = job.key.replace([':', '>', ';'], "_");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{name}.{what}.rgba")), pixels);
    let chain: Vec<_> = job.chain.iter().map(|(id, params)| serde_json::json!([id, params])).collect();
    let _ = std::fs::write(dir.join(format!("{name}.json")), serde_json::json!({ "width": job.width, "height": job.height, "scale": job.scale, "chain": chain }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made smaller on the GPU from what came at any size, it's as big as it
    /// would come: from an odd size it was halved once more, and stayed blurry
    #[test]
    fn made_smaller_as_far_as_it_comes() {
        for longest in 1..4000 {
            for shown in [10.0, 60.0, 140.0, 330.0, 900.0, 2100.0] {
                let size = (longest, longest / 2 + 1);
                for closer in [1.0, 2.0, 5.0, 40.0] {
                    let came = (0..halvings(size, shown * closer)).fold(longest, |side, _| side.div_ceil(2));
                    let made = came >> halvings_left(size, came, shown);
                    let least = longest >> halvings(size, shown);
                    assert!((least..=least + 1).contains(&made), "{longest} at {shown} from {came} is {made}, not {least}");
                }
            }
        }
    }

    /// What many nodes share takes the memory of one, and goes for all of
    /// them once it's the longest unused
    #[test]
    fn shared_counts_once() {
        let mut results = Results::default();
        let put = |results: &mut Results, key: &str, data: &Pixels| results.put(key, Full { data: data.clone(), from: None, of: None, sent: (0, 0), width: 1, height: 1, scale: 1.0, used: 0 });
        let most = KEPT_BUDGET / 4;
        let drawn = |by: u8| Pixels::Compressed(Arc::new(vec![by; most]));
        put(&mut results, "first", &drawn(0));
        let shared = drawn(1);
        for node in 0..20 {
            put(&mut results, &format!("copy {node}"), &shared);
        }
        assert_eq!(results.count(), 21, "one went for the copies of another");
        put(&mut results, "copy 0", &shared);
        for by in 2..5 {
            put(&mut results, &format!("other {by}"), &drawn(by));
        }
        assert!(!results.has("first") && results.has("copy 0") && results.has("copy 19"), "the longest unused didn't go");
        put(&mut results, "last", &drawn(5));
        assert!((0..20).all(|node| !results.has(&format!("copy {node}"))), "some of the copies stayed");
        assert_eq!((results.count(), results.bytes()[0]), (4, KEPT_BUDGET));
    }

    /// What a page's nodes drew stays as they go, to come again as others:
    /// the page of a file recorded as it opened takes 32 MB, and what of that
    /// was past 16 was run again. Those still there keep theirs, and once
    /// it's been still long enough only those do
    #[test]
    fn a_page_of_them_stays() {
        let mut results = Results::default();
        const EACH: usize = 1 << 20;
        let here = 4;
        let all = KEPT_BUDGET / EACH;
        for by in 0..all {
            let from = Source { input: [by as u64, 0], chain: Vec::new(), width: 1, height: 1, scale: 1.0 };
            let data = Pixels::Compressed(Arc::new(vec![by as u8; EACH]));
            let key = if by < here { format!("here {by}") } else { format!("gone {by}") };
            results.put(&key, Full { data, from: Some(Arc::new(from)), of: None, sent: (0, 0), width: 1, height: 1, scale: 1.0, used: 0 });
        }
        results.part(|key| key.starts_with("gone"));
        assert_eq!((results.count(), results.bytes()[0] / EACH), (here, all), "some of what the page's nodes drew went with them");
        results.drop_gone();
        assert_eq!((results.count(), results.bytes()[0] / EACH), (here, here));
    }

    /// One bit off anywhere, or one byte longer, it's another
    #[test]
    fn pixels_told_apart() {
        let pixels: Vec<u8> = (0..1003u32).map(|at| (at * 7 % 251) as u8).collect();
        let mut seen = std::collections::HashSet::from([told_apart(&pixels), told_apart(&pixels[1..]), told_apart(&[&pixels[..], &[0]].concat())]);
        for bit in 0..pixels.len() * 8 {
            let mut other = pixels.clone();
            other[bit / 8] ^= 1 << (bit % 8);
            seen.insert(told_apart(&other));
        }
        let [first, second] = [0, 1].map(|part| seen.iter().map(|hash| hash[part]).collect::<std::collections::HashSet<_>>().len());
        assert_eq!([seen.len(), first, second], [pixels.len() * 8 + 3; 3]);
    }

    #[test]
    fn halves_odd_sizes_by_what_is_there() {
        // 3 by 1: the first two averaged, the last on its own
        let pixels = [10, 20, 30, 40, 30, 40, 50, 60, 200, 100, 0, 255];
        let (out, w, h) = halve(&pixels, 3, 1);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, vec![20, 30, 40, 50, 200, 100, 0, 255]);
        // 3 by 2: 2 by 2 averaged, and the 2 of the last column
        let pixels: Vec<u8> = [10u8, 21, 200, 30, 41, 101].iter().flat_map(|&v| [v, v, v, 255]).collect();
        assert_eq!(halve(&pixels, 3, 2), (vec![26, 26, 26, 255, 151, 151, 151, 255], 2, 1));
        let (out, w, h) = halve(&[7; 4 * 5 * 3], 5, 3);
        assert_eq!((w, h), (3, 2));
        assert!(out.iter().all(|&value| value == 7));
    }
}
