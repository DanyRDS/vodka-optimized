//! Opt-in benchmark collection. The render and flight threads only offer
//! bounded messages; the worker owns the session, aggregation and disk I/O.

mod report;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode { Off, Standard, Advanced }

impl Mode {
    pub fn from_env() -> Self {
        match std::env::var("LARP_PROFILE").as_deref() {
            Ok("standard") => Self::Standard,
            Ok("advanced") => Self::Advanced,
            _ => Self::Off,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Standard => "standard",
            Self::Advanced => "advanced",
        }
    }
}

pub struct Metadata {
    pub upstream: &'static str,
    pub build: &'static str,
    pub commit: Option<&'static str>,
    pub game: Option<&'static str>,
    pub console: &'static str,
}

struct Runtime {
    mode: Mode,
    sender: SyncSender<Event>,
    key: i32,
    // A key release (or lost focus) rearms the edge.
    down: AtomicBool,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static PHASE: AtomicU8 = AtomicU8::new(0);
static TOGGLE: AtomicBool = AtomicBool::new(false);
static SESSION: AtomicU64 = AtomicU64::new(0);
static FRAME: AtomicU64 = AtomicU64::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);
static GENERATED: AtomicU64 = AtomicU64::new(0);
static GENERATED_KNOWN: AtomicBool = AtomicBool::new(false);
static SEEN_LISTS: AtomicU64 = AtomicU64::new(0);
static SAMPLED_LISTS: AtomicU64 = AtomicU64::new(0);
static LANDED_LISTS: AtomicU64 = AtomicU64::new(0);
static FULL_MARKS: AtomicU64 = AtomicU64::new(0);
static FAILED_QUERIES: AtomicU64 = AtomicU64::new(0);
static HEAPS: AtomicUsize = AtomicUsize::new(0);
static EVERY: AtomicU64 = AtomicU64::new(4);
const MAX_HEAPS: usize = 256;
const MAILBOX: usize = 256;

#[derive(Clone, Copy)]
struct Options {
    mode: Mode,
    duration: Duration,
    warmup: Duration,
    every: u64,
}

fn number(key: &str, default: u64, min: u64, max: u64) -> u64 {
    std::env::var(key).ok().and_then(|s| s.parse::<u64>().ok())
        .filter(|v| (min..=max).contains(v)).unwrap_or(default)
}

pub fn configure(mode: Mode, profile: PathBuf, metadata: Metadata) {
    if mode == Mode::Off || RUNTIME.get().is_some() {
        return;
    }
    let options = Options {
        mode,
        duration: Duration::from_secs(number("LARP_PROFILE_SECONDS", 60, 1, 300)),
        warmup: Duration::from_secs(number("LARP_PROFILE_WARMUP", 5, 0, 60)),
        every: number("LARP_PROFILE_SAMPLE_EVERY", 4, 1, 128),
    };
    EVERY.store(options.every, Relaxed);
    let key = 0x70 + number("LARP_PROFILE_KEY", 11, 1, 12) as i32 - 1;
    let (sender, receiver) = mpsc::sync_channel(MAILBOX);
    let worker = std::thread::Builder::new().name("vodka-profile-export".into())
        .spawn(move || worker(receiver, profile, metadata, options));
    if let Err(error) = worker {
        tracing::warn!("performance profiler could not start: {error}");
        return;
    }
    let _ = RUNTIME.set(Runtime { mode, sender, key, down: AtomicBool::new(false) });
}

#[inline]
pub(crate) fn advanced() -> bool {
    RUNTIME.get().is_some_and(|profile| profile.mode == Mode::Advanced)
}

pub(crate) fn status() -> Option<&'static str> {
    RUNTIME.get()?;
    Some(match PHASE.load(Relaxed) {
        1 => "Warming up",
        2 => "Recording",
        3 => "Saving",
        4 => "Saved",
        5 => "Save failed",
        _ => "Ready",
    })
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
}

pub(crate) fn frame(now: Instant, foreground: impl FnOnce() -> bool) {
    let Some(runtime) = RUNTIME.get() else { return };
    // SAFETY: queries global keyboard state without consuming the key.
    let pressed = |key| unsafe { GetAsyncKeyState(key) } < 0;
    let down = pressed(0x11) && pressed(0x10) && pressed(runtime.key) && foreground();
    if down && !runtime.down.swap(down, Relaxed) {
        TOGGLE.store(true, Relaxed);
        offer(Event::Wake);
    } else if !down {
        runtime.down.store(false, Relaxed);
    }
    let session = SESSION.load(Acquire);
    if session != 0 {
        let seq = FRAME.fetch_add(1, Relaxed);
        offer(Event::Frame { session, seq, now });
    }
}

