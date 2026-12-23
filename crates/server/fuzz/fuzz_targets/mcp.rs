#![no_main]

#[path = "../app.rs"]
mod app;

use kiban_server::Request;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|body: &[u8]| {
    let mut request = Request::new(body.to_vec().into());
    *request.method_mut() = kiban_server::http::Method::POST;
    *request.uri_mut() = "/mcp".parse().unwrap();
    let response = app::block_on(async {
        static APP: std::sync::OnceLock<kiban_server::App> = std::sync::OnceLock::new();
        let app = APP.get_or_init(|| app::api().build());
        app.handle(request).await
    });
    assert!(!response.status().is_server_error(), "{response:?}");
});
