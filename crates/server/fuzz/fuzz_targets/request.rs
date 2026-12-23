#![no_main]

#[path = "../app.rs"]
mod app;

use kiban_server::Request;
use libfuzzer_sys::arbitrary::{self, Arbitrary};
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Input<'a> {
    route: u8,
    path: &'a str,
    headers: Vec<(u8, &'a [u8])>,
    body: &'a [u8],
}

const NAMES: [&str; 8] = [
    "content-type",
    "accept",
    "x-flag",
    "x-list",
    "cookie",
    "range",
    "if-none-match",
    "origin",
];
const TYPES: [&str; 4] = [
    "application/json",
    "application/x-www-form-urlencoded",
    "multipart/form-data; boundary=b",
    "text/plain",
];

fuzz_target!(|input: Input<'_>| {
    let prefix = ["/items/", "/upload", "/", "/openapi.json", "/docs"][input.route as usize % 5];
    let path = format!("{prefix}{}", input.path);
    let Ok(uri) = path.parse() else { return };
    let mut request = Request::new(input.body.to_vec().into());
    if input.route % 2 == 0 {
        *request.method_mut() = kiban_server::http::Method::POST;
    }
    *request.uri_mut() = uri;
    let kind = TYPES[input.route as usize / 5 % TYPES.len()];
    request
        .headers_mut()
        .insert("content-type", kind.parse().unwrap());
    for (name, value) in input.headers {
        let name = NAMES[name as usize % NAMES.len()];
        if let Ok(value) = kiban_server::http::HeaderValue::from_bytes(value) {
            request.headers_mut().append(name, value);
        }
    }
    let response = app::block_on(async {
        static APP: std::sync::OnceLock<kiban_server::App> = std::sync::OnceLock::new();
        let app = APP.get_or_init(|| app::api().build());
        app.handle(request).await
    });
    assert!(!response.status().is_server_error(), "{path}: {response:?}");
});
