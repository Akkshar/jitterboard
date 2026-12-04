//! The measurement loop: one thread per CPU, pinned, SCHED_FIFO, sleeping
//! to absolute CLOCK_MONOTONIC deadlines and recording how late each
//! wake-up was. Same method as cyclictest `-m -S -p<prio> -i<interval> -A 0`:
//! every thread's deadlines lie on one shared grid, so all CPUs are due to
//! wake at the same instants. (Without that, how far apart the threads wake
//! is set by chance at start-up and changes the result under load.)

use crate::hist::Hist;
use crate::trace::{Stall, Tracer};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};

pub struct Params {
    pub interval_ns: u64,
    pub priority: i32,
    pub hist_us: usize,
    pub fifo: bool,
}

/// State shared between the measuring threads and the main thread.
pub struct Shared {
    pub stop: AtomicBool,
    pub setup_failed: AtomicBool,
    pub max_ns: AtomicU64,
    /// Passed twice by every thread and the main thread: once when every
    /// thread is set up, and again after the main thread has stored
    /// `start_ns`.
    pub start: Barrier,
    /// The first deadline, CLOCK_MONOTONIC ns, the same for every thread.
    pub start_ns: AtomicI64,
    /// Stall catcher: freeze the kernel trace on the first wake-up later
    /// than `stall_ns`.
    pub tracer: Option<Arc<Tracer>>,
    pub stall_ns: u64,
    pub stall: Mutex<Option<Stall>>,
}

pub fn now_ns() -> i128 {
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as i128 * 1_000_000_000 + ts.tv_nsec as i128
}

fn timespec(ns: i128) -> libc::timespec {
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    ts.tv_sec = (ns / 1_000_000_000) as _;
    ts.tv_nsec = (ns % 1_000_000_000) as _;
    ts
}

/// The first deadline on the shared grid `start + k * interval` that is
/// still ahead of `now`: `start` itself, unless this thread was released
/// after it.
pub fn first_deadline(start: i128, now: i128, interval: i128) -> i128 {
    if start > now {
        return start;
    }
    start + ((now - start) / interval + 1) * interval
}

pub fn pin(cpu: usize) -> Result<(), String> {
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(cpu, &mut set);
        if libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) != 0 {
            return Err(format!("could not pin a thread to CPU {cpu}: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

fn set_fifo(priority: i32) -> Result<(), String> {
    let mut p: libc::sched_param = unsafe { std::mem::zeroed() };
    p.sched_priority = priority;
    let rc = unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &p) };
    if rc != 0 {
        return Err(format!(
            "could not switch to SCHED_FIFO priority {priority} ({}). Run with sudo, or as a user with an rtprio limit.",
            std::io::Error::from_raw_os_error(rc)
        ));
    }
    Ok(())
}

/// Touch the stack now so page faults don't land inside the measurement.
#[inline(never)]
fn prefault_stack() {
    let mut buf = [0u8; 128 * 1024];
    for b in buf.iter_mut().step_by(4096) {
        *b = 1;
    }
    std::hint::black_box(&mut buf);
}

pub fn measure(cpu: usize, p: &Params, shared: &Shared) -> Result<Hist, String> {
    let setup = pin(cpu).and_then(|_| if p.fifo { set_fifo(p.priority) } else { Ok(()) });
    if setup.is_err() {
        shared.setup_failed.store(true, Ordering::SeqCst);
    }
    prefault_stack();
    let mut h = Hist::new(p.hist_us);
    shared.start.wait(); // every thread is set up
    shared.start.wait(); // the main thread has stored start_ns
    setup?;

    let interval = p.interval_ns as i128;
    let mut local_max = 0u64;
    let mut next = first_deadline(shared.start_ns.load(Ordering::SeqCst) as i128, now_ns(), interval);
    while !shared.stop.load(Ordering::Relaxed) {
        let ts = timespec(next);
        loop {
            let rc = unsafe { libc::clock_nanosleep(libc::CLOCK_MONOTONIC, libc::TIMER_ABSTIME, &ts, std::ptr::null_mut()) };
            if rc == 0 {
                break;
            }
            if rc != libc::EINTR {
                return Err(format!("clock_nanosleep failed: {}", std::io::Error::from_raw_os_error(rc)));
            }
            if shared.stop.load(Ordering::Relaxed) {
                return Ok(h);
            }
        }
        let t = now_ns();
        let late = (t - next).max(0) as u64;
        h.record(late);
        if late > shared.stall_ns {
            if let Some(tr) = &shared.tracer {
                if !tr.frozen() {
                    let msg = format!("jitterprobe: cpu{cpu} woke {late} ns late (deadline {next} ns mono)\n");
                    if tr.freeze(&msg) {
                        *shared.stall.lock().unwrap() = Some(Stall {
                            cpu,
                            deadline_ns: next as u64,
                            wake_ns: t as u64,
                        });
                    }
                }
            }
        }
        if late > local_max {
            local_max = late;
            shared.max_ns.fetch_max(late, Ordering::Relaxed);
        }
        next += interval;
        while next <= t {
            next += interval;
            h.overruns += 1;
        }
    }
    Ok(h)
}

#[cfg(test)]
mod tests {
    use super::first_deadline;

    #[test]
    fn first_deadline_is_the_shared_start_when_ahead() {
        assert_eq!(first_deadline(1_000_000, 400_000, 200_000), 1_000_000);
    }

    #[test]
    fn a_late_thread_joins_the_shared_grid() {
        // Released 50 us after the start: the next grid point, not now + interval.
        assert_eq!(first_deadline(1_000_000, 1_050_000, 200_000), 1_200_000);
        // Exactly on a grid point: the one after it.
        assert_eq!(first_deadline(1_000_000, 1_400_000, 200_000), 1_600_000);
        assert_eq!(first_deadline(1_000_000, 1_000_000, 200_000), 1_200_000);
    }
}
