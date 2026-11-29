//! Homeview extension: per-frame measuring for `homeview --bench`.
//!
//! Off unless [`enable`] has been called. While off, every call here is one relaxed atomic
//! load and a branch, so the renderer runs as before and draws exactly the same pictures.
//! While on, the time spent in each phase of a frame and the number of render passes and
//! draw calls are added up, and every presented frame becomes one [`Frame`] that the
//! benchmark collects with [`take`].
//!
//! The application adds its own phases (update, view, layout, draw) and its own passes
//! through the same functions, so one frame record holds everything.
//!
//! See `PATCH.md` at the root of this crate for every line that differs from iced_wgpu 0.13.5.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ON: AtomicBool = AtomicBool::new(false);
static PASSES: AtomicU32 = AtomicU32::new(0);
static DRAWS: AtomicU32 = AtomicU32::new(0);
static UPLOADS: AtomicU32 = AtomicU32::new(0);
static MOVING: AtomicBool = AtomicBool::new(false);
static GPU_SYNC: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State::new());

/// The parts a frame's time is split into, in the order they happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The application handling messages.
    Update,
    /// The application building its widget tree.
    View,
    /// Matching the new widget tree against the old one's state.
    Diff,
    /// Working out sizes and positions.
    Layout,
    /// Widgets handling events, including the redraw event that drives animations.
    Events,
    /// Widgets recording what to draw.
    Draw,
    /// Waiting for the window to hand out the next picture to draw into.
    Acquire,
    /// Preparing text for the graphics chip: shaping, glyph atlas, vertex data.
    Text,
    /// Preparing rectangles (quads).
    Quads,
    /// Preparing meshes (shapes drawn from triangles).
    Meshes,
    /// Preparing images: decoding and uploading to the atlas.
    Images,
    /// Preparing custom primitives (Homeview's own passes).
    Primitives,
    /// Recording the render passes into the command buffer.
    Encode,
    /// Handing the commands to the graphics chip.
    Submit,
    /// Handing the finished picture to the window.
    Present,
    /// Waiting for the graphics chip to finish this frame's work. Only with
    /// [`enable_gpu_sync`]; otherwise a frame's chip time shows up later, in the acquire of
    /// a following frame.
    Gpu,
}

impl Phase {
    pub const ALL: [Phase; 16] = [
        Phase::Update,
        Phase::View,
        Phase::Diff,
        Phase::Layout,
        Phase::Events,
        Phase::Draw,
        Phase::Acquire,
        Phase::Text,
        Phase::Quads,
        Phase::Meshes,
        Phase::Images,
        Phase::Primitives,
        Phase::Encode,
        Phase::Submit,
        Phase::Present,
        Phase::Gpu,
    ];

