//! jitterprobe: Linux real-time wake-up latency, per CPU, as a
//! jitterboard result file. See `jitterprobe --help`.

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod hist;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod json;
#[cfg(target_os = "linux")]
mod kmsg;
#[cfg(target_os = "linux")]
mod load;
#[cfg(target_os = "linux")]
mod measure;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod sysinfo;
#[cfg(target_os = "linux")]
mod trace;

#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = run::run() {
        eprintln!("jitterprobe: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("jitterprobe measures Linux scheduling latency; run it on the Linux machine you want to test.");
    std::process::exit(2);
}
