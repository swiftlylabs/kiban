use std::fs::File;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use kiban_logging::{
    Action, Logger, Message, Severity, Verbosity, color_listener, escape, plain_listener, strip,
};

fn main() -> io::Result<()> {
    let logger = Logger::default();
    let net = logger.channel("net");
    let db = logger.channel("db");

    let console = logger.listen(color_listener(io::stdout(), Verbosity::Brief), &[]);

    let path = std::env::temp_dir().join("kiban-logging-demo.log");
    logger.listen(
        plain_listener(File::create(&path)?, Verbosity::WithLine),
        &[&db],
    );

    let alerts = Arc::new(Mutex::new(Vec::new()));
    let sink = alerts.clone();
    logger.listen(
        move |m: &Message| {
            if m.severity >= Severity::Error {
                sink.lock().unwrap().push(format!(
                    "{} {} on {} at {}:{}: {} ({} bytes with color)",
                    m.time.format("%H:%M:%S"),
                    m.severity,
                    m.channel,
                    m.source().file(),
                    m.source().line(),
                    m.text(),
                    m.ansi().len()
                ));
            }
        },
        &[],
    );

    net.debug("resolving host");
    net.info("[bold green]listening[/] on [link]http://localhost:8080[/]");
    net.warning("certificate expires in [yellow]3 days[/]");
    db.error("[link=https://example.com/errors/42]connection lost[/]");
    db.critical("[underline #ff8800]data directory is read-only[/]");
    net.log(Severity::Info, "[black on rgb(120,200,255)] ready [/]");

    let user = "[red]mallory[/]";
    net.log_fmt(Severity::Info, format_args!("login from {user}"));
    net.info(&format!("[cyan]{}[/] logged out", escape(user)));
    logger.flush();
    println!("strip: {}", strip("[bold]no styles[/] here"));

    db.set_level(Severity::Warning);
    db.info("this is dropped");
    logger.flush();
    println!(
        "{} logs info: {}, logs errors: {}",
        db.name(),
        db.enabled(Severity::Info),
        db.enabled(Severity::Error)
    );

    logger.set_policy(|m: &Message| {
        if m.severity == Severity::Critical {
            Action::Panic
        } else {
            Action::Continue
        }
    });
    println!("the next message panics on purpose");
    let stopped = panic::catch_unwind(AssertUnwindSafe(|| net.critical("out of sockets")));
    println!("caught the panic: {}", stopped.is_err());
    logger.clear_policy();

    console.remove();
    db.error("only the file and the alert list get this");
    logger.flush();

    for alert in alerts.lock().unwrap().iter() {
        println!("alert: {alert}");
    }
    println!("{}:\n{}", path.display(), std::fs::read_to_string(&path)?);

    if std::env::args().any(|arg| arg == "abort") {
        logger.set_policy(|_| Action::Abort);
        net.critical("aborting as requested");
    }
    Ok(())
}
