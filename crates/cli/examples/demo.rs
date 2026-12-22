use std::io::{self, BufRead, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use kiban_cli::{App, Command, Error, Flag, Invocation, choices, flags};
use kiban_logging::{Verbosity, color_listener};
use kiban_types::ByteSize;

choices! {
    enum Format {
        Text = "text",
        Json = "json",
    }
}

const TABLES: [&str; 3] = ["users", "orders", "order items"];

flags! {
    struct Global {
        verbose: bool = Flag::switch().short('v').help("say what is being done"),
        config: Option<PathBuf> = Flag::optional().short('c').help("configuration file"),
    }
}

flags! {
    struct Migrate {
        steps: u32 = Flag::new(1).short('s').help("how many migrations to apply"),
        dry_run: bool = Flag::switch().short('n').help("only print what would run"),
        format: Format = Flag::new(Format::Text)
            .choices(Format::CHOICES)
            .short('f')
            .help("output format"),
        limit: ByteSize = Flag::new(ByteSize::MIB).help("memory limit"),
    }
}

flags! {
    struct Backup {
        to: String = Flag::required()
            .help("where to write")
            .complete(|_| vec!["backup.tar".into(), "s3://backups/".into()]),
        color: bool = Flag::new(true).help("color the output"),
    }
}

flags! {
    struct Wait {
        seconds: u64 = Flag::new(5).help("how long to wait"),
    }
}

fn migrate(inv: &mut Invocation<Global>, flags: Migrate) -> Result<(), Error> {
    let table = inv.args.first().map_or("all tables", String::as_str);
    if inv.global.verbose {
        let config = inv.global.config.as_deref();
        writeln!(inv.stderr, "config: {config:?}, limit: {}", flags.limit)?;
    }
    if flags.steps == 0 {
        return Err(Error::usage("--steps must be at least 1"));
    }
    let verb = if flags.dry_run {
        "would apply"
    } else {
        "applied"
    };
    match flags.format {
        Format::Text => writeln!(inv.stdout, "{verb} {} migration(s) to {table}", flags.steps)?,
        Format::Json => writeln!(
            inv.stdout,
            r#"{{"action":"{verb}","steps":{},"table":"{table}"}}"#,
            flags.steps
        )?,
    }
    Ok(())
}

fn backup(inv: &mut Invocation<Global>, flags: Backup) -> Result<(), Error> {
    if flags.to == "/" {
        return Err(Error::Exit {
            code: 3,
            message: Some("refusing to overwrite the root".into()),
        });
    }
    let plan = inv.output(["db", "migrate", "--dry-run"])?;
    let (start, end) = if flags.color {
        ("\x1b[32m", "\x1b[0m")
    } else {
        ("", "")
    };
    writeln!(inv.stdout, "pending before the backup: {}", plan.trim_end())?;
    writeln!(inv.stdout, "{start}backed up to {}{end}", flags.to)?;
    inv.call(["db", "migrate", "--steps", "1"])
}

fn import(inv: &mut Invocation<Global>, (): ()) -> Result<(), Error> {
    let mut rows = 0;
    for line in BufReader::new(&mut inv.stdin).lines() {
        rows += usize::from(!line?.trim().is_empty());
    }
    if rows == 0 {
        return Err(Error::Failed("nothing to import on standard input".into()));
    }
    writeln!(inv.stdout, "imported {rows} row(s)")?;
    Ok(())
}

fn wait(inv: &mut Invocation<Global>, flags: Wait) -> Result<(), Error> {
    writeln!(inv.stdout, "waiting, press Ctrl+C to stop")?;
    for _ in 0..flags.seconds * 10 {
        if inv.cancelled() {
            writeln!(inv.stderr, "stopped")?;
            return Err(Error::exit(130));
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn main() -> ExitCode {
    let db = Command::new("db")
        .summary("Manage the database")
        .command(
            Command::new("migrate")
                .summary("Apply migrations")
                .args("[table]", ..=1)
                .complete_args(|_, _| TABLES.map(String::from).to_vec())
                .run(migrate),
        )
        .command(
            Command::new("backup")
                .summary("Back the database up")
                .description("Back the database up, then apply one migration.")
                .run(backup),
        )
        .command(
            Command::new("import")
                .summary("Read rows from standard input")
                .run(import),
        );
    let app = App::new(
        Command::new("demo")
            .summary("A demo of kiban-cli")
            .command(db)
            .command(
                Command::new("wait")
                    .summary("Wait until done or interrupted")
                    .run(wait),
            ),
    )
    .version("0.1.0");

    if std::env::args().len() == 1 {
        return tour(&app);
    }
    app.main()
}

fn tour(app: &App<Global>) -> ExitCode {
    let logs = app
        .logger()
        .listen(color_listener(io::stderr(), Verbosity::Brief), &[]);
    for line in [
        "--help",
        "db migrate users -vn --config demo.toml",
        "db migrate --format=json --limit 2GiB -s3",
        "db backup --to backup.tar --color=false",
        "db backup --to /",
        "db migrate --steps 0",
        "db migrte",
    ] {
        println!("\n$ demo {line}");
        let status = app.report(app.run(line.split(' ')), &mut io::stderr());
        app.logger().flush();
        println!("(exit status {status})");
    }

    println!("\n$ printf 'a\\nb\\n' | demo db import");
    let mut rows = "a\nb\n".as_bytes();
    let result = app.run_with(
        ["db", "import"],
        &mut rows,
        &mut io::stdout(),
        &mut io::stderr(),
    );
    app.report(result, &mut io::stderr());

    match (app.output(["--version"]), app.completion_script("bash")) {
        (Ok(version), Ok(script)) => println!(
            "\nversion {}, and the bash completion script has {} lines",
            version.trim(),
            script.lines().count()
        ),
        (version, script) => println!("\n{version:?} {script:?}"),
    }

    println!("\n$ demo wait   (cancelled by the program after half a second)");
    let cancel = app.canceller();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        cancel.store(true, Ordering::Relaxed);
    });
    let status = app.report(app.run(["wait"]), &mut io::stderr());
    println!("(exit status {status})");
    logs.remove();
    ExitCode::SUCCESS
}
