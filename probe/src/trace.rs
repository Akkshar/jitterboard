//! Stall catcher. Before measuring, switch on a small set of kernel trace
//! events into ftrace's per-CPU ring buffers (clock = CLOCK_MONOTONIC). The
//! first measuring thread to wake later than the threshold writes a marker
//! and freezes tracing with one write to an already-open `tracing_on`, so
//! the buffers hold exactly what led up to the stall. After the run, the
//! stalled CPU's events are parsed and summarised: what ran during the
//! stall, and the longest stretch in which the CPU logged nothing at all
//! (interrupts off, or the CPU away in firmware).
//!
//! Tracing costs a little latency itself, so traced runs are diagnostic
//! and are marked as such in the result.

use crate::json::J;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Events that explain where a CPU's time went, all present on stock
/// kernels with CONFIG_TRACING (no special tracers needed).
pub const EVENTS: &[&str] = &[
    "sched:sched_switch",
    "sched:sched_wakeup",
    "sched:sched_migrate_task",
    "irq:irq_handler_entry",
    "irq:irq_handler_exit",
    "irq:softirq_entry",
    "irq:softirq_exit",
    "timer:hrtimer_expire_entry",
    "timer:hrtimer_expire_exit",
    "workqueue:workqueue_execute_start",
    "workqueue:workqueue_execute_end",
    "power:cpu_idle",
    "ipi:ipi_raise",
    // Kernel log lines. On a non-RT kernel a line goes out to a serial
    // console synchronously with interrupts off, about 87 µs per
    // character at 115200 baud: an 80-character line is a 7 ms stall.
    "printk:console",
];

/// Longest kernel log line kept in a report.
const PRINTK_MAX: usize = 160;

pub struct Tracer {
    root: PathBuf,
    on: File,
    marker: Option<File>,
    frozen: AtomicBool,
    saved: Vec<(&'static str, String)>,
    pub buffer_kb: u32,
}

fn read(root: &Path, f: &str) -> Result<String, String> {
    std::fs::read_to_string(root.join(f)).map_err(|e| format!("cannot read {}: {e}", root.join(f).display()))
}

fn write(root: &Path, f: &str, v: &str) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(root.join(f))
        .and_then(|mut h| h.write_all(v.as_bytes()))
        .map_err(|e| format!("cannot write '{}' to {}: {e}", v.trim(), root.join(f).display()))
}

fn buffer_size(s: &str) -> String {
    if let Some(i) = s.find("expanded:") {
        let n: String = s[i + 9..].chars().filter(|c| c.is_ascii_digit()).collect();
        if !n.is_empty() {
            return n;
        }
    }
    s.split_whitespace().next().unwrap_or("1408").to_string()
}

/// "[local] global counter mono" -> "local"
fn selected(list: &str) -> Option<String> {
    let s = list.split('[').nth(1)?;
    Some(s.split(']').next()?.to_string())
}

impl Tracer {
    pub fn start(buffer_kb: u32) -> Result<Tracer, String> {
        let root = ["/sys/kernel/tracing", "/sys/kernel/debug/tracing"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.join("tracing_on").exists())
            .ok_or("tracefs is not mounted (try: sudo mount -t tracefs nodev /sys/kernel/tracing)")?;
        let clocks = read(&root, "trace_clock")?;
        if !clocks.split_whitespace().any(|c| c.trim_matches(|x| x == '[' || x == ']') == "mono") {
            return Err("this kernel's ftrace has no 'mono' trace clock".into());
        }
        // Save what we change so it can be put back.
        let mut saved = vec![
            ("tracing_on", read(&root, "tracing_on")?.trim().to_string()),
            ("current_tracer", read(&root, "current_tracer")?.trim().to_string()),
            ("trace_clock", selected(&clocks).unwrap_or_else(|| "local".into())),
            ("set_event", read(&root, "set_event")?),
        ];
        // "31 (expanded: 1408)" means the buffer hasn't been used yet and
        // 1408 KB is its real size; restore that, not the placeholder.
        let size = read(&root, "buffer_size_kb")?;
        saved.push(("buffer_size_kb", buffer_size(&size)));

        write(&root, "tracing_on", "0")?;
        write(&root, "current_tracer", "nop")?;
        write(&root, "trace_clock", "mono")?;
        write(&root, "buffer_size_kb", &buffer_kb.to_string())?;
        write(&root, "set_event", "")?;
        let mut missing = Vec::new();
        for ev in EVENTS {
            if OpenOptions::new()
                .append(true)
                .open(root.join("set_event"))
                .and_then(|mut h| h.write_all(format!("{ev}\n").as_bytes()))
                .is_err()
            {
                missing.push(*ev);
            }
        }
        if missing.len() == EVENTS.len() {
            return Err("no trace events could be enabled".into());
        }
        write(&root, "trace", "")?; // clear the buffers
        let on = OpenOptions::new()
            .write(true)
            .open(root.join("tracing_on"))
            .map_err(|e| format!("cannot open tracing_on: {e}"))?;
        let marker = OpenOptions::new().write(true).open(root.join("trace_marker")).ok();
        let t = Tracer {
            root,
            on,
            marker,
            frozen: AtomicBool::new(false),
            saved,
            buffer_kb,
        };
        (&t.on).write_all(b"1").map_err(|e| format!("cannot start tracing: {e}"))?;
        Ok(t)
    }

