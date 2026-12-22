use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;

use kiban_cli::{App, Command, Error, Flag, Invocation, choices, flags};
use kiban_logging::Message;
use kiban_types::ByteSize;

choices! {
    enum Format {
        Text = "text",
        Json = "json",
    }
}

flags! {
    struct Global {
        verbose: bool = Flag::switch().short('v').help("log more"),
    }
}

flags! {
    struct Migrate {
        steps: i32 = Flag::new(1).short('s').help("how many to apply"),
        dry_run: bool = Flag::switch().short('n').help("only print what would run"),
        format: Format = Flag::new(Format::Text).choices(Format::CHOICES).help("output format"),
        limit: ByteSize = Flag::new(ByteSize(0)).help("memory limit"),
        dsn: Option<String> = Flag::optional().help("database address"),
    }
}

flags! {
    struct Greet {
        greeting: String = Flag::required().help("what to say"),
    }
}

fn app() -> App<Global> {
    let migrate = Command::new("migrate")
        .summary("Apply migrations")
        .args("[table]", ..=1)
        .complete_args(|_, _| {
            ["users", "orders", "order items"]
                .map(String::from)
                .to_vec()
        })
        .run(|inv: &mut Invocation<Global>, flags: Migrate| {
            writeln!(
                inv.stdout,
                "steps={} dry={} format={} limit={} dsn={:?} verbose={} args={:?}",
                flags.steps,
                flags.dry_run,
                flags.format,
                flags.limit,
                flags.dsn,
                inv.global.verbose,
                inv.args
            )?;
            Ok(())
        });
    let greet = Command::new("greet")
        .summary("Greet people")
        .args("<name>...", 1..)
        .run(|inv: &mut Invocation<Global>, flags: Greet| {
            for name in &inv.args {
                writeln!(inv.stdout, "{} {name}", flags.greeting)?;
            }
            Ok(())
        });
    let both =
        Command::new("both")
            .args("[command]...", ..)
            .run(|inv: &mut Invocation<Global>, ()| {
                inv.call(["greet", "--greeting", "called", "ana"])?;
                let out = inv.output(["db", "migrate", "--steps", "5", "-n"])?;
                write!(inv.stdout, "captured {} bytes: {out}", out.len())?;
                inv.call(inv.args.clone())
            });
    App::new(
        Command::new("myapp")
            .summary("A test app")
            .command(
                Command::new("db")
                    .summary("Manage the database")
                    .command(migrate),
            )
            .command(greet)
            .command(both),
    )
    .version("1.2.3")
}

fn run(args: &[&str]) -> (String, String, Result<(), Error>) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let result = app().run_with(args, &mut io::empty(), &mut out, &mut errors);
    (
        String::from_utf8(out).unwrap(),
        String::from_utf8(errors).unwrap(),
        result,
    )
}

