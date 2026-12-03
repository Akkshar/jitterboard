//! Kernel log lines written while measuring, read from /dev/kmsg.
//!
//! On a kernel without PREEMPT_RT, a line that reaches a serial console is
//! sent with interrupts off: at 115200 baud an 80-character line holds a CPU
//! for about 7 ms. Counting the lines logged during a run, and the ones the
//! console printed, turns "a 7 ms stall" into "a 7 ms stall and 278 driver
//! errors on the serial console". Only counts go into the result file: log
//! text can carry addresses and serial numbers, so it is shown on the
//! terminal and never saved.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;

pub struct Watch(File);

pub struct Line {
    pub level: u8,
    pub text: String,
}

impl Watch {
    /// Opens /dev/kmsg after its newest record. None without permission.
    pub fn start() -> Option<Watch> {
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/kmsg")
            .ok()?;
        f.seek(SeekFrom::End(0)).ok()?;
        Some(Watch(f))
    }

    /// Every record logged since `start`. Each read returns one record;
    /// EPIPE means older records were overwritten (skip on), EAGAIN that
    /// there are no more.
    pub fn finish(mut self) -> (Vec<Line>, bool) {
        let mut out = Vec::new();
        let mut lost = false;
        let mut buf = vec![0u8; 8192];
        loop {
            match self.0.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend(parse(&buf[..n])),
                Err(e) if e.raw_os_error() == Some(libc::EPIPE) => lost = true,
                Err(_) => break,
            }
        }
        (out, lost)
    }
}

/// "3,1234,5678,-;brcmfmac: text\n SUBSYSTEM=..." -> level 3, "brcmfmac: text".
pub fn parse(rec: &[u8]) -> Option<Line> {
    let s = String::from_utf8_lossy(rec);
    let (head, rest) = s.split_once(';')?;
    let prio: u32 = head.split(',').next()?.parse().ok()?;
    Some(Line { level: (prio & 7) as u8, text: rest.lines().next().unwrap_or("").to_string() })
}

/// `text` with numbers blanked out: decimal digits and whole `0x…` hex
/// numbers, so "chanspec 0xd022" and "chanspec 0xd02a" read the same.
fn shape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '0' && matches!(chars.peek(), Some('x' | 'X')) {
            chars.next();
            while chars.peek().is_some_and(char::is_ascii_hexdigit) {
                chars.next();
            }
            out.push_str("0x#");
        } else {
            out.push(if c.is_ascii_digit() { '#' } else { c });
        }
    }
    out
}

/// The most repeated line among `lines`, numbers ignored (see `shape`), with
/// how often it appeared.
pub fn most_common(lines: &[&Line]) -> Option<(String, usize)> {
    let mut groups: Vec<(String, String, usize)> = Vec::new();
    for l in lines {
        let key = shape(&l.text);
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.2 += 1,
            None => groups.push((key, l.text.clone(), 1)),
        }
    }
    groups.into_iter().max_by_key(|g| g.2).map(|g| (g.1, g.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records() {
        let l = parse(b"3,4321,9087654321,-;brcmfmac: brcmf_set_channel: set chanspec 0xd022 fail, reason -52\n").unwrap();
        assert_eq!(l.level, 3);
        assert_eq!(l.text, "brcmfmac: brcmf_set_channel: set chanspec 0xd022 fail, reason -52");
        // facility 0 (kernel) vs. a user-space line written to /dev/kmsg (facility 1)
        assert_eq!(parse(b"14,7,1,-;hello").unwrap().level, 6);
        // continuation lines carry device properties, not message text
        assert_eq!(parse(b"6,8,2,-;usb 1-1: new device\n SUBSYSTEM=usb\n DEVICE=c189:1\n").unwrap().text, "usb 1-1: new device");
        assert!(parse(b"garbage").is_none());
    }

    #[test]
    fn groups_lines_that_differ_only_in_numbers() {
        let a = Line { level: 3, text: "set chanspec 0xd022 fail".into() };
        let b = Line { level: 3, text: "set chanspec 0xd02a fail".into() };
        let c = Line { level: 4, text: "something else".into() };
        let d = Line { level: 3, text: "set chanspec 0xd09d fail".into() };
        let (text, n) = most_common(&[&c, &a, &b, &d]).unwrap();
        assert_eq!((text.as_str(), n), ("set chanspec 0xd022 fail", 3));
        assert_eq!(shape("usb 1-1.2: 0xBEEF at 12 ms"), "usb #-#.#: 0x# at ## ms");
        assert!(most_common(&[]).is_none());
    }
}
