use std::io::{Read, Write};
use std::ops::{Bound, RangeBounds};
use std::sync::atomic::Ordering;

use crate::app::App;
use crate::error::Error;
use crate::flag::{Flags, Slot};

type Handler<G> = Box<dyn Fn(&mut Invocation<'_, G>, Vec<Slot>) -> Result<(), Error> + Send + Sync>;
type ArgCompleter = Box<dyn Fn(&[String], &str) -> Vec<String> + Send + Sync>;

pub(crate) enum Action<G: Flags> {
    Group,
    Run {
        slots: fn() -> Vec<Slot>,
        handler: Handler<G>,
    },
    Help,
    Completion,
}

pub struct Command<G: Flags = ()> {
    pub(crate) name: String,
    pub(crate) summary: String,
    pub(crate) description: String,
    pub(crate) usage: String,
    pub(crate) min_args: usize,
    pub(crate) max_args: Option<usize>,
    pub(crate) complete_args: Option<ArgCompleter>,
    pub(crate) action: Action<G>,
    pub(crate) commands: Vec<Command<G>>,
}

impl<G: Flags> Command<G> {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            summary: String::new(),
            description: String::new(),
            usage: String::new(),
            min_args: 0,
            max_args: Some(0),
            complete_args: None,
            action: Action::Group,
            commands: Vec::new(),
        }
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn args(mut self, usage: impl Into<String>, count: impl RangeBounds<usize>) -> Self {
        self.usage = usage.into();
        self.min_args = match count.start_bound() {
            Bound::Included(&n) => n,
            Bound::Excluded(&n) => n.saturating_add(1),
            Bound::Unbounded => 0,
        };
        self.max_args = match count.end_bound() {
            Bound::Included(&n) => Some(n),
            Bound::Excluded(&n) => Some(n.saturating_sub(1)),
            Bound::Unbounded => None,
        };
        self
    }

    pub fn complete_args(
        mut self,
        values: impl Fn(&[String], &str) -> Vec<String> + Send + Sync + 'static,
    ) -> Self {
        self.complete_args = Some(Box::new(values));
        self
    }

    pub fn run<F: Flags>(
        mut self,
        handler: impl Fn(&mut Invocation<'_, G>, F) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Self {
        self.action = Action::Run {
            slots: F::slots,
            handler: Box::new(move |invocation, slots| {
                let flags = F::from_slots(slots).expect("every flag has a value of its type");
                handler(invocation, flags)
            }),
        };
        self
    }

    pub fn command(mut self, command: Command<G>) -> Self {
        self.commands.push(command);
        self
    }

    pub(crate) fn child(&self, name: &str) -> Option<&Self> {
        self.commands.iter().find(|child| child.name == name)
    }
}

pub struct Invocation<'a, G: Flags = ()> {
    pub args: Vec<String>,
    pub global: G,
    pub stdin: &'a mut dyn Read,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
    pub(crate) app: &'a App<G>,
}

impl<G: Flags> Invocation<'_, G> {
    pub fn call<S: AsRef<str>>(&mut self, args: impl IntoIterator<Item = S>) -> Result<(), Error> {
        self.app
            .run_line(args, self.stdin, self.stdout, self.stderr)
    }

    pub fn output<S: AsRef<str>>(
        &mut self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<String, Error> {
        let mut out = Vec::new();
        self.app.run_line(args, self.stdin, &mut out, self.stderr)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn cancelled(&self) -> bool {
        self.app.cancelled.load(Ordering::Relaxed)
    }
}
