use std::io::{Read, Write};

use crate::app::App;
use crate::command::{Action, Command, Invocation};
use crate::error::Error;
use crate::flag::{Flags, Slot, dashed};
use kiban_logging::Severity;

#[derive(Clone, Copy)]
pub(crate) enum Place {
    Local(usize),
    Global(usize),
}

pub(crate) struct Line<'a, G: Flags> {
    pub(crate) app: &'a App<G>,
    pub(crate) command: &'a Command<G>,
    path: Vec<&'a str>,
    pub(crate) local: Vec<Slot>,
    pub(crate) global: Vec<Slot>,
    pub(crate) args: Vec<String>,
    pub(crate) pending: Option<Place>,
    local_given: Option<String>,
    pub(crate) only_args: bool,
    help: bool,
    version: bool,
}

impl<'a, G: Flags> Line<'a, G> {
    pub(crate) fn new(app: &'a App<G>) -> Self {
        let mut line = Self {
            app,
            command: &app.root,
            path: Vec::new(),
            local: Vec::new(),
            global: G::slots(),
            args: Vec::new(),
            pending: None,
            local_given: None,
            only_args: false,
            help: false,
            version: false,
        };
        line.enter(&app.root);
        line
    }

    fn enter(&mut self, command: &'a Command<G>) {
        self.command = command;
        self.path.push(&command.name);
        self.local = match &command.action {
            Action::Run { slots, .. } => slots(),
            _ => Vec::new(),
        };
    }

    pub(crate) fn name(&self) -> String {
        self.path.join(" ")
    }

    pub(crate) fn usage(&self, message: String) -> Error {
        Error::Usage {
            message,
            command: Some(self.name()),
        }
    }

    pub(crate) fn find(&self, name: &str) -> Option<Place> {
        let mut chars = name.chars();
        let letter = chars.next().filter(|_| chars.next().is_none());
        let find = |slots: &[Slot]| {
            letter
                .and_then(|letter| slots.iter().position(|slot| slot.short == Some(letter)))
                .or_else(|| slots.iter().position(|slot| slot.name == name))
        };
        find(&self.local)
            .map(Place::Local)
            .or_else(|| find(&self.global).map(Place::Global))
    }

    pub(crate) fn slot(&self, place: Place) -> &Slot {
        match place {
            Place::Local(i) => &self.local[i],
            Place::Global(i) => &self.global[i],
        }
    }

    pub(crate) fn add(&mut self, token: &str) -> Result<(), String> {
        if let Some(place) = self.pending.take() {
            return self.set(place, token);
        }
        if self.only_args || token.len() < 2 || !token.starts_with('-') {
            return self.operand(token);
        }
        if token == "--" {
            self.only_args = true;
            return Ok(());
        }
        let body = token.strip_prefix("--").unwrap_or(&token[1..]);
        self.option(token, body)
    }

