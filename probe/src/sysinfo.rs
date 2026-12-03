//! What machine and kernel a result came from. Only reads files that any
//! user can read (a few root-only ones are tried and skipped if denied).
//! Deliberately leaves out the hostname, serial numbers and the full
//! kernel command line (root= and UUIDs).

use crate::json::J;
use std::fs;

fn read(path: &str) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    (!s.is_empty()).then_some(s)
}

/// "0-3,6" -> [0,1,2,3,6]
pub fn parse_cpu_list(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in s.trim().split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                    out.extend(a..=b);
                }
            }
            None => {
                if let Ok(a) = part.parse() {
                    out.push(a);
                }
            }
        }
    }
    out
}

pub fn online_cpus() -> Vec<usize> {
    read("/sys/devices/system/cpu/online")
        .map(|s| parse_cpu_list(&s))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| (0..std::thread::available_parallelism().map_or(1, |n| n.get())).collect())
}

fn arm_part(implementer: &str, part: &str) -> Option<&'static str> {
    if implementer != "0x41" {
        return None;
    }
    Some(match part {
        "0xd03" => "Cortex-A53",
        "0xd04" => "Cortex-A35",
        "0xd05" => "Cortex-A55",
        "0xd07" => "Cortex-A57",
        "0xd08" => "Cortex-A72",
        "0xd09" => "Cortex-A73",
        "0xd0a" => "Cortex-A75",
        "0xd0b" => "Cortex-A76",
        "0xd0c" => "Neoverse-N1",
        "0xd0d" => "Cortex-A77",
        "0xd40" => "Neoverse-V1",
        "0xd41" => "Cortex-A78",
        "0xd44" => "Cortex-X1",
        "0xd46" => "Cortex-A510",
        "0xd47" => "Cortex-A710",
        "0xd49" => "Neoverse-N2",
        "0xd4b" => "Cortex-A78C",
        "0xd4d" => "Cortex-A715",
        "0xd80" => "Cortex-A520",
        "0xd81" => "Cortex-A720",
        _ => return None,
    })
}

fn cpu_name() -> Option<String> {
    let info = read("/proc/cpuinfo")?;
    let field = |key: &str| {
        info.lines()
            .find(|l| l.split(':').next().map(str::trim) == Some(key))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
    };
    if let Some(m) = field("model name") {
        return Some(m);
    }
    let parts: Vec<&str> = info
        .lines()
        .filter(|l| l.starts_with("CPU part"))
        .filter_map(|l| l.split_once(':').map(|(_, v)| v.trim()))
        .collect();
    let imp = field("CPU implementer").unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    for p in parts {
        let n = arm_part(&imp, p).map_or_else(|| format!("part {p}"), str::to_string);
        if !names.contains(&n) {
            names.push(n);
        }
    }
    if names.is_empty() { field("Hardware") } else { Some(names.join(" + ")) }
}

fn model() -> Option<String> {
    if let Some(m) = read("/proc/device-tree/model") {
        return Some(m);
    }
    let vendor = read("/sys/class/dmi/id/sys_vendor");
    let product = read("/sys/class/dmi/id/product_name");
    let generic = |s: &str| {
        let l = s.to_lowercase();
        l.contains("to be filled") || l.contains("system product name") || l == "default string"
    };
    let product = match product {
        Some(p) if generic(&p) => read("/sys/class/dmi/id/board_name"),
        p => p,
    };
    match (vendor, product) {
        (Some(v), Some(p)) if !p.starts_with(&v) => Some(format!("{v} {p}")),
        (_, Some(p)) => Some(p),
        (Some(v), None) => Some(v),
        _ => None,
    }
}