    /// Freeze the trace (first caller only). Safe to call from the
    /// measuring threads: two writes to files opened in advance.
    pub fn freeze(&self, marker: &str) -> bool {
        if self.frozen.swap(true, Ordering::SeqCst) {
            return false;
        }
        if let Some(m) = &self.marker {
            let _ = (&*m).write_all(marker.as_bytes());
        }
        let _ = (&self.on).write_all(b"0");
        true
    }

    pub fn frozen(&self) -> bool {
        self.frozen.load(Ordering::SeqCst)
    }

    pub fn cpu_trace(&self, cpu: usize) -> String {
        std::fs::read_to_string(self.root.join(format!("per_cpu/cpu{cpu}/trace"))).unwrap_or_default()
    }

    fn restore(&mut self) {
        let _ = write(&self.root, "tracing_on", "0");
        let _ = write(&self.root, "set_event", "");
        for (f, v) in &self.saved {
            match *f {
                "set_event" => {
                    for ev in v.lines().filter(|l| !l.trim().is_empty()) {
                        let _ = OpenOptions::new()
                            .append(true)
                            .open(self.root.join("set_event"))
                            .and_then(|mut h| h.write_all(format!("{ev}\n").as_bytes()));
                    }
                }
                "tracing_on" => {}
                _ => {
                    let _ = write(&self.root, f, v);
                }
            }
        }
        let on = self.saved.iter().find(|(f, _)| *f == "tracing_on").map(|(_, v)| v.clone());
        let _ = write(&self.root, "tracing_on", on.as_deref().unwrap_or("1"));
    }
}

impl Drop for Tracer {
    fn drop(&mut self) {
        self.restore();
    }
}

/// One parsed ftrace line.
#[derive(Debug, Clone, PartialEq)]
pub struct Ev {
    pub task: String,
    pub cpu: usize,
    pub ts_ns: u64,
    pub name: String,
    pub detail: String,
    pub line: String,
}

/// Parse `  task-pid  [002] d.h2.  1234.567890: event_name: details`.
pub fn parse_line(line: &str) -> Option<Ev> {
    if line.starts_with('#') {
        return None;
    }
    let open = line.find('[')?;
    let close = open + line[open..].find(']')?;
    let task = line[..open].trim().to_string();
    let cpu = line[open + 1..close].trim().parse().ok()?;
    let mut rest = line[close + 1..].split_whitespace();
    // Flags column is optional depending on trace options.
    let mut tok = rest.next()?;
    if !tok.ends_with(':') {
        tok = rest.next()?;
    }
    let ts = tok.trim_end_matches(':');
    let (sec, frac) = ts.split_once('.')?;
    let frac_ns: u64 = format!("{frac:0<9}")[..9].parse().ok()?;
    let ts_ns = sec.parse::<u64>().ok()? * 1_000_000_000 + frac_ns;
    let name = rest.next()?.trim_end_matches(':').to_string();
    let detail = rest.collect::<Vec<_>>().join(" ");
    Some(Ev {
        task,
        cpu,
        ts_ns,
        name,
        detail,
        line: line.trim_end().to_string(),
    })
}

fn field<'a>(detail: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{key}=");
    let i = detail.find(&pat)? + pat.len();
    Some(detail[i..].split_whitespace().next().unwrap_or(""))
}

/// What a stretch of CPU time was spent on.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub kind: &'static str,
    pub name: String,
    pub overlap_ns: u64,
}

#[derive(Debug, Clone)]
pub struct Summary {
    pub activities: Vec<Activity>,
    /// Longest stretch inside the stall window with no event on this CPU.
    pub silent_ns: u64,
    pub before_silence: Option<String>,
    pub after_silence: Option<String>,
    pub events_in_window: usize,
}

