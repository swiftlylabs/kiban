use std::io::{self, Write};

use crate::app::App;
use crate::command::Action;
use crate::flag::{Flags, Slot};
use crate::line::Line;
use crate::shells::SCRIPTS;

// The shell scripts run: __complete =<word under the cursor> <words before it>...
// The "=" keeps an empty word from being dropped, which PowerShell 5.1 would do.
pub(crate) const COMPLETE: &str = "__complete";

pub(crate) fn write<G: Flags>(
    app: &App<G>,
    args: &[String],
    out: &mut dyn Write,
) -> io::Result<()> {
    let (current, words) = match args.split_first() {
        Some((current, words)) => (current.strip_prefix('=').unwrap_or(current), words),
        None => ("", args),
    };
    for (value, help) in candidates(app, current, words) {
        let help = help.lines().next().unwrap_or("").replace('\t', " ");
        writeln!(out, "{value}\t{help}")?;
    }
    Ok(())
}

struct Candidates<'a> {
    current: &'a str,
    found: Vec<(String, String)>,
}

impl Candidates<'_> {
    fn add(&mut self, value: String, help: &str) {
        if value.starts_with(self.current) && !value.contains(['\t', '\r', '\n']) {
            self.found.push((value, help.to_owned()));
        }
    }
}

fn candidates<G: Flags>(app: &App<G>, current: &str, words: &[String]) -> Vec<(String, String)> {
    let mut line = Line::new(app);
    for word in words {
        // A line that is still being typed may well be wrong, and should complete anyway.
        let _ = line.add(word);
    }
    let mut all = Candidates {
        current,
        found: Vec::new(),
    };

    if let Some(place) = line.pending {
        for value in values(line.slot(place), current) {
            all.add(value, "");
        }
    } else if !line.only_args && current.starts_with('-') {
        if let Some((name, value)) = current.split_once('=') {
            if let Some(place) = line.find(name.trim_start_matches('-')) {
                for found in values(line.slot(place), value) {
                    all.add(format!("{name}={found}"), "");
                }
            }
        } else {
            for slot in line.local.iter().chain(&line.global) {
                all.add(slot.dashed(), slot.help);
                if let Some(letter) = slot.short {
                    all.add(format!("-{letter}"), slot.help);
                }
            }
            if line.find("h").is_none() {
                all.add("-h".into(), "show this help");
            }
            all.add("--help".into(), "show this help");
        }
    } else {
        let command = line.command;
        if line.args.is_empty() && !line.only_args {
            for child in &command.commands {
                all.add(child.name.clone(), &child.summary);
            }
        }
        if command.max_args.is_none_or(|max| line.args.len() < max) {
            match &command.action {
                Action::Help => {
                    let named = line
                        .args
                        .iter()
                        .try_fold(&app.root, |command, name| command.child(name));
                    for child in named.into_iter().flat_map(|command| &command.commands) {
                        all.add(child.name.clone(), "");
                    }
                }
                Action::Completion => {
                    for (shell, _) in SCRIPTS {
                        all.add((*shell).to_owned(), "");
                    }
                }
                _ => {
                    if let Some(complete) = &command.complete_args {
                        for value in complete(&line.args, current) {
                            all.add(value, "");
                        }
                    }
                }
            }
        }
    }
    all.found
}

fn values(slot: &Slot, prefix: &str) -> Vec<String> {
    let owned = |values: &[&str]| values.iter().map(|&value| value.to_owned()).collect();
    match &slot.complete {
        Some(complete) => complete(prefix),
        None if !slot.choices.is_empty() => owned(slot.choices),
        None if slot.switch => owned(&["true", "false"]),
        None => Vec::new(),
    }
}
