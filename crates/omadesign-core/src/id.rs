//! Process-wide object ID allocation shared by documents, 3D scenes, and atomic files.

use std::sync::{Mutex, OnceLock};

/// Selection id for a raster layer treated as an object (placed image).
pub const RASTER_ID: u64 = 0;

static IDS: OnceLock<Mutex<(u64, std::collections::HashSet<u64>)>> = OnceLock::new();

/// Allocate an object ID independently of other editing processes.
/// Args: none. Returns a nonzero, JSON-safe ID not loaded or issued here before.
#[inline]
pub fn next_id() -> u64 {
    let mut ids = IDS
        .get_or_init(|| {
            use std::io::Read;
            let mut bytes = [0; 8];
            let seed = if std::fs::File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut bytes))
                .is_ok()
            {
                u64::from_le_bytes(bytes)
            } else {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as u64
                    ^ u64::from(std::process::id())
            };
            Mutex::new((seed, std::collections::HashSet::new()))
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    loop {
        ids.0 = ids.0.wrapping_add(0x0013_79b9_7f4a_7c15) & ((1 << 53) - 1);
        let id = ids.0;
        if id != 0 && ids.1.insert(id) {
            return id;
        }
    }
}

/// Draw a random seed for transient work (e.g. one brush stroke) without
/// registering it as a live document ID, so per-stroke callers cannot grow the
/// global ID set without bound.
/// Args: none. Returns a nonzero, JSON-safe value that is never retained.
#[inline]
pub fn transient_seed() -> u64 {
    if IDS.get().is_none() {
        next_id();
    }
    let mut ids = IDS.get().unwrap().lock().unwrap_or_else(|e| e.into_inner());
    ids.0 = ids.0.wrapping_add(0x0013_79b9_7f4a_7c15) & ((1 << 53) - 1);
    ids.0.max(1)
}

/// Reserve an ID read from a native file without sharing a process counter.
/// Args: existing ID. Returns nothing; subsequent allocations exclude this ID.
#[inline]
pub fn bump_id(seen: u64) {
    if IDS.get().is_none() {
        next_id();
    }
    IDS.get()
        .unwrap()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .1
        .insert(seen);
}
