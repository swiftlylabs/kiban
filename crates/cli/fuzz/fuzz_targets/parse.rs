#![no_main]

#[path = "../app.rs"]
mod app;

use std::io;

use kiban_cli::Error;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|args: Vec<&str>| {
    let app = app::app();
    let mut errors = Vec::new();
    let result = app.run_with(&args, &mut io::empty(), &mut io::sink(), &mut errors);
    assert!(
        matches!(result, Ok(()) | Err(Error::Usage { .. })),
        "{args:?}: {result:?}"
    );
    app.report(result, &mut errors);
});
