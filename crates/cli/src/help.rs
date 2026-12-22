use std::io::{self, Write};

use crate::flag::{Flags, Slot};
use crate::line::Line;

type Rows = Vec<(String, String)>;

impl<G: Flags> Line<'_, G> {
    pub(crate) fn write_help(&self, out: &mut dyn Write) -> io::Result<()> {
        let command = self.command;
        let name = self.name();
        let mut text = String::new();
        let about = if command.description.is_empty() {
            &command.summary
        } else {
            &command.description
        };
        if !about.is_empty() {
            text += &format!("{}\n\n", about.trim_end_matches('\n'));
        }
        text += "Usage:\n";
        if matches!(command.action, crate::command::Action::Group) {
            text += &format!("  {name} <command> [flags]\n");
        } else {
            text += format!("  {name} [flags] {}", command.usage).trim_end();
            text.push('\n');
            if !command.commands.is_empty() {
                text += &format!("  {name} <command> [flags]\n");
            }
        }

        let commands = command
            .commands
            .iter()
            .map(|child| (child.name.clone(), child.summary.clone()))
            .collect();
        section(&mut text, "Commands", commands);

        let mut flags: Rows = self.local.iter().map(row).collect();
        if self.find("help").is_none() {
            let lead = if self.find("h").is_none() {
                "-h, "
            } else {
                "    "
            };
            flags.push((format!("{lead}--help"), "show this help".into()));
        }
        if self.find("version").is_none()
            && std::ptr::eq(command, &self.app.root)
            && self.app.version.is_some()
        {
            flags.push(("    --version".into(), "show the version".into()));
        }
        section(&mut text, "Flags", flags);
        section(
            &mut text,
            "Global flags",
            self.global.iter().map(row).collect(),
        );
        out.write_all(text.as_bytes())
    }
}

fn row(slot: &Slot) -> (String, String) {
    let mut left = match slot.short {
        Some(letter) => format!("-{letter}, "),
        None => "    ".to_owned(),
    };
    left += &slot.dashed();
    if !slot.choices.is_empty() {
        left += &format!(" <{}>", slot.choices.join("|"));
    } else if !slot.switch {
        left += &format!(" <{}>", slot.kind);
    }
    let mut right = slot.help.to_owned();
    if let Some(default) = &slot.default {
        if slot.kind == "string" {
            right += &format!(" (default {default:?})");
        } else {
            right += &format!(" (default {default})");
        }
    }
    if slot.required {
        right += " (required)";
    }
    (left, right)
}

fn section(text: &mut String, title: &str, rows: Rows) {
    if rows.is_empty() {
        return;
    }
    let width = rows
        .iter()
        .map(|(left, _)| left.chars().count())
        .max()
        .unwrap_or(0);
    *text += &format!("\n{title}:\n");
    for (left, right) in rows {
        text.push_str(format!("  {left:width$}   {right}").trim_end());
        text.push('\n');
    }
}
