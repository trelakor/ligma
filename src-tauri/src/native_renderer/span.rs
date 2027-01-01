//! Where a slow pass of the render loop spent its time, while tracing:
//! steps time themselves as named spans, nested as they're called, and a
//! pass that's slow is traced as a tree of them, which needs no symbols, so
//! it works in release builds too

use std::cell::RefCell;
use std::fmt::Write;
use std::time::{Duration, Instant};

struct Node {
    name: &'static str,
    took: Duration,
    count: u32,
    /// Of the processor, those within it too
    #[cfg(test)]
    cycles: u64,
    children: Vec<usize>,
}

struct Pass {
    began: Instant,
    nodes: Vec<Node>,
    open: Vec<usize>,
    generation: u64,
}

thread_local! {
    static PASS: RefCell<Option<Pass>> = const { RefCell::new(None) };
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Times its step till dropped, when a pass is being timed on this thread
pub struct Span(Option<(usize, u64, Instant)>, #[cfg(test)] u64);

/// Cycles of the processor this thread has had, which go on only while it runs
#[cfg(test)]
pub fn cycles() -> u64 {
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryThreadCycleTime(thread: windows::Win32::Foundation::HANDLE, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    unsafe { QueryThreadCycleTime(windows::Win32::System::Threading::GetCurrentThread(), &mut cycles) };
    cycles
}

pub fn span(name: &'static str) -> Span {
    PASS.with(|pass| {
        let mut pass = pass.borrow_mut();
        let Some(pass) = pass.as_mut() else { return Span(None, #[cfg(test)] 0) };
        let parent = pass.open.last().copied().unwrap_or(0);
        // Called again under the same parent, it adds to the same node
        let found = pass.nodes[parent].children.iter().copied().find(|&child| pass.nodes[child].name == name);
        let index = found.unwrap_or_else(|| {
            pass.nodes.push(Node { name, took: Duration::ZERO, count: 0, #[cfg(test)] cycles: 0, children: Vec::new() });
            let index = pass.nodes.len() - 1;
            pass.nodes[parent].children.push(index);
            index
        });
        pass.open.push(index);
        Span(Some((index, pass.generation, Instant::now())), #[cfg(test)] cycles())
    })
}

impl Drop for Span {
    fn drop(&mut self) {
        let Some((index, generation, at)) = self.0 else { return };
        let took = at.elapsed();
        #[cfg(test)]
        let ran = cycles() - self.1;
        PASS.with(|pass| {
            let mut pass = pass.borrow_mut();
            let Some(pass) = pass.as_mut().filter(|pass| pass.generation == generation) else { return };
            let node = &mut pass.nodes[index];
            node.took += took;
            #[cfg(test)]
            {
                node.cycles += ran;
            }
            node.count += 1;
            if let Some(at) = pass.open.iter().rposition(|&open| open == index) {
                pass.open.truncate(at);
            }
        });
    }
}

/// Starts timing a pass on this thread
pub fn begin() {
    let generation = GENERATION.with(|counter| {
        counter.set(counter.get() + 1);
        counter.get()
    });
    PASS.with(|pass| {
        *pass.borrow_mut() = Some(Pass {
            began: Instant::now(),
            nodes: vec![Node { name: "pass", took: Duration::ZERO, count: 1, #[cfg(test)] cycles: cycles(), children: Vec::new() }],
            open: Vec::new(),
            generation,
        });
    });
}

/// A pass as a bench takes it in: when it began, how long it was busy, how
/// long each step took past those within it, and all of it as traced
#[cfg(test)]
#[derive(Clone)]
pub struct Timed {
    /// The thread's name
    pub thread: String,
    pub began: Instant,
    pub took: Duration,
    pub steps: Vec<(&'static str, Duration)>,
    /// Of the processor in each of those
    pub cycles: Vec<u64>,
    pub tree: String,
}

/// Every pass, while a bench watches
#[cfg(test)]
pub static PASSES: std::sync::Mutex<Option<Vec<Timed>>> = std::sync::Mutex::new(None);

/// Whether a bench wants passes timed
pub fn watched() -> bool {
    #[cfg(test)]
    return PASSES.lock().unwrap().is_some();
    #[cfg(not(test))]
    false
}

/// Times what a thread without passes does till dropped, as one named
/// `name`, while a bench watches
#[cfg(test)]
pub struct Alone(Option<Span>);

#[cfg(test)]
pub fn alone(name: &'static str) -> Alone {
    Alone(watched().then(|| {
        begin();
        span(name)
    }))
}

#[cfg(test)]
impl Drop for Alone {
    fn drop(&mut self) {
        if self.0.take().is_some() {
            end(Duration::ZERO, Duration::ZERO);
        }
    }
}

/// Times work just handed to the GPU, till `value` on `fence`, as a pass of
/// a thread called `name`, while a bench watches
#[cfg(test)]
pub fn on_gpu(name: &'static str, fence: &windows::Win32::Graphics::Direct3D12::ID3D12Fence, value: u64) {
    use std::sync::mpsc::{channel, Sender};
    struct Waited(windows::Win32::Graphics::Direct3D12::ID3D12Fence, u64, Instant);
    // Fences are free-threaded
    unsafe impl Send for Waited {}
    static WAITERS: std::sync::Mutex<Vec<(&'static str, Sender<Waited>)>> = std::sync::Mutex::new(Vec::new());
    if !watched() {
        return;
    }
    let mut waiters = WAITERS.lock().unwrap();
    if !waiters.iter().any(|(waiter, _)| *waiter == name) {
        let (send, works) = channel::<Waited>();
        std::thread::spawn(move || {
            while let Ok(work) = works.recv() {
                let Waited(fence, value, began) = work;
                let _ = unsafe { fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()) };
                let took = began.elapsed();
                if let Some(passes) = PASSES.lock().unwrap().as_mut() {
                    passes.push(Timed { thread: name.into(), began, took, steps: vec![(name, took)], cycles: vec![0], tree: format!("{:.1}", took.as_secs_f64() * 1000.0) });
                }
            }
        });
        waiters.push((name, send));
    }
    let _ = waiters.iter().find(|(waiter, _)| *waiter == name).unwrap().1.send(Waited(fence.clone(), value, Instant::now()));
}

/// Ends the pass, and how long it was busy, all but `idle`, with where
/// that went: steps of at least `least` and what their children don't
/// account for
pub fn end(least: Duration, idle: Duration) -> Option<(Duration, String)> {
    let mut pass = PASS.with(|pass| pass.borrow_mut().take())?;
    pass.nodes[0].took = pass.began.elapsed().saturating_sub(idle);
    let mut out = String::new();
    write_node(&pass.nodes, 0, least, &mut out);
    #[cfg(test)]
    if let Some(passes) = PASSES.lock().unwrap().as_mut() {
        let within = |node: &Node| node.children.iter().map(|&child| pass.nodes[child].took).sum::<Duration>();
        let steps = pass.nodes.iter().map(|node| (node.name, node.took.saturating_sub(within(node)))).collect();
        pass.nodes[0].cycles = cycles() - pass.nodes[0].cycles;
        let ran = pass.nodes.iter().map(|node| node.cycles.saturating_sub(node.children.iter().map(|&child| pass.nodes[child].cycles).sum())).collect();
        let thread = std::thread::current().name().unwrap_or_default().to_string();
        passes.push(Timed { thread, began: pass.began, took: pass.nodes[0].took, steps, cycles: ran, tree: out.clone() });
    }
    Some((pass.nodes[0].took, out))
}

fn write_node(nodes: &[Node], index: usize, least: Duration, out: &mut String) {
    let node = &nodes[index];
    let ms = |took: Duration| took.as_secs_f64() * 1000.0;
    let _ = write!(out, "{} {:.0}", node.name, ms(node.took));
    if node.count > 1 {
        let _ = write!(out, "x{}", node.count);
    }
    let mut children: Vec<usize> = node.children.iter().copied().filter(|&child| nodes[child].took >= least).collect();
    if children.is_empty() {
        return;
    }
    children.sort_by_key(|&child| std::cmp::Reverse(nodes[child].took));
    let counted: Duration = node.children.iter().map(|&child| nodes[child].took).sum();
    out.push_str(" [");
    for (at, &child) in children.iter().enumerate() {
        if at > 0 {
            out.push_str(", ");
        }
        write_node(nodes, child, least, out);
    }
    // Time spent in this step itself or in steps not timed
    let rest = node.took.saturating_sub(counted);
    if rest >= least {
        let _ = write!(out, ", untimed {:.0}", ms(rest));
    }
    out.push(']');
}
