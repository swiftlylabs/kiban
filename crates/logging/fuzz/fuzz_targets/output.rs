#![no_main]

use std::io;
use std::sync::{Arc, LazyLock, Mutex};

use kiban_logging::{Logger, Message, Severity, Verbosity, color_listener, plain_listener};
use libfuzzer_sys::fuzz_target;

type Rendered = Arc<Mutex<Vec<String>>>;

static LOGGER: LazyLock<(Logger, Rendered)> = LazyLock::new(|| {
    let logger = Logger::default();
    let rendered = Rendered::default();
    let sink = rendered.clone();
    logger.listen(move |m: &Message| sink.lock().unwrap().push(m.ansi()), &[]);
    logger.listen(color_listener(io::sink(), Verbosity::WithLine), &[]);
    logger.listen(plain_listener(io::sink(), Verbosity::WithLine), &[]);
    (logger, rendered)
});

fn own_code_len(text: &str) -> Option<usize> {
    if let Some(style) = text.strip_prefix("\x1b[") {
        let end = style.find(|c: char| !c.is_ascii_digit() && c != ';')?;
        return style[end..].starts_with('m').then_some(2 + end + 1);
    }
    let link = text.strip_prefix("\x1b]8;;")?;
    let end = link.find(char::is_control)?;
    link[end..].starts_with("\x1b\\").then_some(5 + end + 2)
}

fn without_own_codes(mut text: &str) -> String {
    let mut rest = String::new();
    while let Some(start) = text.find('\x1b') {
        rest.push_str(&text[..start]);
        text = &text[start..];
        let len = own_code_len(text).unwrap_or_else(|| {
            rest.push('\x1b');
            1
        });
        text = &text[len..];
    }
    rest + text
}

fuzz_target!(|input: (&str, &str)| {
    let (markup, outside) = input;
    let (logger, rendered) = &*LOGGER;
    let channel = logger.channel("fuzz");
    channel.info(&format!("{markup}{outside}"));
    channel.log_fmt(Severity::Error, format_args!("{outside}"));
    logger.flush();

    let rendered = std::mem::take(&mut *rendered.lock().unwrap());
    let rest = without_own_codes(&rendered[0]);
    assert!(
        !rest
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'),
        "{:?}",
        rendered[0]
    );
    assert!(!rendered[1].contains('\x1b'), "{:?}", rendered[1]);
});
