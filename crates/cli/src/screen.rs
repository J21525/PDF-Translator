//! Progress in the terminal.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

/// One line that is written over and over. Where the output goes to a file, each change gets a line of its own.
pub struct Status {
    live: bool,
    last: String,
}

impl Status {
    pub fn new() -> Self {
        Status {
            live: io::stderr().is_terminal(),
            last: String::new(),
        }
    }

    pub fn show(&mut self, text: String) {
        if text == self.last {
            return;
        }
        if self.live {
            let width = self.last.chars().count();
            eprint!("\r{text:<width$}");
            let _ = io::stderr().flush();
        } else {
            eprintln!("{text}");
        }
        self.last = text;
    }

    /// Leave the line as it is and go to the next one.
    pub fn end(&mut self) {
        if self.live && !self.last.is_empty() {
            eprintln!();
        }
        self.last.clear();
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        self.end();
    }
}

/// Guesses the time that is left from how long the work took so far.
pub struct Clock {
    /// When the first number came, and that number: what was ready from an earlier run took no time.
    first: Option<(Instant, u8)>,
}

impl Clock {
    pub fn new() -> Self {
        Clock { first: None }
    }

    pub fn left(&mut self, percent: u8) -> Option<String> {
        let (start, from) = *self.first.get_or_insert((Instant::now(), percent));
        remaining(start.elapsed(), from, percent)
    }
}

fn remaining(passed: Duration, from: u8, percent: u8) -> Option<String> {
    if percent >= 100 || percent < from.saturating_add(3) {
        return None;
    }
    let left = passed.as_secs_f32() * f32::from(100 - percent) / f32::from(percent - from);
    Some(format!("about {} left", duration(left)))
}

pub fn duration(seconds: f32) -> String {
    match seconds {
        s if s < 10.0 => format!("{s:.1} s"),
        s if s < 90.0 => format!("{s:.0} s"),
        s if s < 600.0 => format!("{} min {} s", s as u32 / 60, s as u32 % 60),
        s if s < 5400.0 => format!("{:.0} min", s / 60.0),
        s => format!("{:.1} h", s / 3600.0),
    }
}

/// A size in MB or GB, as shops and download pages count them.
pub fn size(bytes: u64) -> String {
    match bytes as f64 {
        b if b >= 1e9 => format!("{:.2} GB", b / 1e9),
        b => format!("{:.0} MB", b / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_leaves_out_what_was_ready_before() {
        let minute = Duration::from_secs(60);
        assert_eq!(remaining(minute, 50, 51), None);
        assert_eq!(
            remaining(minute, 50, 75).as_deref(),
            Some("about 60 s left")
        );
        assert_eq!(remaining(minute, 50, 100), None);
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(duration(9.64), "9.6 s");
        assert_eq!(duration(100.0), "1 min 40 s");
        assert_eq!(duration(600.0), "10 min");
        assert_eq!(size(1_348_432_160), "1.35 GB");
        assert_eq!(size(82_536_565), "83 MB");
    }
}