    fn option(&mut self, token: &str, body: &str) -> Result<(), String> {
        let (name, value) = match body.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (body, None),
        };
        if let Some(place) = self.find(name) {
            self.used(place);
            return match value {
                Some(value) => self.set(place, value),
                None if self.slot(place).switch => self.set(place, "true"),
                None => {
                    self.pending = Some(place);
                    Ok(())
                }
            };
        }
        match name {
            "help" | "h" => self.help = true,
            "version" if self.app.version.is_some() => self.version = true,
            _ if !token.starts_with("--") && name.chars().count() > 1 => {
                return self.group(token, body);
            }
            _ => {
                let written = token.split('=').next().unwrap_or(token);
                return Err(format!("unknown flag {written}"));
            }
        }
        Ok(())
    }

    // As in -vs3: switches follow each other, and a flag with a value takes the rest of the word.
    fn group(&mut self, token: &str, body: &str) -> Result<(), String> {
        for (i, letter) in body.char_indices() {
            let (name, rest) = body[i..].split_at(letter.len_utf8());
            let Some(place) = self.find(name) else {
                if letter == 'h' {
                    self.help = true;
                    continue;
                }
                return Err(format!("unknown flag -{letter} in {token}"));
            };
            self.used(place);
            let attached = rest.strip_prefix('=');
            if self.slot(place).switch && attached.is_none() {
                self.set(place, "true")?;
                continue;
            }
            if rest.is_empty() {
                self.pending = Some(place);
                return Ok(());
            }
            return self.set(place, attached.unwrap_or(rest));
        }
        Ok(())
    }

    fn used(&mut self, place: Place) {
        if matches!(place, Place::Local(_)) {
            self.local_given = Some(self.slot(place).dashed());
        }
    }

    fn set(&mut self, place: Place, value: &str) -> Result<(), String> {
        let slot = match place {
            Place::Local(i) => &mut self.local[i],
            Place::Global(i) => &mut self.global[i],
        };
        slot.set(value)
            .map_err(|error| format!("invalid value {value:?} for {}: {error}", slot.dashed()))
    }

    fn operand(&mut self, token: &str) -> Result<(), String> {
        if self.args.is_empty() && !self.only_args {
            if let Some(child) = self.command.child(token) {
                if let Some(flag) = &self.local_given {
                    return Err(format!("flag {flag} must come after {token:?}"));
                }
                self.enter(child);
                return Ok(());
            }
            if self.command.max_args == Some(0) && !self.command.commands.is_empty() {
                return Err(self.unknown_command(token));
            }
        }
        self.args.push(token.to_owned());
        Ok(())
    }

    fn unknown_command(&self, token: &str) -> String {
        let mut message = format!("unknown command {token:?} for {:?}", self.name());
        let length = token.chars().count();
        let closest = self
            .command
            .commands
            .iter()
            .map(|child| (distance(token, &child.name), &child.name))
            .filter(|&(distance, _)| distance < 3 && distance < length)
            .min_by_key(|&(distance, _)| distance);
        if let Some((_, name)) = closest {
            message += &format!(", did you mean {name:?}?");
        }
        message
    }

    pub(crate) fn finish(
        mut self,
        stdin: &mut dyn Read,
        stdout: &mut dyn Write,
        stderr: &mut dyn Write,
    ) -> Result<(), Error> {
        if let Some(place) = self.pending {
            let message = format!("flag {} needs a value", self.slot(place).dashed());
            return Err(self.usage(message));
        }
        if self.help {
            return Ok(self.write_help(stdout)?);
        }
        if self.version {
            let version = self.app.version.as_deref().unwrap_or_default();
            return Ok(writeln!(stdout, "{version}")?);
        }
        let command = self.command;
        match &command.action {
            Action::Group => {
                self.write_help(stderr)?;
                Err(self.usage(format!("{:?} needs a command", self.name())))
            }
            Action::Help => {
                self.check_count()?;
                let mut line = Line::new(self.app);
                for name in &self.args {
                    let Some(child) = line.command.child(name) else {
                        return Err(line.usage(line.unknown_command(name)));
                    };
                    line.enter(child);
                }
                Ok(line.write_help(stdout)?)
            }
            Action::Completion => {
                self.check_count()?;
                let script = self.app.completion_script(&self.args[0])?;
                Ok(stdout.write_all(script.as_bytes())?)
            }
            Action::Run { handler, .. } => {
                let missing = self.global.iter().chain(&self.local).find(|s| s.missing());
                if let Some(slot) = missing {
                    let message = format!("required flag {} not given", dashed(&slot.name));
                    return Err(self.usage(message));
                }
                self.check_count()?;
                let name = self.name();
                self.app.log.log_fmt(
                    Severity::Debug,
                    format_args!("running {name:?} with {} argument(s)", self.args.len()),
                );
                let mut invocation = Invocation {
                    args: std::mem::take(&mut self.args),
                    global: G::from_slots(self.global).expect("every flag has a value of its type"),
                    stdin,
                    stdout,
                    stderr,
                    app: self.app,
                };
                handler(&mut invocation, self.local).map_err(|error| match error {
                    Error::Usage {
                        message,
                        command: None,
                    } => Error::Usage {
                        message,
                        command: Some(name),
                    },
                    other => other,
                })
            }
        }
    }

    fn check_count(&self) -> Result<(), Error> {
        let got = self.args.len();
        let (min, max) = (self.command.min_args, self.command.max_args);
        let name = self.name();
        if got < min {
            return Err(self.usage(format!(
                "{name:?} needs at least {min} argument(s), got {got}"
            )));
        }
        match max {
            Some(max) if got > max => Err(self.usage(format!(
                "{name:?} takes at most {max} argument(s), got {got}"
            ))),
            _ => Ok(()),
        }
    }
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            let next = (row[j + 1] + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(x != y));
            diagonal = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}
