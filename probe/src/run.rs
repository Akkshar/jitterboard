//! Command line, orchestration and the result file.

use crate::hist::Hist;
use crate::json::J;
use crate::kmsg;
use crate::load::{self, Load};
use crate::measure::{self, Params, Shared};
use crate::trace::{self, Tracer};
use crate::sysinfo;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LEVELS: [&str; 8] = ["emerg", "alert", "crit", "err", "warning", "notice", "info", "debug"];

const USAGE: &str = "\
jitterprobe - measure how late Linux wakes a real-time thread, per CPU

usage: sudo jitterprobe [options]

  --duration S     seconds to measure (default 300; at least 60 to submit)
  --quick          same as --duration 60
  --interval US    wake-up period in microseconds (default 200)
  --priority N     SCHED_FIFO priority 1-99 (default 99)
  --cpus LIST      CPUs to measure, e.g. 0-3 or 2,3 (default: all online)
  --load KIND      none | cpu | mixed | external (default none)
  --load-note TXT  what the external load was, e.g. \"stress-ng --cpu 4\"
  --label TXT      free text shown with the result, e.g. \"isolcpus=3\"
  --hist-max US    histogram range in microseconds (default 2000)
  --out FILE       result path (default: jp-<board>-<kernel>-<load>-<time>.json)
  --load-dir DIR   where --load mixed writes its scratch file (default /var/tmp)
  --trace-stall US stall catcher: trace scheduler, interrupt, timer, workqueue
                   and idle events in ftrace, freeze the trace on the first
                   wake-up later than US, and report what the CPU was doing
                   (diagnostic: tracing adds a little latency of its own)
  --trace-kb KB    ftrace buffer per CPU for --trace-stall (default 4096)
  --poll-temp      read the temperature every second while measuring (off by
                   default, so the probe does nothing but measure)
  --no-rt          run without SCHED_FIFO (for testing only; not a valid result)
  -h, --help       this text
  -V, --version    version

The result file holds the latency histogram, the board model, CPU,
kernel version and preemption model, latency-related boot options, where
kernel log lines go and how many were written during the run. It does not
include the hostname, serial numbers or the text of kernel log lines.