fn uname() -> (String, String, String) {
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    unsafe { libc::uname(&mut u) };
    let s = |f: &[libc::c_char]| {
        let bytes: Vec<u8> = f.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (s(&u.release), s(&u.version), s(&u.machine))
}

/// Preemption model as the kernel reports it.
pub fn preempt_model(version: &str) -> String {
    if read("/sys/kernel/realtime").as_deref() == Some("1") || version.contains("PREEMPT_RT") {
        return "PREEMPT_RT".into();
    }
    if version.contains("PREEMPT_DYNAMIC") {
        // "none voluntary (full)" - the parenthesised one is active (debugfs, root only).
        if let Some(s) = read("/sys/kernel/debug/sched/preempt") {
            if let Some(active) = s.split_whitespace().find(|w| w.starts_with('(')) {
                return format!("PREEMPT_DYNAMIC {}", active.trim_matches(|c| c == '(' || c == ')'));
            }
        }
        return "PREEMPT_DYNAMIC".into();
    }
    if version.contains("PREEMPT") {
        return "PREEMPT".into();
    }
    "none or voluntary".into()
}

/// Boot parameters that change latency; everything else stays private.
const CMDLINE_KEYS: &[&str] = &[
    "isolcpus", "nohz_full", "nohz", "rcu_nocbs", "rcu_nocb_poll", "irqaffinity", "threadirqs",
    "preempt", "idle", "processor.max_cstate", "intel_idle.max_cstate", "cpuidle.off", "mitigations",
    "nosmt", "skew_tick", "intel_pstate", "tsc", "nosoftlockup", "nowatchdog", "nmi_watchdog",
    "transparent_hugepage", "kthread_cpus", "housekeeping", "audit", "module_blacklist",
    "pcie_aspm", "pcie_port_pm", "nvme_core.default_ps_max_latency_us", "cpufreq.default_governor",
];

fn cmdline() -> J {
    let Some(line) = read("/proc/cmdline") else { return J::Obj(vec![]) };
    let mut fields = Vec::new();
    for tok in line.split_whitespace() {
        let (k, v) = tok.split_once('=').unwrap_or((tok, ""));
        if let Some(key) = CMDLINE_KEYS.iter().find(|c| **c == k) {
            fields.push((*key, if v.is_empty() { J::Bool(true) } else { J::str(v) }));
        }
    }
    J::Obj(fields)
}

/// Where kernel log lines go, and which of them get there. On a non-RT
/// kernel each line printed to a serial console holds one CPU with
/// interrupts off until the UART has sent it (87 µs per character at
/// 115200 baud), so a chatty driver plus a serial console is a stall.
pub struct Console {
    pub boot: Vec<String>,
    pub enabled: Vec<String>,
    pub loglevel: Option<i64>,
}

impl Console {
    pub fn read() -> Console {
        let boot = read("/proc/cmdline")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|t| t.strip_prefix("console=").map(str::to_string))
            .collect();
        // /proc/consoles: "ttyAMA10             -W- (E   p a)  204:74"
        let enabled = read("/proc/consoles")
            .unwrap_or_default()
            .lines()
            .filter(|l| l.split('(').nth(1).is_some_and(|f| f.contains('E')))
            .filter_map(|l| l.split_whitespace().next().map(str::to_string))
            .collect();
        let loglevel = read("/proc/sys/kernel/printk")
            .and_then(|v| v.split_whitespace().next().and_then(|n| n.parse::<i64>().ok()));
        Console { boot, enabled, loglevel }
    }

    pub fn json(&self) -> J {
        J::Obj(vec![
            ("boot", J::Arr(self.boot.iter().cloned().map(J::Str).collect())),
            ("enabled", J::Arr(self.enabled.iter().cloned().map(J::Str).collect())),
            ("loglevel", self.loglevel.map_or(J::Null, J::Int)),
        ])
    }

    /// The serial console that stalls this kernel, as (device, baud): one
    /// set with a baud rate at boot and still enabled, on a kernel without
    /// PREEMPT_RT, with a log level that lets error lines through (> 3).
    /// Serial devices have letters after "tty" (ttyS0, ttyAMA10); tty1 is a
    /// virtual terminal.
    pub fn serial_stall(&self, preempt: &str) -> Option<(String, u32)> {
        if preempt.contains("PREEMPT_RT") || self.loglevel.is_none_or(|l| l <= 3) {
            return None;
        }
        self.boot.iter().find_map(|b| {
            let (dev, opts) = b.split_once(',')?;
            let kind = dev.strip_prefix("tty")?.trim_end_matches(|c: char| c.is_ascii_digit());
            if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_alphabetic()) {
                return None;
            }
            if !self.enabled.is_empty() && !self.enabled.iter().any(|e| e == dev) {
                return None;
            }
            let digits: String = opts.chars().take_while(char::is_ascii_digit).collect();
            Some((dev.to_string(), digits.parse().ok().filter(|b| *b > 0)?))
        })
    }
}

