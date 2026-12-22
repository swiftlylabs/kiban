use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use kiban_logging::{
    Action, Channel, Listening, Logger, Message, Severity, Verbosity, color_listener, escape,
    plain_listener, strip,
};

type Lines = Arc<Mutex<Vec<String>>>;

#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Buffer {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl Write for Buffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Counted<'a>(&'a AtomicUsize);

impl fmt::Display for Counted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fetch_add(1, Ordering::Relaxed);
        f.write_str("value")
    }
}

fn lines(logger: &Logger, channels: &[&Channel]) -> (Lines, Listening) {
    let lines = Lines::default();
    let sink = lines.clone();
    let listening = logger.listen(
        move |m: &Message| {
            sink.lock()
                .unwrap()
                .push(format!("{}:{}", m.channel, m.text()))
        },
        channels,
    );
    (lines, listening)
}

fn take(lines: &Lines) -> Vec<String> {
    lines.lock().unwrap().clone()
}

fn capture(log: impl FnOnce(&Channel)) -> Message {
    let logger = Logger::default();
    let slot = Arc::new(Mutex::new(None));
    let sink = slot.clone();
    logger.listen(
        move |m: &Message| *sink.lock().unwrap() = Some(m.clone()),
        &[],
    );
    let channel = logger.channel("c");
    log(&channel);
    logger.flush();
    let message = slot.lock().unwrap().take();
    message.unwrap()
}

fn assert_timestamp(line: &str) {
    let shape = line
        .as_bytes()
        .iter()
        .take(24)
        .enumerate()
        .all(|(i, &b)| match i {
            4 | 7 => b == b'-',
            10 | 23 => b == b' ',
            13 | 16 => b == b':',
            19 => b == b'.',
            _ => b.is_ascii_digit(),
        });
    assert!(line.len() >= 24 && shape, "{line:?}");
}

#[test]
fn markup_renders_text_and_ansi() {
    const RESET: &str = "\x1b[0m";
    const LINK_END: &str = "\x1b]8;;\x1b\\";
    let link = |url: &str| format!("\x1b]8;;{url}\x1b\\");
    let cases: Vec<(&str, &str, String)> = vec![
        ("plain", "plain", "plain".into()),
        ("a [red]b[/] c", "a b c", format!("a \x1b[91mb{RESET} c")),
        ("[RED]b[/]", "b", format!("\x1b[91mb{RESET}")),
        (
            "[bold red on blue]x[/]",
            "x",
            format!("\x1b[1;91;104mx{RESET}"),
        ),
        (
            "[on white underline]x[/]",
            "x",
            format!("\x1b[107;4mx{RESET}"),
        ),
        (
            "[red]a[green]b[/]c[/]d",
            "abcd",
            format!("\x1b[91ma\x1b[32mb{RESET}\x1b[91mc{RESET}d"),
        ),
        (
            "[red]never closed",
            "never closed",
            format!("\x1b[91mnever closed{RESET}"),
        ),
        (
            "[link=https://a.b/C]x[/]",
            "x",
            format!("{}x{LINK_END}", link("https://a.b/C")),
        ),
        (
            "[link]https://a.b[/]",
            "https://a.b",
            format!("{}https://a.b{LINK_END}", link("https://a.b")),
        ),
        (
            "[link=u]a[link=v]b[/]c[/]",
            "abc",
            format!(
                "{}a{}b{LINK_END}{}c{LINK_END}",
                link("u"),
                link("v"),
                link("u")
            ),
        ),
        ("[link]a\nb[/]", "a\nb", "a\nb".into()),
        (
            "[link=u]never closed",
            "never closed",
            format!("{}never closed{LINK_END}{RESET}", link("u")),
        ),
        ("[[red]] a]]", "[red] a]", "[red] a]".into()),
        ("a[0] b] [", "a[0] b] [", "a[0] b] [".into()),
        (
            "[nope] [] [/] [on] [red on] [on bold] [red nope] [link=] [i] [5]",
            "[nope] [] [/] [on] [red on] [on bold] [red nope] [link=] [i] [5]",
            "[nope] [] [/] [on] [red on] [on bold] [red nope] [link=] [i] [5]".into(),
        ),
        (
            "a\x1b[31mb\rc\x00d\u{9b}e\n\tf",
            "a[31mbcde\n\tf",
            "a[31mbcde\n\tf".into(),
        ),
    ];
    for (markup, text, ansi) in cases {
        let message = capture(|c| c.info(markup));
        assert_eq!(message.text(), text, "{markup:?}");
        assert_eq!(message.ansi(), ansi, "{markup:?}");
        assert_eq!(strip(markup), text, "{markup:?}");
    }
}

