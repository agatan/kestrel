//! Sampling heap profiler (`--features heap-profile`, macOS): wraps mimalloc, records the call
//! stack of about one allocation per `INTERVAL` allocated bytes, forgets it when it is freed,
//! and prints the live samples by call stack when the process ends. Raw return addresses are
//! printed with the image load address; symbolize them with
//! `atos -o target/release/ktrs -l <load address> <addresses>`.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const INTERVAL: usize = 256 << 10;
const FRAMES: usize = 32;
const SHARDS: usize = 64;
const BITMAP_WORDS: usize = 1 << 20;

extern "C" {
    fn backtrace(buffer: *mut *mut c_void, size: i32) -> i32;
    fn _dyld_get_image_vmaddr_slide(image_index: u32) -> isize;
}

struct Sample {
    bytes: usize,
    frames: [usize; FRAMES],
}

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
    static COUNTER: Cell<usize> = const { Cell::new(0) };
}

static BITMAP: [AtomicU64; BITMAP_WORDS] = [const { AtomicU64::new(0) }; BITMAP_WORDS];
static SAMPLES: [Mutex<Option<HashMap<usize, Sample>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];

fn bit(ptr: usize) -> (usize, u64) {
    let h = ((ptr >> 4) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 38;
    ((h >> 6) as usize, 1u64 << (h & 63))
}

fn shard(ptr: usize) -> usize {
    ((ptr >> 4) as u64).wrapping_mul(0x2545_F491_4F6C_DD1D) as usize >> 58
}

pub struct Profiler(pub mimalloc::MiMalloc);

impl Profiler {
    fn after_alloc(&self, ptr: *mut u8, size: usize) {
        if ptr.is_null() || INSIDE.get() {
            return;
        }
        let c = COUNTER.get() + size;
        if c < INTERVAL {
            COUNTER.set(c);
            return;
        }
        COUNTER.set(c % INTERVAL);
        INSIDE.set(true);
        let mut raw = [std::ptr::null_mut::<c_void>(); FRAMES];
        // SAFETY: the buffer holds FRAMES entries.
        let n = unsafe { backtrace(raw.as_mut_ptr(), FRAMES as i32) } as usize;
        let mut frames = [0usize; FRAMES];
        for (f, r) in frames.iter_mut().zip(&raw[..n]) {
            *f = *r as usize;
        }
        let addr = ptr as usize;
        let mut map = SAMPLES[shard(addr)].lock().expect("heap profile shard");
        map.get_or_insert_with(HashMap::new).insert(addr, Sample { bytes: (c / INTERVAL) * INTERVAL, frames });
        drop(map);
        let (w, b) = bit(addr);
        BITMAP[w].fetch_or(b, Ordering::Relaxed);
        INSIDE.set(false);
    }

    fn before_free(&self, ptr: *mut u8) {
        if INSIDE.get() {
            return;
        }
        let addr = ptr as usize;
        let (w, b) = bit(addr);
        if BITMAP[w].load(Ordering::Relaxed) & b == 0 {
            return;
        }
        INSIDE.set(true);
        if let Some(map) = SAMPLES[shard(addr)].lock().expect("heap profile shard").as_mut() {
            map.remove(&addr);
        }
        INSIDE.set(false);
    }
}

unsafe impl GlobalAlloc for Profiler {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.0.alloc(layout) };
        self.after_alloc(p, layout.size());
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.0.alloc_zeroed(layout) };
        self.after_alloc(p, layout.size());
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.before_free(ptr);
        unsafe { self.0.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        self.before_free(ptr);
        let p = unsafe { self.0.realloc(ptr, layout, new_size) };
        self.after_alloc(p, new_size);
        p
    }
}

/// Prints the live samples grouped by call stack (largest first) to stderr.
pub fn report() {
    INSIDE.set(true);
    let mut by_stack: HashMap<[usize; FRAMES], usize> = HashMap::new();
    let mut total = 0usize;
    for s in &SAMPLES {
        if let Some(map) = s.lock().expect("heap profile shard").as_ref() {
            for sample in map.values() {
                *by_stack.entry(sample.frames).or_default() += sample.bytes;
                total += sample.bytes;
            }
        }
    }
    let mut stacks: Vec<_> = by_stack.into_iter().collect();
    stacks.sort_by(|a, b| b.1.cmp(&a.1));
    // SAFETY: image 0 is the main executable.
    let slide = unsafe { _dyld_get_image_vmaddr_slide(0) };
    eprintln!("HEAPPROF load_address 0x{:x} total_live_bytes {}", 0x1_0000_0000isize + slide, total);
    for (frames, bytes) in &stacks {
        let addrs: Vec<String> = frames.iter().filter(|f| **f != 0).map(|f| format!("0x{f:x}")).collect();
        eprintln!("HEAPPROF {} {}", bytes, addrs.join(" "));
    }
    INSIDE.set(false);
}