fn kernel_config(release: &str) -> (Option<f64>, Option<bool>) {
    let Some(cfg) = read(&format!("/boot/config-{release}")) else { return (None, None) };
    let get = |k: &str| cfg.lines().find_map(|l| l.strip_prefix(k).map(str::to_string));
    let hz = get("CONFIG_HZ=").and_then(|v| v.parse().ok());
    let nohz_full = Some(get("CONFIG_NO_HZ_FULL=").as_deref() == Some("y"));
    (hz, nohz_full)
}

fn os_release() -> Option<String> {
    let s = read("/etc/os-release")?;
    s.lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_string())
}

fn governors(cpus: &[usize]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in cpus {
        if let Some(g) = read(&format!("/sys/devices/system/cpu/cpu{c}/cpufreq/scaling_governor")) {
            if !out.contains(&g) {
                out.push(g);
            }
        }
    }
    out
}

fn freq_range(cpus: &[usize]) -> J {
    let mut lo = u64::MAX;
    let mut hi = 0u64;
    for c in cpus {
        let p = format!("/sys/devices/system/cpu/cpu{c}/cpufreq/");
        if let Some(v) = read(&(p.clone() + "scaling_min_freq")).and_then(|v| v.parse().ok()) {
            lo = lo.min(v);
        }
        if let Some(v) = read(&(p + "scaling_max_freq")).and_then(|v| v.parse().ok()) {
            hi = hi.max(v);
        }
    }
    if hi == 0 {
        return J::Null;
    }
    J::Obj(vec![("min_khz", J::Int(lo as i64)), ("max_khz", J::Int(hi as i64))])
}

/// Laptops: on battery the CPUs sit in deeper idle states and lower clocks,
/// and the firmware power profile (quiet / balanced / performance) changes
/// both. Null where the machine reports neither (most boards).
fn power() -> J {
    let mut on_ac: Option<bool> = None;
    if let Ok(dir) = fs::read_dir("/sys/class/power_supply") {
        for e in dir.flatten() {
            let p = e.path().to_string_lossy().into_owned();
            if read(&format!("{p}/type")).as_deref() == Some("Mains") {
                if let Some(v) = read(&format!("{p}/online")) {
                    on_ac = Some(on_ac.unwrap_or(false) || v == "1");
                }
            }
        }
    }
    let profile = read("/sys/firmware/acpi/platform_profile");
    if on_ac.is_none() && profile.is_none() {
        return J::Null;
    }
    J::Obj(vec![("on_ac", on_ac.map_or(J::Null, J::Bool)), ("platform_profile", J::opt_str(profile))])
}

pub struct Virt {
    pub virtualized: bool,
    pub wsl: bool,
}

pub fn virtualization() -> Virt {
    let wsl = read("/proc/version").is_some_and(|v| v.to_lowercase().contains("microsoft"));
    let hyper_flag = read("/proc/cpuinfo").is_some_and(|c| {
        c.lines()
            .find(|l| l.starts_with("flags"))
            .is_some_and(|l| l.split_whitespace().any(|f| f == "hypervisor"))
    });
    let dmi = read("/sys/class/dmi/id/product_name").unwrap_or_default().to_lowercase();
    let vm_dmi = ["virtual", "kvm", "vmware", "qemu", "hvm domu", "bochs"].iter().any(|k| dmi.contains(k));
    Virt {
        virtualized: wsl || hyper_flag || vm_dmi,
        wsl,
    }
}

/// Hottest thermal zone in °C.
pub fn max_temp_c() -> Option<f64> {
    let mut best: Option<f64> = None;
    let dir = fs::read_dir("/sys/class/thermal").ok()?;
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        if let Some(t) = read(&format!("/sys/class/thermal/{name}/temp")).and_then(|v| v.parse::<f64>().ok()) {
            let c = t / 1000.0;
            best = Some(best.map_or(c, |b: f64| b.max(c)));
        }
    }
    best
}