#[test]
fn formatted_arguments_are_plain_text() {
    let message = capture(|c| c.log_fmt(Severity::Info, format_args!("{}", "[red]x[/]")));
    assert_eq!(message.text(), "[red]x[/]");
    assert_eq!(message.ansi(), "[red]x[/]");

    let message = capture(|c| c.log_fmt(Severity::Info, format_args!("[{}] {:>5.1}", "a]", 2.7)));
    assert_eq!(message.text(), "[a]]   2.7");
}

#[test]
fn escaped_text_is_printed_as_it_was_written() {
    let text = "[red]a[/] ]] [[";
    assert_eq!(strip(&escape(text)), text);
}

#[test]
fn a_name_gives_one_channel() {
    let logger = Logger::default();
    assert!(Arc::ptr_eq(&logger.channel("net"), &logger.channel("net")));
    assert!(!Arc::ptr_eq(&logger.channel("net"), &logger.channel("db")));
    assert_eq!(logger.channel("net").name(), "net");
}

#[test]
fn dropped_messages_are_not_formatted() {
    let logger = Logger::default();
    let (got, _listening) = lines(&logger, &[]);
    let c = logger.channel("c");
    c.set_level(Severity::Warning);
    let calls = AtomicUsize::new(0);
    c.log_fmt(Severity::Info, format_args!("{}", Counted(&calls)));
    c.info("info");
    c.warning("warning");
    logger.channel("other").info("unaffected");
    logger.flush();
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert!(!c.enabled(Severity::Info));
    assert!(c.enabled(Severity::Error));
    assert_eq!(take(&got), ["c:warning", "other:unaffected"]);
}

#[test]
fn listeners_hear_their_channels_until_removed() {
    let logger = Logger::default();
    let net = logger.channel("net");
    let db = logger.channel("db");
    net.info("nobody is listening");
    let (all, _all) = lines(&logger, &[]);
    let (some, remove_some) = lines(&logger, &[&net, &db]);
    let (one, _one) = lines(&logger, &[&db]);
    net.info("a");
    db.info("b");
    logger.channel("later").info("c");
    remove_some.remove();
    remove_some.remove();
    db.info("d");
    logger.flush();
    assert_eq!(take(&all), ["net:a", "db:b", "later:c", "db:d"]);
    assert_eq!(take(&some), ["net:a", "db:b"]);
    assert_eq!(take(&one), ["db:b", "db:d"]);
}

#[test]
fn a_listener_can_log_and_remove_itself() {
    let logger = Logger::default();
    let source = logger.channel("source");
    let echo = logger.channel("echo");
    let handle: Arc<Mutex<Option<Listening>>> = Arc::default();
    let slot = handle.clone();
    let echo_for_listener = echo.clone();
    let listening = logger.listen(
        move |m: &Message| {
            let me = slot.lock().unwrap().take();
            if let Some(me) = me {
                me.remove();
            }
            echo_for_listener.info(&format!("got {}", m.text()));
        },
        &[&source],
    );
    *handle.lock().unwrap() = Some(listening);
    let (seen, _seen) = lines(&logger, &[&echo]);
    source.info("x");
    logger.flush();
    source.info("y");
    logger.flush();
    assert_eq!(take(&seen), ["echo:got x"]);
}

#[test]
fn a_listener_can_log_more_than_the_queue_holds() {
    let logger = Logger::default();
    let source = logger.channel("source");
    let echo = logger.channel("echo");
    let echo_for_listener = echo.clone();
    logger.listen(
        move |_: &Message| {
            for i in 0..3000 {
                echo_for_listener.info(&i.to_string());
            }
        },
        &[&source],
    );
    let (heard, _heard) = lines(&logger, &[&echo]);
    source.info("go");
    logger.flush();
    let want: Vec<String> = (0..3000).map(|i| format!("echo:{i}")).collect();
    assert_eq!(take(&heard), want);
}

