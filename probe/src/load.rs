//! Built-in background load, so results from different boards are taken
//! under the same conditions. All load threads run at normal priority.
//!
//! - `cpu`: per CPU, one thread streaming 8 MiB buffers through memory
//!   (cache and memory-bus pressure) with some integer math.
//! - `mixed`: `cpu`, plus per CPU a pair of threads ping-ponging one byte
//!   over a socket pair (constant context switches and wake-ups), plus one
//!   thread writing 64 KiB blocks to a file and calling fsync (block I/O
//!   and interrupts).

use crate::measure::pin;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Load {
    None,
    Cpu,
    Mixed,
    /// The user runs their own load (e.g. stress-ng) and describes it.
    External,
}

impl Load {
    pub fn parse(s: &str) -> Option<Load> {
        Some(match s {
            "none" => Load::None,
            "cpu" => Load::Cpu,
            "mixed" => Load::Mixed,
            "external" => Load::External,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Load::None => "none",
            Load::Cpu => "cpu",
            Load::Mixed => "mixed",
            Load::External => "external",
        }
    }
}

pub struct Running {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    file: Option<PathBuf>,
}

impl Running {
    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        for t in self.threads {
            let _ = t.join();
        }
        if let Some(f) = self.file {
            let _ = std::fs::remove_file(f);
        }
    }
}

pub fn start(load: Load, cpus: &[usize], dir: &std::path::Path) -> Result<Running, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let mut threads = Vec::new();
    let mut file = None;
    if matches!(load, Load::Cpu | Load::Mixed) {
        for &cpu in cpus {
            let stop = stop.clone();
            threads.push(std::thread::spawn(move || {
                let _ = pin(cpu);
                memstream(&stop);
            }));
        }
    }
    if load == Load::Mixed {
        for &cpu in cpus {
            let (a, b) = UnixStream::pair().map_err(|e| format!("socket pair: {e}"))?;
            for (mut sock, first) in [(a, true), (b, false)] {
                let stop = stop.clone();
                threads.push(std::thread::spawn(move || {
                    let _ = pin(cpu);
                    pingpong(&mut sock, first, &stop);
                }));
            }
        }
        let path = dir.join(format!("jitterprobe-load-{}.tmp", std::process::id()));
        let f = std::fs::File::create(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        file = Some(path);
        let stop = stop.clone();
        threads.push(std::thread::spawn(move || fsync_writer(f, &stop)));
    }
    Ok(Running { stop, threads, file })
}

fn memstream(stop: &AtomicBool) {
    const N: usize = 8 << 20;
    let mut src = vec![0u8; N];
    let mut dst = vec![0u8; N];
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for (i, b) in src.iter_mut().enumerate() {
        *b = i as u8;
    }
    while !stop.load(Ordering::Relaxed) {
        dst.copy_from_slice(&src);
        for chunk in dst.chunks_exact(4096) {
            x ^= chunk[0] as u64;
            x = x.wrapping_mul(0x2545_F491_4F6C_DD1D).rotate_left(17);
        }
        std::mem::swap(&mut src, &mut dst);
        std::hint::black_box(x);
    }
}

fn pingpong(sock: &mut UnixStream, first: bool, stop: &AtomicBool) {
    let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
    let mut b = [0u8; 1];
    if first && sock.write_all(&b).is_err() {
        return;
    }
    while !stop.load(Ordering::Relaxed) {
        match sock.read(&mut b) {
            Ok(1) => {
                if sock.write_all(&b).is_err() {
                    return;
                }
            }
            Ok(_) => return,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                // Partner is gone or slow; restart the ball if we serve.
                if first && sock.write_all(&b).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

fn fsync_writer(mut f: std::fs::File, stop: &AtomicBool) {
    let block = vec![0xA5u8; 64 * 1024];
    let mut written = 0usize;
    while !stop.load(Ordering::Relaxed) {
        if f.write_all(&block).is_err() || f.sync_data().is_err() {
            return;
        }
        written += block.len();
        if written >= 64 << 20 {
            let _ = f.set_len(0);
            let _ = std::io::Seek::rewind(&mut f);
            written = 0;
        }
    }
}
