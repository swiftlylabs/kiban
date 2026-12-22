use std::cell::Cell;
use std::fmt;
use std::panic::Location;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use chrono::{DateTime, FixedOffset, Local, TimeZone, Utc};

use crate::logger::{Action, Core, Entry, respond};
use crate::markup::{escape, render, render_into};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARNING",
            Self::Error => "ERROR",
            Self::Critical => "CRITICAL",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Message {
    pub time: DateTime<Local>,
    pub channel: Arc<str>,
    pub severity: Severity,
    markup: String,
    caller: &'static Location<'static>,
}

impl Message {
    pub fn text(&self) -> String {
        render(&self.markup, false)
    }

    pub fn ansi(&self) -> String {
        render(&self.markup, true)
    }

    pub fn source(&self) -> &'static Location<'static> {
        self.caller
    }

    pub(crate) fn render_into(&self, out: &mut String, color: bool) {
        render_into(out, &self.markup, color);
    }
}

// The local offset only changes on a whole second, and asking for it is slow on Windows.
fn local_now() -> DateTime<Local> {
    thread_local! {
        static OFFSET: Cell<Option<(i64, FixedOffset)>> = const { Cell::new(None) };
    }
    let utc = Utc::now();
    let offset = match OFFSET.get() {
        Some((second, offset)) if second == utc.timestamp() => offset,
        _ => {
            let offset = Local.offset_from_utc_datetime(&utc.naive_utc());
            OFFSET.set(Some((utc.timestamp(), offset)));
            offset
        }
    };
    DateTime::from_naive_utc_and_offset(utc.naive_utc(), offset)
}

pub struct Channel {
    pub(crate) name: Arc<str>,
    level: AtomicU8,
    core: Arc<Core>,
}

impl Channel {
    pub(crate) fn new(name: &str, core: Arc<Core>) -> Self {
        Self {
            name: name.into(),
            level: AtomicU8::new(Severity::Debug as u8),
            core,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set_level(&self, level: Severity) {
        self.level.store(level as u8, Ordering::Relaxed);
    }

    pub fn enabled(&self, severity: Severity) -> bool {
        severity as u8 >= self.level.load(Ordering::Relaxed)
    }

    #[track_caller]
    pub fn log(&self, severity: Severity, markup: &str) {
        if self.enabled(severity) {
            self.emit(severity, Location::caller(), || markup.to_owned());
        }
    }

    #[track_caller]
    pub fn log_fmt(&self, severity: Severity, args: fmt::Arguments<'_>) {
        if self.enabled(severity) {
            self.emit(severity, Location::caller(), || escape(&fmt::format(args)));
        }
    }

    #[track_caller]
    pub fn debug(&self, markup: &str) {
        self.log(Severity::Debug, markup);
    }

    #[track_caller]
    pub fn info(&self, markup: &str) {
        self.log(Severity::Info, markup);
    }

    #[track_caller]
    pub fn warning(&self, markup: &str) {
        self.log(Severity::Warning, markup);
    }

    #[track_caller]
    pub fn error(&self, markup: &str) {
        self.log(Severity::Error, markup);
    }

    #[track_caller]
    pub fn critical(&self, markup: &str) {
        self.log(Severity::Critical, markup);
    }

    fn emit(
        &self,
        severity: Severity,
        caller: &'static Location<'static>,
        markup: impl FnOnce() -> String,
    ) {
        if !self.core.in_use() {
            return;
        }
        let listeners = self.core.listeners();
        let policy = self.core.policy();
        let heard = listeners.iter().any(|listener| listener.hears(&self.name));
        if !heard && policy.is_none() {
            return;
        }
        let message = Message {
            time: local_now(),
            channel: self.name.clone(),
            severity,
            markup: markup(),
            caller,
        };
        let Some(policy) = policy else {
            self.core.push(Entry::Message { message, listeners });
            return;
        };
        if heard {
            self.core.push(Entry::Message {
                message: message.clone(),
                listeners,
            });
        }
        let action = (*policy)(&message);
        if action != Action::Continue {
            self.core.flush();
            respond(action, &message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_local_time_matches_chrono() {
        for _ in 0..3 {
            let ours = local_now();
            let theirs = Local::now();
            assert_eq!(ours.offset(), theirs.offset());
            assert_eq!((theirs - ours).num_seconds(), 0);
        }
    }
}