fn words(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

fn usage_message(result: Result<(), Error>) -> String {
    match result {
        Err(Error::Usage { message, .. }) => message,
        other => panic!("not a usage error: {other:?}"),
    }
}

#[test]
fn parses_every_way_of_writing_flags() {
    let line = |steps: i32, dry: bool, format: &str, limit: &str, verbose: bool, args: &str| {
        format!(
            "steps={steps} dry={dry} format={format} limit={limit} dsn=None verbose={verbose} args={args}\n"
        )
    };
    let plain = |steps, dry| line(steps, dry, "text", "0B", false, "[]");
    for (input, want) in [
        ("db migrate", plain(1, false)),
        ("db migrate --steps 3", plain(3, false)),
        ("db migrate --steps=3", plain(3, false)),
        ("db migrate -steps 3", plain(3, false)),
        ("db migrate -s 3", plain(3, false)),
        ("db migrate -s=-3", plain(-3, false)),
        ("db migrate -s3", plain(3, false)),
        ("db migrate --dry-run", plain(1, true)),
        ("db migrate -n", plain(1, true)),
        ("db migrate --dry-run=false", plain(1, false)),
        ("db migrate -ns 2", plain(2, true)),
        ("db migrate -ns2", plain(2, true)),
        ("db migrate -ns=2", plain(2, true)),
        ("db migrate -s3 -n", plain(3, true)),
        (
            "db migrate -vns 2 users",
            line(2, true, "text", "0B", true, "[\"users\"]"),
        ),
        (
            "db migrate -vs3 -- -n",
            line(3, false, "text", "0B", true, "[\"-n\"]"),
        ),
        (
            "db migrate --format json",
            line(1, false, "json", "0B", false, "[]"),
        ),
        (
            "db migrate --limit 10MB",
            line(1, false, "text", "10MB", false, "[]"),
        ),
        ("-v db migrate", line(1, false, "text", "0B", true, "[]")),
        (
            "db migrate users --dry-run",
            line(1, true, "text", "0B", false, "[\"users\"]"),
        ),
        (
            "db migrate -",
            line(1, false, "text", "0B", false, "[\"-\"]"),
        ),
        ("greet --greeting hi a b", "hi a\nhi b\n".into()),
        ("greet a --greeting -- b", "-- a\n-- b\n".into()),
        ("greet --greeting=hi migrate", "hi migrate\n".into()),
        ("greet --greeting=hi -- --help", "hi --help\n".into()),
    ] {
        let (out, _, result) = run(&words(input));
        assert!(result.is_ok(), "{input}: {result:?}");
        assert_eq!(out, want, "{input}");
    }
}

#[test]
fn rejects_bad_command_lines() {
    for (input, want) in [
        ("nope", r#"unknown command "nope" for "myapp""#),
        (
            "gret",
            r#"unknown command "gret" for "myapp", did you mean "greet"?"#,
        ),
        (
            "db migrat",
            r#"unknown command "migrat" for "myapp db", did you mean "migrate"?"#,
        ),
        ("help nope", r#"unknown command "nope" for "myapp""#),
        ("db", r#""myapp db" needs a command"#),
        ("", r#""myapp" needs a command"#),
        ("db migrate --nope=1", "unknown flag --nope"),
        ("db migrate --steps", "flag --steps needs a value"),
        ("db migrate -s", "flag --steps needs a value"),
        (
            "db migrate --steps two",
            r#"invalid value "two" for --steps: invalid digit found in string"#,
        ),
        (
            "db migrate --format yaml",
            r#"invalid value "yaml" for --format: must be one of text, json"#,
        ),
        (
            "db migrate a b",
            r#""myapp db migrate" takes at most 1 argument(s), got 2"#,
        ),
        ("db migrate -vz", "unknown flag -z in -vz"),
        (
            "db migrate -sn 2",
            r#"invalid value "n" for --steps: invalid digit found in string"#,
        ),
        ("-vn db migrate", "unknown flag -n in -vn"),
        (
            "greet --greeting=hi",
            r#""myapp greet" needs at least 1 argument(s), got 0"#,
        ),
        ("greet ana", "required flag --greeting not given"),
        ("greet --steps 1 ana", "unknown flag --steps"),
        (
            "completion tcsh",
            r#"unknown shell "tcsh", want one of bash, fish, powershell, zsh"#,
        ),
    ] {
        assert_eq!(usage_message(run(&words(input)).2), want, "{input}");
    }
}

const MIGRATE_HELP: &str = "Apply migrations

Usage:
  myapp db migrate [flags] [table]

Flags:
  -s, --steps <i32>          how many to apply (default 1)
  -n, --dry-run              only print what would run
      --format <text|json>   output format (default text)
      --limit <bytesize>     memory limit (default 0B)
      --dsn <string>         database address
  -h, --help                 show this help

Global flags:
  -v, --verbose   log more
";

#[test]
fn writes_help() {
    for input in [
        "db migrate --help",
        "db migrate -h",
        "help db migrate",
        "db migrate --steps 2 --help",
        "db migrate -vh",
    ] {
        let (out, _, result) = run(&words(input));
        assert!(result.is_ok(), "{input}: {result:?}");
        assert_eq!(out, MIGRATE_HELP, "{input}");
    }
    let (out, _, _) = run(&["--help"]);
    for want in [
        "A test app\n",
        "myapp <command> [flags]",
        "db           Manage the database",
        "greet        Greet people",
        "help         Show help for a command",
        "completion   Print a shell completion script",
        "--version",
    ] {
        assert!(out.contains(want), "no {want:?} in:\n{out}");
    }
    assert!(
        run(&["greet", "--help"])
            .0
            .contains("what to say (required)")
    );
    assert!(
        run(&["help", "completion"])
            .0
            .contains("source <(myapp completion bash)")
    );
    let (out, errors, result) = run(&["db"]);
    assert!(result.is_err() && out.is_empty());
    assert!(errors.contains("migrate   Apply migrations"), "{errors}");
}

#[test]
fn internals_log_through_the_apps_logger() {
    let app = app();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let listening = app.logger().listen(
        move |m: &Message| {
            sink.lock()
                .unwrap()
                .push(format!("{} [{}] {}", m.severity, m.channel, m.text()));
        },
        &[],
    );
    assert!(app.output(["db", "migrate", "--steps", "3"]).is_ok());
    assert!(app.run(["db", "migrte"]).is_err());
    app.logger().flush();
    listening.remove();
    assert_eq!(
        *lines.lock().unwrap(),
        [
            "DEBUG [cli] running \"myapp db migrate\" with 0 argument(s)",
            "WARNING [cli] unknown command \"migrte\" for \"myapp db\", did you mean \"migrate\"?",
        ]
    );
}

#[test]
fn shows_the_version_only_when_it_has_one() {
    assert_eq!(run(&["--version"]).0, "1.2.3\n");
    let bare: App = App::new(Command::new("tool").run(|_, ()| Ok(())));
    assert!(bare.run(["--version"]).is_err());
}

#[test]
fn a_local_flag_cannot_come_before_a_subcommand() {
    let app: App = App::new(
        Command::new("tool")
            .run(|_, _: Greet| Ok(()))
            .command(Command::new("sub").run(|_, ()| Ok(()))),
    );
    let error = app.run(["--greeting", "x", "sub"]).unwrap_err();
    assert_eq!(
        error.to_string(),
        r#"flag --greeting must come after "sub""#
    );
}

#[test]
fn reports_exit_statuses() {
    let app = app();
    for (result, status, printed) in [
        (Ok(()), 0, ""),
        (Err(Error::Failed("broken".into())), 1, "Error: broken\n"),
        (Err(Error::exit(7)), 7, ""),
        (
            Err(Error::Exit {
                code: 3,
                message: Some("no disk".into()),
            }),
            3,
            "Error: no disk\n",
        ),
        (Err(Error::usage("bad")), 2, "Error: bad\n"),
        (
            run(&["db", "--nope"]).2,
            2,
            "Error: unknown flag --nope\nRun 'myapp db --help' for usage.\n",
        ),
    ] {
        let mut errors = Vec::new();
        assert_eq!(app.report(result, &mut errors), status);
        assert_eq!(String::from_utf8(errors).unwrap(), printed);
    }
}

#[test]
fn a_usage_error_from_a_command_names_the_command() {
    let app: App = App::new(Command::new("tool").run(|_, ()| Err(Error::usage("pick another"))));
    let Err(Error::Usage { message, command }) = app.run([""; 0]) else {
        panic!("not a usage error");
    };
    assert_eq!(
        (message.as_str(), command.as_deref()),
        ("pick another", Some("tool"))
    );
}

#[test]
fn commands_can_call_each_other() {
    let (out, _, result) = run(&["--verbose", "both"]);
    assert!(usage_message(result).contains("needs a command"));
    assert!(out.starts_with("called ana\ncaptured "), "{out}");
    assert!(out.contains(": steps=5 dry=true format=text limit=0B dsn=None verbose=false"));
}

#[test]
fn built_ins_yield_to_the_apps_own_commands() {
    let app: App = App::new(Command::new("tool").command(Command::new("help").run(
        |inv: &mut Invocation, ()| {
            write!(inv.stdout, "own help")?;
            Ok(())
        },
    )));
    assert_eq!(app.output(["help"]).unwrap(), "own help");

    let single: App = App::new(Command::new("tool").args("[word]...", ..).run(
        |inv: &mut Invocation, ()| {
            write!(inv.stdout, "{:?}", inv.args)?;
            Ok(())
        },
    ));
    assert_eq!(
        single.output(["help", "completion"]).unwrap(),
        r#"["help", "completion"]"#
    );
}

#[test]
fn required_global_flags_do_not_block_built_ins() {
    flags! {
        struct Token {
            token: String = Flag::required(),
        }
    }
    let app = App::new(
        Command::new("tool")
            .command(Command::new("go").run(|_: &mut Invocation<Token>, ()| Ok(()))),
    );
    assert!(app.output(["help"]).is_ok());
    assert!(app.output(["completion", "bash"]).is_ok());
    assert_eq!(
        app.run(["go"]).unwrap_err().to_string(),
        "required flag --token not given"
    );
    assert!(app.run(["go", "--token", "x"]).is_ok());
}

#[test]
fn an_apps_own_h_flag_wins_over_help() {
    flags! {
        struct Host {
            host: String = Flag::new(String::new()).short('h').help("server"),
        }
    }
    let app: App = App::new(
        Command::new("tool").run(|inv: &mut Invocation, flags: Host| {
            write!(inv.stdout, "{}", flags.host)?;
            Ok(())
        }),
    );
    assert_eq!(app.output(["-h", "db1"]).unwrap(), "db1");
    let help = app.output(["--help"]).unwrap();
    assert!(help.contains("-h, --host <string>"), "{help}");
    assert!(!help.contains("-h, --help"), "{help}");
}

#[test]
fn switches_can_default_to_true_and_values_can_be_optional() {
    flags! {
        struct Options {
            color: bool = Flag::new(true),
            jobs: Option<u8> = Flag::optional().short('j'),
            r#type: String = Flag::new("auto".to_owned()),
        }
    }
    let app: App = App::new(
        Command::new("tool").run(|inv: &mut Invocation, flags: Options| {
            write!(
                inv.stdout,
                "{} {:?} {}",
                flags.color, flags.jobs, flags.r#type
            )?;
            Ok(())
        }),
    );
    assert_eq!(app.output([""; 0]).unwrap(), "true None auto");
    assert_eq!(
        app.output(["--color=false", "-j4", "--type", "x"]).unwrap(),
        "false Some(4) x"
    );
    assert!(app.run(["-j", "300"]).is_err());
    let help = app.output(["-h"]).unwrap();
    assert!(help.contains("--type <string>"), "{help}");
    assert!(help.contains(r#"(default "auto")"#), "{help}");
}

#[test]
fn a_command_can_see_that_it_was_cancelled() {
    let app: App = App::new(Command::new("tool").run(|inv: &mut Invocation, ()| {
        if inv.cancelled() {
            return Err(Error::exit(130));
        }
        Ok(())
    }));
    assert!(app.run([""; 0]).is_ok());
    app.canceller().store(true, Ordering::Relaxed);
    assert!(matches!(
        app.run([""; 0]),
        Err(Error::Exit { code: 130, .. })
    ));
}

#[test]
#[should_panic(expected = "two flags use -v")]
fn two_flags_cannot_share_a_letter() {
    flags! {
        struct Clash {
            verbose: bool = Flag::switch().short('v'),
            version_file: Option<String> = Flag::optional().short('v'),
        }
    }
    let _: App = App::new(Command::new("tool").run(|_, _: Clash| Ok(())));
}

#[test]
#[should_panic(expected = "two commands are named")]
fn two_commands_cannot_share_a_name() {
    let _: App = App::new(
        Command::new("tool")
            .command(Command::new("a"))
            .command(Command::new("a")),
    );
}

fn completions(line: &str) -> Vec<String> {
    let mut words: Vec<&str> = line.split(' ').collect();
    let current = format!("={}", words.pop().unwrap());
    let mut args = vec!["__complete", &current];
    args.extend(words);
    let out = app().output(args).unwrap();
    out.lines()
        .filter_map(|row| row.split_once('\t'))
        .map(|(value, _)| value.to_owned())
        .collect()
}

#[test]
fn completes_commands_flags_and_values() {
    let commands = ["db", "greet", "both", "help", "completion"];
    let cases: &[(&str, &[&str])] = &[
        ("", &commands),
        ("d", &["db"]),
        ("db ", &["migrate"]),
        ("db migrate ", &["users", "orders", "order items"]),
        ("db migrate u", &["users"]),
        ("db migrate users ", &[]),
        ("db migrate --d", &["--dry-run", "--dsn"]),
        ("db migrate --format ", &["text", "json"]),
        ("db migrate --format j", &["json"]),
        ("db migrate --format=", &["--format=text", "--format=json"]),
        ("db migrate --dry-run=t", &["--dry-run=true"]),
        ("db migrate --steps ", &[]),
        ("db migrate --nope=", &[]),
        ("db migrate --steps 2 u", &["users"]),
        ("db migrate --steps x u", &["users"]),
        ("db migrate -- -", &[]),
        ("greet --", &["--greeting", "--verbose", "--help"]),
        ("greet ", &[]),
        ("nope ", &commands),
        ("completion ", &["bash", "fish", "powershell", "zsh"]),
        ("help ", &commands),
        ("help db ", &["migrate"]),
        ("help nope ", &[]),
        ("--verbose db migrate u", &["users"]),
        ("db migrate -n", &["-n"]),
        ("db migrate -s", &["-s"]),
        ("db migrate -v", &["-v"]),
        ("db migrate -h", &["-h"]),
        ("db migrate -vn u", &["users"]),
        ("db migrate -ns ", &[]),
        ("db migrate -ns3 u", &["users"]),
    ];
    for (line, want) in cases {
        assert_eq!(&completions(line), want, "{line:?}");
    }
}

#[test]
fn a_flag_can_suggest_its_own_values() {
    flags! {
        struct Danger {
            danger: Option<String> = Flag::optional()
                .help("first line\nsecond\tline")
                .complete(|_| vec!["a".into(), "bad\nvalue".into()]),
        }
    }
    let app: App = App::new(Command::new("tool").run(|_, _: Danger| Ok(())));
    assert_eq!(
        app.output(["__complete", "=", "--danger"]).unwrap(),
        "a\t\n"
    );
    assert_eq!(
        app.output(["__complete", "=--d"]).unwrap(),
        "--danger\tfirst line\n"
    );
    assert!(app.output(["__complete"]).is_ok());
}

#[test]
fn writes_completion_scripts_only_for_safe_names() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let script = app().completion_script(shell).unwrap();
        assert!(
            script.contains("myapp") && !script.contains("{name}"),
            "{shell}"
        );
        assert_eq!(app().output(["completion", shell]).unwrap(), script);
    }
    let unsafe_name: App = App::new(Command::new("my app; rm"));
    assert!(unsafe_name.completion_script("bash").is_err());
}

#[test]
fn one_app_serves_many_threads() {
    let app = app();
    thread::scope(|scope| {
        for i in 0..32 {
            let app = &app;
            scope.spawn(move || {
                let steps = format!("--steps={i}");
                let out = app.output(["db", "migrate", &steps]).unwrap();
                assert!(out.starts_with(&format!("steps={i} ")), "{out}");
            });
        }
    });
}
