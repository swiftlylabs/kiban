use std::hint::black_box;
use std::io;

use criterion::{Criterion, criterion_group, criterion_main};
use kiban_cli::{App, Command, Flag, Invocation, choices, flags};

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
        steps: u32 = Flag::new(1).short('s').help("how many to apply"),
        dry_run: bool = Flag::switch().short('n').help("only print what would run"),
        format: Format = Flag::new(Format::Text).choices(Format::CHOICES).help("output format"),
        dsn: Option<String> = Flag::optional().help("database address"),
    }
}

fn app() -> App<Global> {
    let migrate = Command::new("migrate")
        .summary("Apply migrations")
        .args("[table]", ..=1)
        .run(|inv: &mut Invocation<Global>, flags: Migrate| {
            black_box((
                flags.steps,
                flags.dry_run,
                flags.format,
                flags.dsn,
                inv.global.verbose,
            ));
            Ok(())
        });
    let again =
        Command::new("again").run(|inv: &mut Invocation<Global>, ()| inv.call(["db", "migrate"]));
    App::new(
        Command::new("myapp")
            .command(Command::new("db").command(migrate))
            .command(again),
    )
}

fn cli(c: &mut Criterion) {
    let app = app();
    let run = |args: &[&str]| {
        app.run_with(
            black_box(args),
            &mut io::empty(),
            &mut io::sink(),
            &mut io::sink(),
        )
    };
    c.bench_function("run", |b| {
        b.iter(|| run(&["db", "migrate", "--steps", "3", "users"]))
    });
    c.bench_function("run/call", |b| b.iter(|| run(&["again"])));
    c.bench_function("unknown_command", |b| b.iter(|| run(&["agian"])));
    c.bench_function("help", |b| b.iter(|| run(&["db", "migrate", "--help"])));
    c.bench_function("completion", |b| {
        b.iter(|| run(&["__complete", "=--d", "db", "migrate"]))
    });
    c.bench_function("completion_script", |b| {
        b.iter(|| app.completion_script(black_box("bash")))
    });
}

criterion_group!(benches, cli);
criterion_main!(benches);
