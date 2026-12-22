use std::any::Any;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{Stderr, Stdout, Write};
use std::sync::Mutex;

use chrono::{Datelike, Timelike};

use crate::channel::{Message, Severity};
use crate::markup::RESET;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    Brief,
    WithLine,
}

pub fn plain_listener<W: Write + Send + 'static>(
    writer: W,
    verbosity: Verbosity,
) -> impl Fn(&Message) + Send + Sync + 'static {
    write_lines(writer, verbosity, false)
}

pub fn color_listener<W: Write + Send + 'static>(
    writer: W,
    verbosity: Verbosity,
) -> impl Fn(&Message) + Send + Sync + 'static {
    enable_virtual_terminal(&writer);
    write_lines(writer, verbosity, true)
}

fn write_lines<W: Write + Send + 'static>(
    writer: W,
    verbosity: Verbosity,
    color: bool,
) -> impl Fn(&Message) + Send + Sync + 'static {
    let state = Mutex::new((writer, String::new()));
    move |message: &Message| {
        let mut state = state.lock().unwrap();
        let (writer, line) = &mut *state;
        line.clear();
        format_line(line, message, verbosity, color);
        let _ = writer.write_all(line.as_bytes());
    }
}

fn format_line(line: &mut String, message: &Message, verbosity: Verbosity, color: bool) {
    let time = message.time.naive_local();
    let style = color.then(|| severity_style(message.severity)).flatten();
    let (start, end) = style.map_or(("", ""), |start| (start, RESET));
    let _ = write!(
        line,
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {start}{:<8}{end} [{}] ",
        time.year(),
        time.month(),
        time.day(),
        time.hour(),
        time.minute(),
        time.second(),
        time.nanosecond() / 1_000_000,
        message.severity,
        message.channel
    );
    if verbosity == Verbosity::WithLine {
        let source = message.source();
        let (start, end) = if color { ("\x1b[90m", RESET) } else { ("", "") };
        let file = base_name(source.file());
        let _ = write!(line, "{start}{file}:{}{end}: ", source.line());
    }
    message.render_into(line, color);
    line.push('\n');
}

fn base_name(file: &str) -> &str {
    file.rsplit(['/', '\\']).next().unwrap_or(file)
}

fn severity_style(severity: Severity) -> Option<&'static str> {
    match severity {
        Severity::Debug => Some("\x1b[90m"),
        Severity::Info => None,
        Severity::Warning => Some("\x1b[93m"),
        Severity::Error => Some("\x1b[91m"),
        Severity::Critical => Some("\x1b[1;97;101m"),
    }
}

#[cfg(not(windows))]
fn enable_virtual_terminal(_writer: &dyn Any) {}

#[cfg(windows)]
fn enable_virtual_terminal(writer: &dyn Any) {
    use std::os::windows::io::{AsHandle, AsRawHandle};

    if let Some(file) = writer.downcast_ref::<File>() {
        console::enable(file.as_raw_handle());
    } else if let Some(out) = writer.downcast_ref::<Stdout>() {
        console::enable(out.as_handle().as_raw_handle());
    } else if let Some(err) = writer.downcast_ref::<Stderr>() {
        console::enable(err.as_handle().as_raw_handle());
    }
}

#[cfg(windows)]
mod console {
    use std::ffi::c_void;

    unsafe extern "system" {
        fn GetConsoleMode(handle: *mut c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: *mut c_void, mode: u32) -> i32;
    }

    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    pub fn enable(handle: *mut c_void) {
        let mut mode = 0;
        unsafe {
            if GetConsoleMode(handle, &mut mode) != 0 {
                SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}