fn vcgencmd(args: &[&str], prefix: &str) -> Option<String> {
    let out = std::process::Command::new("vcgencmd").args(args).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.trim().strip_prefix(prefix).map(str::to_string)
}

/// Raspberry Pi firmware throttle flags, if `vcgencmd` exists.
pub fn pi_throttled() -> Option<String> {
    vcgencmd(&["get_throttled"], "throttled=")
}

/// Raspberry Pi firmware soft temperature limit in °C (85 by default).
pub fn pi_temp_limit() -> Option<f64> {
    vcgencmd(&["get_config", "temp_limit"], "temp_limit=")?.parse().ok()
}

pub struct Kernel {
    pub release: String,
    pub preempt: String,
}

/// Static description of the machine.
pub fn describe() -> (J, Kernel) {
    let (release, version, machine) = uname();
    let preempt = preempt_model(&version);
    let (hz, nohz_full) = kernel_config(&release);
    let online = online_cpus();
    let virt = virtualization();
    let j = J::Obj(vec![
        ("model", J::opt_str(model())),
        ("cpu", J::opt_str(cpu_name())),
        ("arch", J::str(machine)),
        ("cpus_online", J::Int(online.len() as i64)),
        ("smt_active", read("/sys/devices/system/cpu/smt/active").map_or(J::Null, |s| J::Bool(s == "1"))),
        (
            "kernel",
            J::Obj(vec![
                ("release", J::str(release.clone())),
                ("version", J::str(version)),
                ("preempt", J::str(preempt.clone())),
                ("hz", J::opt_num(hz)),
                ("nohz_full_config", nohz_full.map_or(J::Null, J::Bool)),
                ("cmdline", cmdline()),
                ("console", Console::read().json()),
            ]),
        ),
        ("distro", J::opt_str(os_release())),
        ("clocksource", J::opt_str(read("/sys/devices/system/clocksource/clocksource0/current_clocksource"))),
        ("governors", J::Arr(governors(&online).into_iter().map(J::Str).collect())),
        ("freq", freq_range(&online)),
        ("power", power()),
        ("virtualized", J::Bool(virt.virtualized)),
        ("wsl", J::Bool(virt.wsl)),
    ]);
    (j, Kernel { release, preempt })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_lists() {
        assert_eq!(parse_cpu_list("0-3"), vec![0, 1, 2, 3]);
        assert_eq!(parse_cpu_list("0,2-3,7\n"), vec![0, 2, 3, 7]);
        assert_eq!(parse_cpu_list(""), Vec::<usize>::new());
    }

    fn con(boot: &[&str], enabled: &[&str], level: i64) -> Console {
        Console {
            boot: boot.iter().map(|s| s.to_string()).collect(),
            enabled: enabled.iter().map(|s| s.to_string()).collect(),
            loglevel: Some(level),
        }
    }

    #[test]
    fn finds_the_serial_console_that_stalls() {
        let pi = con(&["tty1", "ttyAMA10,115200"], &["tty1", "ttyAMA10"], 4);
        assert_eq!(pi.serial_stall("PREEMPT"), Some(("ttyAMA10".into(), 115200)));
        assert_eq!(pi.serial_stall("PREEMPT_DYNAMIC voluntary"), Some(("ttyAMA10".into(), 115200)));
        assert_eq!(pi.serial_stall("PREEMPT_RT"), None, "RT prints from a thread");
        assert_eq!(con(&["ttyAMA10,115200"], &["ttyAMA10"], 3).serial_stall("PREEMPT"), None, "dmesg -n 3");
        assert_eq!(con(&["tty1"], &["tty1"], 7).serial_stall("PREEMPT"), None, "a VT is not serial");
        assert_eq!(con(&["ttyS0,9600n8"], &[], 7).serial_stall("PREEMPT"), Some(("ttyS0".into(), 9600)));
        assert_eq!(con(&["ttyS0,115200"], &["tty0"], 7).serial_stall("PREEMPT"), None, "not enabled");
        assert_eq!(con(&["ttyS0"], &["ttyS0"], 7).serial_stall("PREEMPT"), None, "no baud rate given");
    }
}
