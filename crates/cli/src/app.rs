use std::env;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::process::{self, ExitCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::command::{Action, Command};
use crate::completion::{self, COMPLETE};
use crate::error::Error;
use crate::flag::{Flags, Slot};
use crate::line::Line;
use crate::shells::SCRIPTS;
use kiban_logging::{Channel, Logger, Severity};

pub struct App<G: Flags = ()> {
    pub(crate) root: Command<G>,
    pub(crate) version: Option<String>,
    pub(crate) cancelled: Arc<AtomicBool>,
    logger: Logger,
    pub(crate) log: Arc<Channel>,
}

impl<G: Flags> App<G> {
    pub fn new(mut root: Command<G>) -> Self {
        check_letters(&G::slots());
        check_tree(&root);
        if !root.commands.is_empty() {
            for builtin in builtins(&root.name) {
                if root.child(&builtin.name).is_none() {
                    root.commands.push(builtin);
                }
            }
        }
        let logger = Logger::default();
        let log = logger.channel("cli");
        Self {
            root,
            version: None,
            cancelled: Arc::default(),
            logger,
            log,
        }
    }

    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    pub fn canceller(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    // Attach listeners here. Nothing is printed unless one is attached.
    pub fn logger(&self) -> &Logger {
        &self.logger
    }

    pub fn run<S: AsRef<str>>(&self, args: impl IntoIterator<Item = S>) -> Result<(), Error> {
        self.run_with(args, &mut io::stdin(), &mut io::stdout(), &mut io::stderr())
    }

    pub fn run_with<S: AsRef<str>>(
        &self,
        args: impl IntoIterator<Item = S>,
        stdin: &mut dyn Read,
        stdout: &mut dyn Write,
        stderr: &mut dyn Write,
    ) -> Result<(), Error> {
        let result = self.run_line(args, stdin, stdout, stderr);
        self.log_outcome(&result);
        result
    }

    pub(crate) fn run_line<S: AsRef<str>>(
        &self,
        args: impl IntoIterator<Item = S>,
        stdin: &mut dyn Read,
        stdout: &mut dyn Write,
        stderr: &mut dyn Write,
    ) -> Result<(), Error> {
        let mut args = args.into_iter().peekable();
        if args.peek().is_some_and(|first| first.as_ref() == COMPLETE) {
            let words: Vec<String> = args.skip(1).map(|arg| arg.as_ref().to_owned()).collect();
            return Ok(completion::write(self, &words, stdout)?);
        }
        let mut line = Line::new(self);
        for arg in args {
            if let Err(message) = line.add(arg.as_ref()) {
                return Err(line.usage(message));
            }
        }
        line.finish(stdin, stdout, stderr)
    }

    fn log_outcome(&self, result: &Result<(), Error>) {
        let Err(error) = result else {
            return;
        };
        let severity = match error {
            Error::Usage { .. } => Severity::Warning,
            Error::Exit { .. } => Severity::Info,
            Error::Failed(_) => Severity::Error,
        };
        self.log.log_fmt(severity, format_args!("{error}"));
    }

    pub fn output<S: AsRef<str>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<String, Error> {
        let mut out = Vec::new();
        self.run_with(args, &mut io::stdin(), &mut out, &mut io::stderr())?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn main(&self) -> ExitCode {
        let cancelled = self.cancelled.clone();
        // Fails only if the program has its own handler, which then stays in charge.
        let _ = ctrlc::set_handler(move || {
            if cancelled.swap(true, Ordering::Relaxed) {
                process::exit(130);
            }
        });
        let args: Result<Vec<String>, OsString> =
            env::args_os().skip(1).map(OsString::into_string).collect();
        let result = match args {
            Ok(args) => self.run(args),
            Err(arg) => Err(Error::usage(format!("argument {arg:?} is not valid UTF-8"))),
        };
        let status = self.report(result, &mut io::stderr());
        // Listeners run on another thread, so wait for them before the process exits.
        self.logger.flush();
        ExitCode::from(status)
    }

    pub fn report(&self, result: Result<(), Error>, stderr: &mut dyn Write) -> u8 {
        let Err(error) = result else {
            return 0;
        };
        // Nothing is left to do if stderr itself cannot be written to.
        let _ = match &error {
            Error::Exit { message: None, .. } => Ok(()),
            _ => writeln!(stderr, "Error: {error}"),
        };
        match error {
            Error::Exit { code, .. } => code,
            Error::Usage { command, .. } => {
                if let Some(command) = command {
                    let _ = writeln!(stderr, "Run '{command} --help' for usage.");
                }
                2
            }
            Error::Failed(_) => 1,
        }
    }

    pub fn completion_script(&self, shell: &str) -> Result<String, Error> {
        let Some((_, script)) = SCRIPTS.iter().find(|(name, _)| *name == shell) else {
            let names: Vec<&str> = SCRIPTS.iter().map(|(name, _)| *name).collect();
            return Err(Error::usage(format!(
                "unknown shell {shell:?}, want one of {}",
                names.join(", ")
            )));
        };
        // The name goes into shell code, so it may hold nothing a shell would interpret.
        let name = &self.root.name;
        let safe = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        if name.is_empty() || name.starts_with(['.', '-']) || !safe {
            return Err(Error::Failed(
                format!("cli: {name:?} cannot be used in a shell script").into(),
            ));
        }
        Ok(script.replace("{name}", name))
    }
}

fn check_letters(slots: &[Slot]) {
    for (i, slot) in slots.iter().enumerate() {
        if let Some(letter) = slot.short {
            assert!(
                letter != '-' && letter != '=',
                "cli: {letter:?} cannot be a short flag"
            );
            assert!(
                slots[..i].iter().all(|other| other.short != Some(letter)),
                "cli: two flags use -{letter}"
            );
        }
    }
}

fn check_tree<G: Flags>(command: &Command<G>) {
    if let Action::Run { slots, .. } = &command.action {
        check_letters(&slots());
    }
    for (i, child) in command.commands.iter().enumerate() {
        assert!(
            command.commands[..i]
                .iter()
                .all(|other| other.name != child.name),
            "cli: two commands are named {:?}",
            child.name
        );
        check_tree(child);
    }
}

fn builtins<G: Flags>(app: &str) -> [Command<G>; 2] {
    let mut help = Command::new("help")
        .summary("Show help for a command")
        .args("[command]...", ..);
    help.action = Action::Help;
    let mut completion = Command::new("completion")
        .summary("Print a shell completion script")
        .description(format!(
            "Print a shell completion script. To load it in the current shell:

  bash:        source <({app} completion bash)
  zsh:         source <({app} completion zsh)
  fish:        {app} completion fish | source
  powershell:  {app} completion powershell | Out-String | Invoke-Expression"
        ))
        .args("<shell>", 1..=1);
    completion.action = Action::Completion;
    [help, completion]
}