    /// A short name, for tables and JSON keys.
    pub fn name(self) -> &'static str {
        match self {
            Phase::Update => "update",
            Phase::View => "view",
            Phase::Diff => "diff",
            Phase::Layout => "layout",
            Phase::Events => "events",
            Phase::Draw => "draw",
            Phase::Acquire => "acquire",
            Phase::Text => "text",
            Phase::Quads => "quads",
            Phase::Meshes => "meshes",
            Phase::Images => "images",
            Phase::Primitives => "primitives",
            Phase::Encode => "encode",
            Phase::Submit => "submit",
            Phase::Present => "present",
            Phase::Gpu => "gpu",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// One presented frame.
#[derive(Debug, Clone)]
pub struct Frame {
    /// When the picture was handed to the window.
    pub at: Instant,
    /// Microseconds spent in each [`Phase`], indexed as [`Phase::ALL`], since the frame
    /// before.
    pub micros: [u32; 16],
    /// Render passes begun for this frame.
    pub passes: u32,
    /// Draw calls recorded for this frame.
    pub draws: u32,
    /// Buffer writes and texture copies recorded for this frame (see [`upload`]).
    pub uploads: u32,
    /// Something was moving (a transition under way) in this frame.
    pub moving: bool,
    /// The messages handled since the frame before, shortened.
    pub messages: Vec<String>,
    /// How many passes of each kind (by label) the frame had.
    pub pass_kinds: Vec<(&'static str, u32)>,
}

impl Frame {
    pub fn micros(&self, phase: Phase) -> u32 {
        self.micros[phase.index()]
    }
}

struct State {
    micros: [u32; 16],
    messages: Vec<String>,
    kinds: Vec<(&'static str, u32)>,
    frames: Vec<Frame>,
}

impl State {
    const fn new() -> Self {
        Self {
            micros: [0; 16],
            messages: Vec::new(),
            kinds: Vec::new(),
            frames: Vec::new(),
        }
    }
}

/// Starts measuring. There is no way back: a benchmark run measures until it exits.
pub fn enable() {
    ON.store(true, Ordering::Relaxed);
}

/// After each frame is submitted, waits until the graphics chip has finished it, and counts
/// the wait as [`Phase::Gpu`]. This gives every frame its own chip time, at the price of no
/// longer overlapping one frame's drawing with the next frame's preparation: frames come
/// slower than without it. For measuring only.
pub fn enable_gpu_sync() {
    GPU_SYNC.store(true, Ordering::Relaxed);
}

#[inline]
pub(crate) fn gpu_sync() -> bool {
    is_on() && GPU_SYNC.load(Ordering::Relaxed)
}

#[inline]
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// A render pass has been begun.
#[inline]
pub fn pass() {
    pass_named("unnamed");
}

/// A render pass of the kind `kind` (its label) has been begun. Frames list how many of each
/// kind they had, which says who owns the passes.
#[inline]
pub fn pass_named(kind: &'static str) {
    if !is_on() {
        return;
    }
    let _ = PASSES.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut state) = STATE.lock() {
        match state.kinds.iter_mut().find(|(name, _)| *name == kind) {
            Some((_, count)) => *count += 1,
            None => state.kinds.push((kind, 1)),
        }
    }
}

/// A draw call has been recorded.
#[inline]
pub fn draw() {
    if is_on() {
        let _ = DRAWS.fetch_add(1, Ordering::Relaxed);
    }
}

/// A buffer write or texture copy has been recorded. On V3D 4.2 each one is a job of its
/// own for the graphics chip. Writes made inside glyphon (text) are not seen here.
#[inline]
pub fn upload() {
    if is_on() {
        let _ = UPLOADS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Something that moves on its own was drawn in this frame.
#[inline]
pub fn moving() {
    if is_on() {
        MOVING.store(true, Ordering::Relaxed);
    }
}

/// The time now when measuring, to be passed to [`finish`]; `None` when off.
#[inline]
pub fn start() -> Option<Instant> {
    is_on().then(Instant::now)
}

/// Adds the time since `started` to `phase` of the frame being made.
#[inline]
pub fn finish(phase: Phase, started: Option<Instant>) {
    if let Some(started) = started {
        add(phase, started.elapsed());
    }
}

/// Adds `spent` to `phase` of the frame being made.
pub fn add(phase: Phase, spent: Duration) {
    if !is_on() {
        return;
    }
    if let Ok(mut state) = STATE.lock() {
        let micros = u32::try_from(spent.as_micros()).unwrap_or(u32::MAX);
        let slot = &mut state.micros[phase.index()];
        *slot = slot.saturating_add(micros);
    }
}

/// A message has been handled; it is listed with the frame it ends up in.
pub fn message(name: String) {
    if !is_on() {
        return;
    }
    if let Ok(mut state) = STATE.lock() {
        // A flood of messages in one frame says enough after a few dozen.
        if state.messages.len() < 64 {
            state.messages.push(name);
        }
    }
}

/// The picture has been handed to the window: closes the frame record.
pub(crate) fn presented() {
    if !is_on() {
        return;
    }
    let at = Instant::now();
    let passes = PASSES.swap(0, Ordering::Relaxed);
    let draws = DRAWS.swap(0, Ordering::Relaxed);
    let uploads = UPLOADS.swap(0, Ordering::Relaxed);
    let moving = MOVING.swap(false, Ordering::Relaxed);
    if let Ok(mut state) = STATE.lock() {
        let micros = std::mem::take(&mut state.micros);
        let messages = std::mem::take(&mut state.messages);
        let pass_kinds = std::mem::take(&mut state.kinds);
        state.frames.push(Frame {
            at,
            micros,
            passes,
            draws,
            uploads,
            moving,
            messages,
            pass_kinds,
        });
    }
}

/// The frames presented since the last call.
pub fn take() -> Vec<Frame> {
    STATE
        .lock()
        .map(|mut state| std::mem::take(&mut state.frames))
        .unwrap_or_default()
}

static ADAPTER: Mutex<Option<(String, String)>> = Mutex::new(None);
static SURFACE: Mutex<Option<String>> = Mutex::new(None);

/// Notes the graphics adapter and backend in use. Called once, when the device is made,
/// whether or not anything is measured: it costs a few small strings.
pub(crate) fn set_adapter(name: String, backend: String) {
    if let Ok(mut adapter) = ADAPTER.lock() {
        *adapter = Some((name, backend));
    }
}

/// Notes the window surface: size, format and present mode. Called whenever it is
/// configured.
pub(crate) fn set_surface(surface: String) {
    if let Ok(mut slot) = SURFACE.lock() {
        *slot = Some(surface);
    }
}

/// The adapter's name and the backend, once the device has been made.
pub fn adapter() -> Option<(String, String)> {
    ADAPTER.lock().ok().and_then(|adapter| adapter.clone())
}

/// The window surface as last configured.
pub fn surface() -> Option<String> {
    SURFACE.lock().ok().and_then(|surface| surface.clone())
}
