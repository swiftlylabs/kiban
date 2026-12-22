#![no_main]

#[path = "../app.rs"]
mod app;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (&str, Vec<&str>)| {
    let (current, words) = input;
    let current = format!("={current}");
    let mut args = vec!["__complete", &current];
    args.extend(words);
    for row in app::app().output(&args).unwrap().split_terminator('\n') {
        let (value, _) = row.split_once('\t').unwrap();
        assert!(value.starts_with(&current[1..]), "{args:?}: {row:?}");
    }
});