pub(crate) fn generated(count: u64) {
    if SESSION.load(Acquire) != 0 {
        GENERATED_KNOWN.store(true, Relaxed);
        GENERATED.fetch_add(count, Relaxed);
    }
}

pub(crate) fn recording() -> bool {
    SESSION.load(Acquire) != 0
}

pub(crate) fn gpu_session() -> u64 {
    if advanced() { SESSION.load(Acquire) } else { 0 }
}

/// Called once when a recording first reaches an existing card zone.
pub(crate) fn select_list(session: u64) -> bool {
    if session == 0 {
        return false;
    }
    let keep = SEEN_LISTS.fetch_add(1, Relaxed).is_multiple_of(EVERY.load(Relaxed));
    if keep {
        SAMPLED_LISTS.fetch_add(1, Relaxed);
    }
    keep
}

pub(crate) struct QuerySlot;

impl QuerySlot {
    pub(crate) fn take() -> Option<Self> {
        HEAPS.fetch_update(Relaxed, Relaxed, |count| (count < MAX_HEAPS).then_some(count + 1)).ok()?;
        Some(Self)
    }
}

impl Drop for QuerySlot {
    fn drop(&mut self) { HEAPS.fetch_sub(1, Relaxed); }
}

pub(crate) fn missed_query(session: u64) {
    if SESSION.load(Acquire) == session { FAILED_QUERIES.fetch_add(1, Relaxed); }
}
pub(crate) fn full_mark(session: u64) {
    if SESSION.load(Acquire) == session { FULL_MARKS.fetch_add(1, Relaxed); }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Label {
    pub(crate) category: &'static str,
    pub(crate) pipeline: Option<u64>,
    pub(crate) shaders: Option<std::sync::Arc<str>>,
    pub(crate) rt_evidence: bool,
}

impl Label {
    pub(crate) const fn own(name: &'static str) -> Self {
        Self { category: name, pipeline: None, shaders: None, rt_evidence: false }
    }

    pub(crate) fn pipeline(pipeline: &crate::pipeline::host::HostPipeline) -> Self {
        use std::sync::Arc;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = *pipeline.profile_id.get_or_init(|| NEXT.fetch_add(1, Relaxed));
        let shaders = pipeline.profile_shaders.get_or_init(|| {
            let stages = pipeline.stages.iter().take(8).map(|stage| {
                let hash = &stage.shader.hash;
                let hash = if hash.len() <= 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    hash.as_str()
                } else {
                    "unknown"
                };
                let origin = if stage.profile_replaced { "replacement" } else { "original" };
                format!("{}:{hash}:{origin}", stage.shader.stage)
            }).collect::<Vec<_>>();
            Arc::<str>::from(stages.join(" "))
        });
        Self {
            category: if pipeline.compute { "compute pipeline" } else if pipeline.mesh { "mesh pipeline" } else { "raster pipeline" },
            pipeline: Some(id),
            shaders: Some(shaders.clone()),
            rt_evidence: pipeline.stages.iter().any(|s| s.walks_listed || s.heap_structures),
        }
    }
}

pub(crate) struct GpuSpan {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) label: Label,
}

pub(crate) fn gpu(session: u64, queue: usize, hz: u64, spans: Vec<GpuSpan>, unavailable: usize) {
    if session != 0 && SESSION.load(Acquire) == session {
        LANDED_LISTS.fetch_add(1, Relaxed);
        offer(Event::Gpu { session, queue, hz, spans, unavailable });
    }
}

pub(crate) struct Window {
    pub(crate) now: Instant,
    pub(crate) seconds: f64,
    pub(crate) frames: u64,
    pub(crate) prep_ms: f64,
    pub(crate) wait_ms: f64,
    pub(crate) copied_bytes: u64,
    pub(crate) queued_busy: Option<f64>,
    pub(crate) dimensions: Option<[u32; 4]>,
}

struct Memory {
    sampled_at: Instant,
    shared: Option<(u64, u64)>,
    budget: Option<u64>,
    usage: Option<u64>,
    free_heaps: u64,
    streamed_free: u64,
    pressure: u32,
    pools: Vec<(&'static str, u64, u64)>,
    process_working_set: Option<u64>,
}

fn working_set() -> Option<u64> {
    use windows_sys::Win32::System::{ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS}, Threading::GetCurrentProcess};
    // SAFETY: output points to a valid counters struct; this reads our own process.
    unsafe {
        let mut info: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        info.cb = std::mem::size_of_val(&info) as u32;
        let size = info.cb;
        (K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, size) != 0)
            .then_some(info.WorkingSetSize as u64)
    }
}