#[test]
fn a_listener_that_feeds_itself_does_not_block_others() {
    let logger = Logger::default();
    let echo = logger.channel("echo");
    let again = echo.clone();
    let feeding = logger.listen(move |_: &Message| again.info("again"), &[&echo]);
    let (heard, _heard) = lines(&logger, &[&logger.channel("other")]);
    echo.info("go");
    logger.channel("other").info("still heard");
    logger.flush();
    feeding.remove();
    assert_eq!(take(&heard), ["other:still heard"]);
}

#[test]
fn concurrent_loggers_lose_nothing() {
    let logger = Logger::default();
    let (heard, _heard) = lines(&logger, &[]);
    let channel = logger.channel("shared");
    thread::scope(|scope| {
        for _ in 0..32 {
            scope.spawn(|| {
                for _ in 0..100 {
                    channel.info("[red]x[/]");
                }
            });
        }
    });
    logger.flush();
    assert_eq!(take(&heard).len(), 3200);
}

#[test]
fn a_policy_can_panic_after_the_message_is_delivered() {
    let logger = Logger::default();
    let (heard, _heard) = lines(&logger, &[]);
    logger.set_policy(|m: &Message| {
        if m.severity == Severity::Critical {
            Action::Panic
        } else {
            Action::Continue
        }
    });
    let c = logger.channel("c");
    c.info("fine");
    let result = panic::catch_unwind(AssertUnwindSafe(|| c.critical("boom")));
    assert!(result.is_err());
    assert_eq!(take(&heard), ["c:fine", "c:boom"]);
}

#[test]
fn plain_lines_have_a_timestamp_and_no_colors() {
    let out = Buffer::default();
    let logger = Logger::default();
    logger.listen(plain_listener(out.clone(), Verbosity::Brief), &[]);
    let time = Arc::new(Mutex::new(String::new()));
    let sink = time.clone();
    logger.listen(
        move |m: &Message| {
            *sink.lock().unwrap() = m.time.format("%Y-%m-%d %H:%M:%S%.3f ").to_string();
        },
        &[],
    );
    logger.channel("net").warning("[red]down[/]");
    logger.flush();
    let text = out.text();
    assert_timestamp(&text);
    assert_eq!(&text[..24], *time.lock().unwrap());
    assert_eq!(&text[24..], "WARNING  [net] down\n");
}

#[test]
fn plain_lines_can_show_the_call_site() {
    let out = Buffer::default();
    let logger = Logger::default();
    logger.listen(plain_listener(out.clone(), Verbosity::WithLine), &[]);
    logger.channel("c").info("x");
    logger.flush();
    let text = out.text();
    assert_timestamp(&text);
    assert!(
        text[24..].starts_with("INFO     [c] logging.rs:"),
        "{text:?}"
    );
}

#[test]
fn color_lines_style_the_level_and_the_message() {
    let out = Buffer::default();
    let logger = Logger::default();
    logger.listen(color_listener(out.clone(), Verbosity::Brief), &[]);
    let net = logger.channel("net");
    net.error("[blue]down[/]");
    net.info("up");
    logger.flush();
    let text = out.text();
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    assert_eq!(lines.len(), 2);
    assert_timestamp(lines[0]);
    assert_eq!(
        &lines[0][24..],
        "\x1b[91mERROR   \x1b[0m [net] \x1b[94mdown\x1b[0m\n"
    );
    assert_eq!(&lines[1][24..], "INFO     [net] up\n");
}

#[test]
fn color_listener_writes_to_a_file() {
    let path = std::env::temp_dir().join(format!("kiban-logging-{}", std::process::id()));
    let file = File::create(&path).unwrap();
    let logger = Logger::default();
    let listening = logger.listen(color_listener(file, Verbosity::Brief), &[]);
    logger.channel("c").info("x");
    logger.flush();
    listening.remove();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(text.ends_with("INFO     [c] x\n"), "{text:?}");
}