/// Summarise one CPU's events over the stall `[from, to]` (monotonic ns).
pub fn summarise(evs: &[Ev], cpu: usize, from: u64, to: u64) -> Summary {
    let evs: Vec<&Ev> = evs.iter().filter(|e| e.cpu == cpu).collect();
    let mut acts: Vec<Activity> = Vec::new();
    let mut add = |kind: &'static str, name: String, a: u64, b: u64| {
        let (a, b) = (a.max(from), b.min(to));
        if b <= a {
            return;
        }
        match acts.iter_mut().find(|x| x.kind == kind && x.name == name) {
            Some(x) => x.overlap_ns += b - a,
            None => acts.push(Activity { kind, name, overlap_ns: b - a }),
        }
    };

    // Running task: from each sched_switch to the next.
    let mut cur: Option<(String, u64)> = None;
    // Nested handlers: (kind, name, start, key)
    let mut open: Vec<(&'static str, String, u64, String)> = Vec::new();
    let mut idle_since: Option<(String, u64)> = None;
    // A kernel log line: the time from it to the CPU's next event is what
    // printing it cost (the console write logs nothing while it runs).
    let mut printing: Option<(String, u64)> = None;
    for e in &evs {
        if let Some((t, s)) = printing.take() {
            add("printk", t, s, e.ts_ns);
        }
        match e.name.as_str() {
            "console" => {
                let mut t: String = e.detail.trim().chars().take(PRINTK_MAX).collect();
                if e.detail.trim().chars().count() > PRINTK_MAX {
                    t.push('…');
                }
                printing = Some((t, e.ts_ns));
            }
            "sched_switch" => {
                if let Some((t, s)) = cur.take() {
                    add("task", t, s, e.ts_ns);
                }
                let next = e.detail.split("==>").nth(1).map(str::trim).unwrap_or("");
                let comm = field(next, "next_comm").unwrap_or(next).to_string();
                let pid = field(next, "next_pid").unwrap_or("?");
                cur = Some((format!("{comm} (pid {pid})"), e.ts_ns));
            }
            "irq_handler_entry" => {
                let n = field(&e.detail, "name").unwrap_or("?");
                let irq = field(&e.detail, "irq").unwrap_or("?");
                open.push(("irq", format!("irq {irq} {n}"), e.ts_ns, format!("irq{irq}")));
            }
            "softirq_entry" => {
                // "vec=7 [action=SCHED]" -> "SCHED"
                let a = e
                    .detail
                    .split('[')
                    .nth(1)
                    .map(|s| s.trim_end_matches(']').trim_start_matches("action=").to_string());
                let v = field(&e.detail, "vec").unwrap_or("?");
                open.push(("softirq", a.unwrap_or_else(|| format!("vec {v}")), e.ts_ns, format!("soft{v}")));
            }
            "hrtimer_expire_entry" => {
                let f = field(&e.detail, "function").unwrap_or("?").to_string();
                let h = field(&e.detail, "hrtimer").unwrap_or("?");
                open.push(("hrtimer", f, e.ts_ns, format!("hr{h}")));
            }
            "workqueue_execute_start" => {
                let f = e.detail.split("function ").nth(1).unwrap_or("?").trim().to_string();
                let w = e.detail.split_whitespace().nth(2).unwrap_or("?").trim_end_matches(':');
                open.push(("work", f, e.ts_ns, format!("wq{w}")));
            }
            "irq_handler_exit" | "softirq_exit" | "hrtimer_expire_exit" | "workqueue_execute_end" => {
                let key = match e.name.as_str() {
                    "irq_handler_exit" => format!("irq{}", field(&e.detail, "irq").unwrap_or("?")),
                    "softirq_exit" => format!("soft{}", field(&e.detail, "vec").unwrap_or("?")),
                    "hrtimer_expire_exit" => format!("hr{}", field(&e.detail, "hrtimer").unwrap_or("?")),
                    _ => format!("wq{}", e.detail.split_whitespace().nth(2).unwrap_or("?").trim_end_matches(':')),
                };
                if let Some(i) = open.iter().rposition(|o| o.3 == key) {
                    let (kind, name, s, _) = open.remove(i);
                    add(kind, name, s, e.ts_ns);
                }
            }
            "cpu_idle" => {
                let st = field(&e.detail, "state").unwrap_or("?");
                if st == "4294967295" {
                    if let Some((s, t0)) = idle_since.take() {
                        add("idle", format!("idle state {s}"), t0, e.ts_ns);
                    }
                } else {
                    idle_since = Some((st.to_string(), e.ts_ns));
                }
            }
            _ => {}
        }
    }
    if let Some((t, s)) = cur {
        add("task", t, s, to);
    }
    for (kind, name, s, _) in open {
        add(kind, format!("{name} (no exit seen)"), s, to);
    }
    if let Some((s, t0)) = idle_since {
        add("idle", format!("idle state {s} (no exit seen)"), t0, to);
    }
    if let Some((t, s)) = printing {
        add("printk", t, s, to);
    }
    acts.sort_by(|a, b| b.overlap_ns.cmp(&a.overlap_ns));

    // Longest silence: gaps between consecutive events, clipped to the window.
    let mut stamps: Vec<u64> = evs.iter().map(|e| e.ts_ns).filter(|t| *t >= from && *t <= to).collect();
    stamps.insert(0, from);
    stamps.push(to);
    let mut silent = 0;
    let mut at = (from, to);
    for w in stamps.windows(2) {
        if w[1] - w[0] > silent {
            silent = w[1] - w[0];
            at = (w[0], w[1]);
        }
    }
    let before = evs.iter().rev().find(|e| e.ts_ns <= at.0).map(|e| e.line.clone());
    let after = evs.iter().find(|e| e.ts_ns >= at.1).map(|e| e.line.clone());
    Summary {
        activities: acts,
        silent_ns: silent,
        before_silence: before,
        after_silence: after,
        events_in_window: evs.iter().filter(|e| e.ts_ns >= from && e.ts_ns <= to).count(),
    }
}

