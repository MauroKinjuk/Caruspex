//! Output helpers: stdout and stderr writes that never panic (a closed pipe
//! is not an error worth dying for), and C-style padding by bytes.

use std::io::Write;
use std::sync::{Mutex, PoisonError};

use caruspex_record::LogView;

pub(crate) fn say(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

pub(crate) fn say_err(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

/// Prints the lines of -v. People post them, so they come without VIN and
/// serial numbers, like in the window; `raw` is --include-vin. With `aside`
/// they go to stderr, so JSON and CSV on stdout stay parseable.
pub(crate) fn verbose_log(raw: bool, aside: bool) -> impl Fn(&str) + Send + Sync + 'static {
    let view = Mutex::new(LogView::default());
    move |line: &str| {
        let line = match raw {
            true => format!("{line}\n"),
            false => {
                let mut view = view.lock().unwrap_or_else(PoisonError::into_inner);
                format!("{}\n", view.line(line))
            }
        };
        if aside { say_err(&line) } else { say(&line) }
    }
}

pub(crate) fn flush() {
    let _ = std::io::stdout().flush();
}

/// printf("%-Ns"): pads to `width` bytes, not characters, like the C library.
pub(crate) fn ljust(text: &str, width: usize) -> String {
    let mut s = text.to_string();
    while s.len() < width {
        s.push(' ');
    }
    s
}

/// printf("%Ns"): the same, padding on the left.
pub(crate) fn rjust(text: &str, width: usize) -> String {
    let mut s = String::new();
    while s.len() + text.len() < width {
        s.push(' ');
    }
    s.push_str(text);
    s
}
