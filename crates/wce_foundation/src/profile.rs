//! Scope timers for finding hot paths: `wce_prof!("name")` times the rest of the enclosing block into a named slot (total time, calls,
//! worst call). A slot is registered once per call site and updated with relaxed atomics, so scopes can sit in worker threads.
//! [`report`] prints the slots sorted by total time. A few ns per scope, always compiled in.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

/// The times of one name.
#[derive(Debug, Default)]
pub struct Slot {
    pub name: &'static str,
    pub ns: AtomicU64,
    pub calls: AtomicU64,
    pub worst: AtomicU64,

    /// `ns` when the last frame ended, and the time of the slowest frame ([`end_frame`]).
    frame_start: AtomicU64,
    slowest: AtomicU64,
}

/// The slowest frame's time since the last [`reset`] (ns).
static SLOWEST: AtomicU64 = AtomicU64::new(0);

static SLOTS: LazyLock<Mutex<Vec<&'static Slot>>> = LazyLock::new(Default::default);

/// The slot of a name, registered on first use. Slots live for the whole process.
pub fn slot(name: &'static str) -> &'static Slot {
    let mut slots = SLOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(slot) = slots.iter().find(|slot| slot.name == name) {
        return slot;
    }

    let slot: &'static Slot = Box::leak(Box::new(Slot { name, ..Default::default() }));
    slots.push(slot);
    slot
}

/// Times its own life into a slot.
pub struct Scope {
    slot: &'static Slot,
    start: Instant,
}

impl Scope {
    pub fn new(slot: &'static Slot) -> Self {
        Self { slot, start: Instant::now() }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let ns = u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.slot.ns.fetch_add(ns, Ordering::Relaxed);
        self.slot.calls.fetch_add(1, Ordering::Relaxed);
        self.slot.worst.fetch_max(ns, Ordering::Relaxed);
    }
}

/// Times the rest of the enclosing block into the slot of a name.
#[macro_export]
macro_rules! wce_prof {
    ($name:expr) => {
        let _wce_prof_scope = {
            static SLOT: ::std::sync::OnceLock<&'static $crate::profile::Slot> = ::std::sync::OnceLock::new();
            $crate::profile::Scope::new(SLOT.get_or_init(|| $crate::profile::slot($name)))
        };
    };
}

/// The end of a frame that took `ms`: when it is the slowest since the last [`reset`], what each slot took in it is kept
/// ([`slowest_frame`]). A mean says nothing about a stutter; this names what the slow frame did.
pub fn end_frame(ms: f64) {
    let ns = (ms * 1e6) as u64;
    let slowest = SLOWEST.fetch_max(ns, Ordering::Relaxed) < ns;
    for slot in SLOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter() {
        let now = slot.ns.load(Ordering::Relaxed);
        let before = slot.frame_start.swap(now, Ordering::Relaxed);
        if slowest {
            slot.slowest.store(now.saturating_sub(before), Ordering::Relaxed);
        }
    }
}

/// What the slots took in the slowest frame since the last [`reset`]: a line of names and ms, those of at least `min_ms`, the slowest
/// first.
pub fn slowest_frame(min_ms: f64) -> String {
    let slots = SLOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let mut slots = slots.iter().map(|s| (s.slowest.load(Ordering::Relaxed) as f64 * 1e-6, s.name)).collect::<Vec<_>>();
    slots.retain(|s| s.0 >= min_ms);
    slots.sort_by(|a, b| b.0.total_cmp(&a.0));
    let parts = slots.iter().map(|(ms, name)| format!("{name} {ms:.2}")).collect::<Vec<_>>();
    format!("  slowest frame {:.2} ms: {}\n", SLOWEST.load(Ordering::Relaxed) as f64 * 1e-6, parts.join(", "))
}

/// Zeroes every slot.
pub fn reset() {
    SLOWEST.store(0, Ordering::Relaxed);
    for slot in SLOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter() {
        slot.ns.store(0, Ordering::Relaxed);
        slot.calls.store(0, Ordering::Relaxed);
        slot.worst.store(0, Ordering::Relaxed);
        slot.frame_start.store(0, Ordering::Relaxed);
        slot.slowest.store(0, Ordering::Relaxed);
    }
}

/// One line per slot with calls and at least `min_ms` in total, the slowest first.
pub fn report(reset_after: bool, min_ms: f64) -> String {
    let mut slots = SLOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    slots.sort_by_key(|slot| std::cmp::Reverse(slot.ns.load(Ordering::Relaxed)));
    let mut out = String::new();
    for slot in slots {
        let ms = slot.ns.load(Ordering::Relaxed) as f64 * 1e-6;
        let calls = slot.calls.load(Ordering::Relaxed);
        if ms < min_ms || calls == 0 {
            continue;
        }

        let worst = slot.worst.load(Ordering::Relaxed) as f64 * 1e-6;
        out.push_str(&format!(
            "  {:<34} {ms:>10.2} ms {calls:>9} calls {:>9.4} ms/call  worst {worst:>8.2} ms\n",
            slot.name,
            ms / calls as f64
        ));
    }

    if reset_after {
        reset();
    }

    out
}