/// The stall as the measuring thread saw it.
#[derive(Clone, Debug)]
pub struct Stall {
    pub cpu: usize,
    pub deadline_ns: u64,
    pub wake_ns: u64,
}

/// Result-file section for a caught stall.
pub fn report(tracer: &Tracer, stall: &Stall, threshold_us: u64, sidecar: &str) -> J {
    let raw = tracer.cpu_trace(stall.cpu);
    let evs: Vec<Ev> = raw.lines().filter_map(parse_line).collect();
    let s = summarise(&evs, stall.cpu, stall.deadline_ns, stall.wake_ns);
    let _ = std::fs::write(sidecar, &raw);
    let lead = 2_000_000; // 2 ms of context before the deadline
    let window: Vec<J> = evs
        .iter()
        .filter(|e| e.ts_ns + lead >= stall.deadline_ns && e.ts_ns <= stall.wake_ns + 200_000)
        .take(600)
        .map(|e| J::str(e.line.clone()))
        .collect();
    let late_us = (stall.wake_ns - stall.deadline_ns) as f64 / 1000.0;
    let stall_ns = (stall.wake_ns - stall.deadline_ns).max(1);
    J::Obj(vec![
        ("method", J::str("ftrace events, frozen on the first late wake-up")),
        ("threshold_us", J::Int(threshold_us as i64)),
        ("buffer_kb_per_cpu", J::Int(tracer.buffer_kb as i64)),
        ("events", J::Arr(EVENTS.iter().map(|e| J::str(*e)).collect())),
        ("cpu", J::Int(stall.cpu as i64)),
        ("late_us", J::Num(late_us)),
        ("deadline_mono_ns", J::Int(stall.deadline_ns as i64)),
        ("wake_mono_ns", J::Int(stall.wake_ns as i64)),
        ("events_in_stall", J::Int(s.events_in_window as i64)),
        ("silent_us", J::Num(s.silent_ns as f64 / 1000.0)),
        ("silent_share", J::Num(s.silent_ns as f64 / stall_ns as f64)),
        ("before_silence", J::opt_str(s.before_silence)),
        ("after_silence", J::opt_str(s.after_silence)),
        (
            "activities",
            J::Arr(
                s.activities
                    .iter()
                    .take(12)
                    .map(|a| {
                        J::Obj(vec![
                            ("kind", J::str(a.kind)),
                            ("name", J::str(a.name.clone())),
                            ("us", J::Num(a.overlap_ns as f64 / 1000.0)),
                            ("share", J::Num(a.overlap_ns as f64 / stall_ns as f64)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("window", J::Arr(window)),
        ("full_trace_file", J::str(sidecar)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "\
# tracer: nop
          <idle>-0       [002] d..2.  100.000000: cpu_idle: state=1 cpu_id=2
          <idle>-0       [002] dn.2.  100.001000: cpu_idle: state=4294967295 cpu_id=2
          <idle>-0       [002] d..2.  100.001010: sched_switch: prev_comm=swapper/2 prev_pid=0 prev_prio=120 prev_state=R ==> next_comm=kworker/2:1 next_pid=77 next_prio=120
     kworker/2:1-77      [002] ....   100.001020: workqueue_execute_start: work struct 00000000deadbeef: function vc4_hdmi_work
     kworker/2:1-77      [002] d.h1.  100.008100: irq_handler_entry: irq=11 name=arch_timer
     kworker/2:1-77      [002] d.h1.  100.008110: irq_handler_exit: irq=11 ret=handled
     kworker/2:1-77      [002] ....   100.008200: workqueue_execute_end: work struct 00000000deadbeef: function vc4_hdmi_work
     kworker/2:1-77      [002] d..2.  100.008210: sched_switch: prev_comm=kworker/2:1 prev_pid=77 prev_prio=120 prev_state=S ==> next_comm=jp-cpu2 next_pid=900 next_prio=0
";

    #[test]
    fn parses_lines() {
        let evs: Vec<Ev> = T.lines().filter_map(parse_line).collect();
        assert_eq!(evs.len(), 8);
        assert_eq!(evs[0].cpu, 2);
        assert_eq!(evs[0].ts_ns, 100_000_000_000);
        assert_eq!(evs[3].name, "workqueue_execute_start");
        assert_eq!(evs[4].task, "kworker/2:1-77");
    }

    #[test]
    fn finds_the_long_work_item_and_the_silence() {
        let evs: Vec<Ev> = T.lines().filter_map(parse_line).collect();
        // Thread due at 100.001000, woke at 100.008220.
        let s = summarise(&evs, 2, 100_001_000_000, 100_008_220_000);
        let top = &s.activities[0];
        assert_eq!(top.kind, "task");
        assert!(top.name.starts_with("kworker/2:1"));
        let work = s.activities.iter().find(|a| a.kind == "work").unwrap();
        assert_eq!(work.name, "vc4_hdmi_work");
        assert_eq!(work.overlap_ns, 7_180_000);
        assert_eq!(s.silent_ns, 7_080_000); // 100.001020 -> 100.008100
        assert!(s.before_silence.unwrap().contains("workqueue_execute_start"));
        assert!(s.after_silence.unwrap().contains("irq_handler_entry"));
    }

    // A kernel log line printed to a 115200-baud serial console by a task
    // on CPU 1: nothing at all is logged until the UART has sent it.
    const P: &str = "\
          <idle>-0       [001] d..2.  200.000000: sched_switch: prev_comm=swapper/1 prev_pid=0 prev_prio=120 prev_state=R ==> next_comm=wpa_supplicant next_pid=387 next_prio=120
  wpa_supplicant-387     [001] d..1.  200.000500: console: brcmfmac: brcmf_set_channel: set chanspec 0xd022 fail, reason -52
  wpa_supplicant-387     [001] d.h1.  200.007620: irq_handler_entry: irq=11 name=arch_timer
  wpa_supplicant-387     [001] d.h1.  200.007630: irq_handler_exit: irq=11 ret=handled
  wpa_supplicant-387     [001] d..2.  200.007640: sched_switch: prev_comm=wpa_supplicant prev_pid=387 prev_prio=120 prev_state=R+ ==> next_comm=jp-cpu1 next_pid=901 next_prio=0
";

    #[test]
    fn names_the_kernel_log_line_behind_a_stall() {
        let evs: Vec<Ev> = P.lines().filter_map(parse_line).collect();
        assert_eq!(evs[1].name, "console");
        // Thread due at 200.000600, woke at 200.007650.
        let s = summarise(&evs, 1, 200_000_600_000, 200_007_650_000);
        let p = s.activities.iter().find(|a| a.kind == "printk").unwrap();
        assert!(p.name.starts_with("brcmfmac: brcmf_set_channel"));
        assert_eq!(p.overlap_ns, 7_020_000); // 200.000600 -> 200.007620
        assert_eq!(s.silent_ns, 7_020_000);
        assert!(s.before_silence.unwrap().contains("console: brcmfmac"));
    }

    #[test]
    fn buffer_sizes() {
        assert_eq!(buffer_size("31 (expanded: 1408)\n"), "1408");
        assert_eq!(buffer_size("4096\n"), "4096");
    }

    #[test]
    fn selected_clock() {
        assert_eq!(selected("[local] global counter mono").as_deref(), Some("local"));
        assert_eq!(selected("local global [mono]").as_deref(), Some("mono"));
    }
}