pub(crate) fn window(values: Window) {
    let session = SESSION.load(Acquire);
    if session == 0 {
        return;
    }
    offer(Event::Window { session, values });
}

fn sample_memory() -> Memory {
    let sampled_at = Instant::now();
    let [local, shared] = crate::host::host().map_or([None, None], |host| host.profile_video_memory());
    let account = crate::hostmem::now();
    Memory {
        sampled_at,
        shared,
        budget: local.map(|(budget, _)| budget),
        usage: local.map(|(_, usage)| usage),
        free_heaps: account.free[0],
        streamed_free: account.streamed_free,
        pressure: crate::cardmem::pressure_level(),
        pools: crate::hostmem::POOLS.iter().zip(account.pools)
            .map(|(pool, [local, nonlocal])| (pool.name(), local, nonlocal)).collect(),
        process_working_set: working_set(),
    }
}

enum Event {
    Wake,
    Frame { session: u64, seq: u64, now: Instant },
    Gpu { session: u64, queue: usize, hz: u64, spans: Vec<GpuSpan>, unavailable: usize },
    Window { session: u64, values: Window },
}

fn offer(event: Event) {
    if let Some(runtime) = RUNTIME.get()
        && let Err(TrySendError::Full(event)) = runtime.sender.try_send(event)
        && !matches!(event, Event::Wake)
    {
        LOST.fetch_add(1, Relaxed);
    }
}

#[derive(Default)]
struct Counters {
    lost: u64,
    seen: u64,
    sampled: u64,
    landed: u64,
    full: u64,
    failed: u64,
    generated: Option<u64>,
    rendered: u64,
}

impl Counters {
    fn read() -> Self {
        Self {
            lost: LOST.load(Relaxed),
            seen: SEEN_LISTS.load(Relaxed),
            sampled: SAMPLED_LISTS.load(Relaxed),
            landed: LANDED_LISTS.load(Relaxed),
            full: FULL_MARKS.load(Relaxed),
            failed: FAILED_QUERIES.load(Relaxed),
            rendered: FRAME.load(Relaxed),
            generated: GENERATED_KNOWN.load(Relaxed).then(|| GENERATED.load(Relaxed)),
        }
    }

    fn reset() {
        for count in [&FRAME, &LOST, &SEEN_LISTS, &SAMPLED_LISTS, &LANDED_LISTS, &FULL_MARKS, &FAILED_QUERIES, &GENERATED] {
            count.store(0, Relaxed);
        }
        GENERATED_KNOWN.store(false, Relaxed);
    }
}

fn worker(receiver: Receiver<Event>, root: PathBuf, metadata: Metadata, options: Options) {
    let (mut warm, mut active, mut id) = (None, None::<report::Session>, 0);
    loop {
        let interval = if warm.is_none() && active.is_none() { 1000 } else { 20 };
        let message = receiver.recv_timeout(Duration::from_millis(interval));
        let now = Instant::now();
        let toggle = TOGGLE.swap(false, Relaxed);
        if let Some(session) = active.as_mut() {
            if let Ok(event) = message {
                session.add(event);
            }
            if toggle || now.duration_since(session.start) >= options.duration {
                SESSION.store(0, Release);
                PHASE.store(3, Relaxed);
                let mut done = active.take().expect("active session");
                // Already offered events may still be in the bounded mailbox.
                // Never wait for additional GPU work to arrive.
                for event in receiver.try_iter().take(MAILBOX) {
                    done.add(event);
                }
                let counters = Counters::read();
                match done.save(&root, &metadata, options, now, toggle, counters) {
                    Ok(()) => {
                        PHASE.store(4, Relaxed);
                        tracing::info!("performance benchmark saved in the Optimized profile");
                    }
                    Err(_) => {
                        PHASE.store(5, Relaxed);
                        tracing::warn!("performance benchmark could not be saved in the Optimized profile");
                    }
                }
            }
        } else if toggle {
            if warm.take().is_some() {
                PHASE.store(0, Relaxed);
            } else {
                warm = Some(now + options.warmup);
                PHASE.store(1, Relaxed);
            }
        } else if warm.is_some_and(|until| now >= until) {
            warm = None;
            id += 1;
            Counters::reset();
            active = Some(report::Session::new(id, now));
            SESSION.store(id, Release);
            PHASE.store(2, Relaxed);
        }
    }
}

#[test]
fn off_does_not_initialize_a_recorder() {
    configure(Mode::Off, PathBuf::new(), Metadata {
        upstream: "0.7.1", build: "test", commit: None, game: None, console: "series-x",
    });
    assert!(RUNTIME.get().is_none());
    assert!(!advanced());
    assert_eq!(gpu_session(), 0);
    assert!(!recording());
}