Without PREEMPT_RT, a kernel log line sent to a serial console holds a CPU
with interrupts off until it is sent (about 7 ms for 80 characters at
115200 baud). jitterprobe says so before the run when that applies, and
names the most frequent kernel log line afterwards.";

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigint(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

struct Opts {
    duration: f64,
    interval_us: u64,
    priority: i32,
    cpus: Option<Vec<usize>>,
    load: Load,
    load_note: Option<String>,
    label: Option<String>,
    hist_max: usize,
    out: Option<String>,
    load_dir: String,
    rt: bool,
    poll_temp: bool,
    trace_stall_us: Option<u64>,
    trace_kb: u32,
}

fn parse() -> Result<Opts, String> {
    let mut o = Opts {
        duration: 300.0,
        interval_us: 200,
        priority: 99,
        cpus: None,
        load: Load::None,
        load_note: None,
        label: None,
        hist_max: 2000,
        out: None,
        load_dir: "/var/tmp".into(),
        rt: true,
        poll_temp: false,
        trace_stall_us: None,
        trace_kb: 4096,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("jitterprobe {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--duration" => o.duration = val(&a)?.parse().map_err(|_| "--duration takes seconds")?,
            "--quick" => o.duration = 60.0,
            "--interval" => o.interval_us = val(&a)?.parse().map_err(|_| "--interval takes microseconds")?,
            "--priority" => o.priority = val(&a)?.parse().map_err(|_| "--priority takes 1-99")?,
            "--cpus" => o.cpus = Some(sysinfo::parse_cpu_list(&val(&a)?)),
            "--load" => {
                let v = val(&a)?;
                o.load = Load::parse(&v).ok_or(format!("unknown load '{v}' (none, cpu, mixed, external)"))?;
            }
            "--load-note" => o.load_note = Some(val(&a)?),
            "--label" => o.label = Some(val(&a)?),
            "--hist-max" => o.hist_max = val(&a)?.parse().map_err(|_| "--hist-max takes microseconds")?,
            "--out" => o.out = Some(val(&a)?),
            "--load-dir" => o.load_dir = val(&a)?,
            "--no-rt" => o.rt = false,
            "--poll-temp" => o.poll_temp = true,
            "--trace-stall" => {
                o.trace_stall_us = Some(val(&a)?.parse().map_err(|_| "--trace-stall takes microseconds")?)
            }
            "--trace-kb" => o.trace_kb = val(&a)?.parse().map_err(|_| "--trace-kb takes kilobytes")?,
            other => return Err(format!("unknown option '{other}' (try --help)")),
        }
    }
    if !(1.0..=86400.0).contains(&o.duration) {
        return Err("--duration must be between 1 and 86400 seconds".into());
    }
    if !(50..=1_000_000).contains(&o.interval_us) {
        return Err("--interval must be between 50 and 1000000 microseconds".into());
    }
    if !(1..=99).contains(&o.priority) {
        return Err("--priority must be 1-99".into());
    }
    if !(10..=1_000_000).contains(&o.hist_max) {
        return Err("--hist-max must be between 10 and 1000000".into());
    }
    if o.load == Load::External && o.load_note.is_none() {
        return Err("--load external needs --load-note describing the load".into());
    }
    Ok(o)
}

/// Seconds since the epoch -> "2026-11-29T14:03:09Z".
fn utc(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(40).collect()
}

fn stats(h: &Hist) -> Vec<(&'static str, J)> {
    vec![
        ("samples", J::Int(h.n as i64)),
        ("min_us", J::Num(h.min_ns as f64 / 1000.0)),
        ("mean_us", J::Num(h.mean_ns() / 1000.0)),
        ("p50_us", J::Num(h.quantile_us(0.5))),
        ("p99_us", J::Num(h.quantile_us(0.99))),
        ("p999_us", J::Num(h.quantile_us(0.999))),
        ("p9999_us", J::Num(h.quantile_us(0.9999))),
        ("max_us", J::Num(h.max_ns as f64 / 1000.0)),
        ("overflow", J::Int(h.overflow as i64)),
        ("overruns", J::Int(h.overruns as i64)),
        (
            "hist",
            J::Arr(h.sparse().into_iter().map(|(us, c)| J::Arr(vec![J::Int(us as i64), J::Int(c as i64)])).collect()),
        ),
    ]
}

pub fn run() -> Result<(), String> {
    let o = parse()?;
    let online = sysinfo::online_cpus();
    let cpus = o.cpus.clone().unwrap_or_else(|| online.clone());
    if cpus.is_empty() || cpus.iter().any(|c| !online.contains(c)) {
        return Err(format!("--cpus must be online CPUs (online: {online:?})"));
    }
    let virt = sysinfo::virtualization();
    if virt.virtualized {
        eprintln!("note: this looks like a virtual machine{}; its numbers say little about real hardware.", if virt.wsl { " (WSL)" } else { "" });
    }

    unsafe {
        libc::signal(libc::SIGINT, on_sigint as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_sigint as *const () as libc::sighandler_t);
    }
    let mlocked = unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) } == 0;
    if !mlocked && o.rt {
        eprintln!("warning: mlockall failed ({}); page faults may show up as latency", std::io::Error::last_os_error());
    }
    // Keep CPUs out of deep idle states while measuring, as cyclictest does.
    let dma = std::fs::OpenOptions::new().write(true).open("/dev/cpu_dma_latency").and_then(|mut f| {
        f.write_all(&0i32.to_ne_bytes())?;
        Ok(f)
    });
    let dma_ok = dma.is_ok();

    let (system, kernel) = sysinfo::describe();
    let console = sysinfo::Console::read();
    let serial = console.serial_stall(&kernel.preempt);
    if let Some((dev, baud)) = &serial {
        let level = console.loglevel.unwrap_or(0);
        eprintln!(
            "note: kernel log lines up to level {} ({}) go to the serial console {dev} at {baud} baud.\n      \
             Without PREEMPT_RT each one holds a CPU with interrupts off while it is sent:\n      \
             about {:.0} us per character, {:.1} ms for an 80-character line.\n      \
             `dmesg -n 3` keeps error lines off the console.",
            level - 1,
            LEVELS[(level - 1).clamp(0, 7) as usize],
            1e7 / *baud as f64,
            1e4 * 82.0 / *baud as f64
        );
    }
    let temp_start = sysinfo::max_temp_c();
    let throttle_start = sysinfo::pi_throttled();
    let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());

    eprintln!(
        "jitterprobe: {} CPU(s) {:?}, {} us period, SCHED_{} {}, load {}, {} s",
        cpus.len(),
        cpus,
        o.interval_us,
        if o.rt { "FIFO" } else { "OTHER" },
        if o.rt { o.priority } else { 0 },
        o.load.name(),
        o.duration
    );
    let running = load::start(o.load, &cpus, std::path::Path::new(&o.load_dir))?;
    if matches!(o.load, Load::Cpu | Load::Mixed) {
        std::thread::sleep(Duration::from_secs(2)); // let the load ramp up
    }

    let params = Arc::new(Params {
        interval_ns: o.interval_us * 1000,
        priority: o.priority,
        hist_us: o.hist_max,
        fifo: o.rt,
    });
    let tracer = match o.trace_stall_us {
        Some(_) => Some(Arc::new(Tracer::start(o.trace_kb)?)),
        None => None,
    };
    let shared = Arc::new(Shared {
        stop: AtomicBool::new(false),
        setup_failed: AtomicBool::new(false),
        max_ns: AtomicU64::new(0),
        start: Barrier::new(cpus.len() + 1),
        start_ns: AtomicI64::new(0),
        tracer: tracer.clone(),
        stall_ns: o.trace_stall_us.map_or(u64::MAX, |us| us * 1000),
        stall: Mutex::new(None),
    });
    let mut threads = Vec::new();
    for &cpu in &cpus {
        let (p, s) = (params.clone(), shared.clone());
        let t = std::thread::Builder::new()
            .name(format!("jp-cpu{cpu}"))
            .stack_size(1 << 20)
            .spawn(move || measure::measure(cpu, &p, &s))
            .map_err(|e| format!("cannot start thread: {e}"))?;
        threads.push((cpu, t));
    }
    let kmsg = kmsg::Watch::start();
    shared.start.wait(); // every thread is set up
    // One first deadline for all threads, 1 ms out so that all of them are
    // released before it.
    shared.start_ns.store((measure::now_ns() + 1_000_000) as i64, Ordering::SeqCst);
    shared.start.wait();
    let t0 = Instant::now();
    let mut temp_max = temp_start;
    // While measuring, the main thread only sleeps unless asked otherwise:
    // sensor reads and log writes can disturb the CPUs being measured.
    // Progress goes to a terminal only (not to a nohup log file).
    let tty = unsafe { libc::isatty(2) } == 1;
    if !shared.setup_failed.load(Ordering::SeqCst) {
        let mut last = 0u64;
        while !INTERRUPTED.load(Ordering::SeqCst) {
            let el = t0.elapsed().as_secs_f64();
            if el >= o.duration {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            let sec = t0.elapsed().as_secs();
            if sec != last {
                last = sec;
                if o.poll_temp {
                    if let Some(t) = sysinfo::max_temp_c() {
                        temp_max = Some(temp_max.map_or(t, |m: f64| m.max(t)));
                    }
                }
                if !tty {
                    continue;
                }
                eprint!(
                    "\r  {:>5}/{} s   max {:>7.1} us   {}   ",
                    sec,
                    o.duration,
                    shared.max_ns.load(Ordering::Relaxed) as f64 / 1000.0,
                    temp_max.map_or(String::new(), |t| format!("{t:.1} C"))
                );
            }
        }
        if tty {
            eprintln!();
        }
    }
    let measured = t0.elapsed().as_secs_f64();
    shared.stop.store(true, Ordering::SeqCst);
    let mut per_cpu = Vec::new();
    let mut first_err = None;
    for (cpu, t) in threads {
        match t.join() {
            Ok(Ok(h)) => per_cpu.push((cpu, h)),
            Ok(Err(e)) => {
                first_err.get_or_insert(e);
            }
            Err(_) => {
                first_err.get_or_insert("a measurement thread panicked".into());
            }
        }
    }
    let klog = kmsg.map(kmsg::Watch::finish);
    running.stop();
    drop(dma);
    if let Some(e) = first_err {
        return Err(e);
    }

    let mut all = Hist::new(o.hist_max);
    for (_, h) in &per_cpu {
        all.merge(h);
    }
    let temp_end = sysinfo::max_temp_c();
    let throttle_end = sysinfo::pi_throttled();
    let interrupted = INTERRUPTED.load(Ordering::SeqCst);

    let mut problems = Vec::new();
    if !o.rt {
        problems.push("measured without SCHED_FIFO (--no-rt)");
    }
    if virt.virtualized {
        problems.push("virtual machine");
    }
    if measured < 59.5 {
        problems.push("shorter than 60 s");
    }
    if interrupted {
        problems.push("interrupted");
    }
    if !mlocked {
        problems.push("mlockall failed");
    }
    if tracer.is_some() {
        problems.push("kernel tracing on (diagnostic run)");
    }

    let path = o.out.clone().unwrap_or_else(|| {
        let board = std::fs::read_to_string("/proc/device-tree/model")
            .ok()
            .or_else(|| std::fs::read_to_string("/sys/class/dmi/id/product_name").ok())
            .unwrap_or_else(|| "linux".into());
        format!(
            "jp-{}-{}-{}-{}.json",
            slug(&board),
            slug(&kernel.release),
            o.load.name(),
            utc(started).replace([':', '-'], "")
        )
    });

    // Stall catcher: read the frozen trace, then hand ftrace back.
    let stall = shared.stall.lock().unwrap().clone();
    let stall_json = match (&tracer, &stall, o.trace_stall_us) {
        (Some(tr), Some(st), Some(th)) => trace::report(tr, st, th, &format!("{path}.trace.txt")),
        (Some(_), None, Some(th)) => J::Obj(vec![("threshold_us", J::Int(th as i64)), ("caught", J::Bool(false))]),
        _ => J::Null,
    };
    drop(shared);
    drop(tracer); // restores the previous ftrace settings

    let result = J::Obj(vec![
        ("schema", J::str("jitterboard/1")),
        ("tool", J::Obj(vec![("name", J::str("jitterprobe")), ("version", J::str(env!("CARGO_PKG_VERSION")))])),
        (
            "run",
            J::Obj(vec![
                ("started_utc", J::str(utc(started))),
                ("duration_s", J::Num(measured)),
                ("interval_us", J::Int(o.interval_us as i64)),
                ("policy", J::str(if o.rt { "SCHED_FIFO" } else { "SCHED_OTHER" })),
                ("priority", J::Int(if o.rt { o.priority as i64 } else { 0 })),
                ("cpus", J::Arr(cpus.iter().map(|c| J::Int(*c as i64)).collect())),
                ("load", J::str(o.load.name())),
                ("load_note", J::opt_str(o.load_note.clone())),
                ("label", J::opt_str(o.label.clone())),
                ("mlockall", J::Bool(mlocked)),
                ("cpu_dma_latency_0", J::Bool(dma_ok)),
                ("hist_max_us", J::Int(o.hist_max as i64)),
                ("valid", J::Bool(problems.is_empty())),
                ("problems", J::Arr(problems.iter().map(|p| J::str(*p)).collect())),
            ]),
        ),
        ("system", system),
        (
            "conditions",
            J::Obj(vec![
                ("temp_c_start", J::opt_num(temp_start)),
                ("temp_polled", J::Bool(o.poll_temp)),
                ("temp_c_max", if o.poll_temp { J::opt_num(temp_max.or(temp_end)) } else { J::Null }),
                ("temp_c_end", J::opt_num(temp_end)),
                ("pi_throttled_start", J::opt_str(throttle_start)),
                ("pi_throttled_end", J::opt_str(throttle_end)),
                ("pi_temp_limit_c", J::opt_num(sysinfo::pi_temp_limit())),
                (
                    "kernel_log",
                    match &klog {
                        Some((lines, lost)) => J::Obj(vec![
                            ("lines", J::Int(lines.len() as i64)),
                            (
                                "to_console",
                                console.loglevel.map_or(J::Null, |lv| {
                                    J::Int(lines.iter().filter(|l| i64::from(l.level) < lv).count() as i64)
                                }),
                            ),
                            ("overflowed", J::Bool(*lost)),
                        ]),
                        None => J::Null,
                    },
                ),
            ]),
        ),
        ("all", J::Obj(stats(&all))),
        (
            "per_cpu",
            J::Arr(
                per_cpu
                    .iter()
                    .map(|(cpu, h)| {
                        let mut f = vec![("cpu", J::Int(*cpu as i64))];
                        f.extend(stats(h));
                        J::Obj(f)
                    })
                    .collect(),
            ),
        ),
        ("stall_trace", stall_json),
    ]);

    std::fs::write(&path, result.render()).map_err(|e| format!("cannot write {path}: {e}"))?;

    println!("\n  CPU   samples      min    p50    p99   p99.9  p99.99      max  (us)");
    for (cpu, h) in per_cpu.iter().map(|(c, h)| (c.to_string(), h)).chain(std::iter::once(("all".to_string(), &all))) {
        println!(
            "  {:>3} {:>9} {:>8.1} {:>6} {:>6} {:>7} {:>7} {:>8.1}",
            cpu,
            h.n,
            h.min_ns as f64 / 1000.0,
            h.quantile_us(0.5),
            h.quantile_us(0.99),
            h.quantile_us(0.999),
            h.quantile_us(0.9999),
            h.max_ns as f64 / 1000.0
        );
    }
    println!("\n  {} on {}  ->  {path}", kernel.preempt, kernel.release);
    match (&stall, o.trace_stall_us) {
        (Some(st), _) => println!(
            "  stall caught on CPU {}: {:.1} us late; trace summary in the result, raw trace in {path}.trace.txt",
            st.cpu,
            (st.wake_ns - st.deadline_ns) as f64 / 1000.0
        ),
        (None, Some(th)) => println!("  no wake-up was later than {th} us; nothing to trace"),
        _ => {}
    }
    if let Some((lines, lost)) = &klog {
        let lv = console.loglevel.unwrap_or(0);
        let shown: Vec<&kmsg::Line> = lines.iter().filter(|l| i64::from(l.level) < lv).collect();
        let more = if *lost { " (the kernel log overflowed; more were written)" } else { "" };
        match &serial {
            Some((dev, baud)) if !shown.is_empty() => {
                println!("  kernel log: {} line(s) during the run, {} of them sent to {dev}{more}", lines.len(), shown.len());
                if let Some((text, n)) = kmsg::most_common(&shown) {
                    // On the wire: "[%5lu.%06lu] " (15 chars) + text + CR LF, 10 bits a character.
                    let ms = (text.chars().count() + 17) as f64 * 1e4 / *baud as f64;
                    println!("    most often ({n}x, about {ms:.1} ms with interrupts off each): {}", clip(&text, 100));
                }
            }
            _ if !lines.is_empty() => {
                println!("  kernel log: {} line(s) during the run{more}", lines.len());
                let all: Vec<&kmsg::Line> = lines.iter().collect();
                if let Some((text, n)) = kmsg::most_common(&all) {
                    println!("    most often ({n}x): {}", clip(&text, 100));
                }
            }
            _ => {}
        }
    }
    if !problems.is_empty() {
        println!("  not valid for the scoreboard: {}", problems.join(", "));
    }
    Ok(())
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_format() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_795_959_189), "2026-11-29T13:33:09Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Raspberry Pi 5 Model B Rev 1.0"), "raspberry-pi-5-model-b-rev-1-0");
        assert_eq!(slug("6.12.105-rt-v2+"), "6-12-105-rt-v2");
    }
}
