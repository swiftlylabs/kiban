use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use kiban_server::Api;
use kiban_server::http::{Method, StatusCode};
use kiban_server::testing::{Client, Response};
use kiban_server::web::{Files, StaticConfig, check, live, proxy, ready, static_files};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("kiban-server-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, text) in [
            ("site/index.html", "home"),
            ("site/assets/app.js", "js"),
            ("site/guide/index.html", "guide"),
            ("site/.env", "secret"),
            ("site/.git/config", "secret"),
            ("site/.well-known/x", "known"),
            ("outside.txt", "secret"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn site(files: Files) -> Client {
    let mut api = Api::new("Test", "1");
    api.get("/api/x", || async { Ok("route") });
    let config = StaticConfig {
        spa: true,
        immutable: Some("/assets/".to_owned()),
    };
    api.handle("/", static_files(files, config));
    Client::new(api)
}

async fn page(client: &Client, path: &str) -> Response {
    let headers = [("accept", "text/html")];
    client.send(Method::GET, path, &headers, "").await
}

#[tokio::test]
async fn serves_a_folder() {
    let folder = Folder::new("folder");
    let client = site(Files::directory(folder.0.join("site")).unwrap());

    let home = client.get("/").await.status(200);
    assert_eq!(home.text(), "home");
    assert_eq!(home.header("cache-control"), Some("no-cache"));
    assert_eq!(home.header("x-content-type-options"), Some("nosniff"));
    let script = client.get("/assets/app.js").await.status(200);
    assert!(
        script
            .header("cache-control")
            .unwrap()
            .contains("immutable")
    );
    let range = [("range", "bytes=1-1")];
    let part = client.send(Method::GET, "/assets/app.js", &range, "").await;
    assert_eq!((part.status.as_u16(), part.text().as_str()), (206, "s"));

    let moved = client.get("/guide?q=1").await.status(301);
    assert_eq!(moved.header("location"), Some("./guide/?q=1"));
    assert_eq!(client.get("/guide/").await.status(200).text(), "guide");
    assert_eq!(client.get("/api/x").await.text(), "\"route\"");
    assert_eq!(client.get("/.well-known/x").await.text(), "known");

    assert_eq!(page(&client, "/users/42").await.status(200).text(), "home");
    client.get("/api/typo").await.status(404);
    page(&client, "/missing.js").await.status(404);
    client.send(Method::POST, "/", &[], "").await.status(405);

    for path in [
        "/.env",
        "/.git/config",
        "/%2eenv",
        "/../outside.txt",
        "/%2e%2e/outside.txt",
        "/assets/..%2f..%2foutside.txt",
        "/%5c..%5coutside.txt",
        "/ENV~1",
        "/.env::$DATA",
        "/.env.",
        "/index.html%00.js",
    ] {
        let response = client.get(path).await;
        assert!(!response.text().contains("secret"), "{path}");
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_links_out_of_the_folder() {
    let folder = Folder::new("links");
    let site_folder = folder.0.join("site");
    std::os::unix::fs::symlink(folder.0.join("outside.txt"), site_folder.join("out.txt")).unwrap();
    std::os::unix::fs::symlink(site_folder.join(".env"), site_folder.join("env.txt")).unwrap();
    let client = site(Files::directory(site_folder).unwrap());
    client.get("/out.txt").await.status(404);
    client.get("/env.txt").await.status(404);
}

#[tokio::test]
async fn serves_embedded_files() {
    let client = site(Files::embedded(&[
        ("index.html", b"home"),
        ("assets/app.js", b"js"),
    ]));
    assert_eq!(client.get("/").await.status(200).text(), "home");
    let script = client.get("/assets/app.js").await.status(200);
    assert_eq!(script.header("content-type"), Some("text/javascript"));
    assert_eq!(page(&client, "/a/b").await.status(200).text(), "home");
    client.get("/assets/nope.js").await.status(404);
}

#[tokio::test(start_paused = true)]
async fn reports_health() {
    let mut api = Api::new("Test", "1");
    let draining = api.draining();
    api.handle("GET /healthz", live());
    let checks = [
        ("good", check(|| async { Ok(()) })),
        (
            "bad",
            check(|| async { Err("password in here".to_owned()) }),
        ),
        ("panics", check(|| async { panic!("boom") })),
        (
            "slow",
            check(|| async {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Ok(())
            }),
        ),
    ];
    api.handle(
        "GET /readyz",
        ready(Duration::from_secs(1), checks, Some(draining.clone())),
    );
    let client = Client::new(api);
    client.get("/healthz").await.status(200);
    let body: Value = client.get("/readyz").await.status(503).json();
    assert_eq!(
        body,
        json!({ "status": "unavailable", "checks":
                { "good": "ok", "bad": "failed", "panics": "failed", "slow": "timeout" } })
    );
    draining.store(true, Ordering::Relaxed);
    let body: Value = client.get("/readyz").await.status(503).json();
    assert_eq!(body, json!({ "status": "draining" }));
}

async fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap().to_ascii_lowercase()
}

#[tokio::test]
async fn proxies_requests_and_upgrades() {
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("http://{}/base", upstream.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = upstream.accept().await.unwrap();
        let head = read_head(&mut stream).await;
        stream
            .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
        let (mut stream, _) = upstream.accept().await.unwrap();
        read_head(&mut stream).await;
        stream
            .write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: echo\r\n\r\n",
            )
            .await
            .unwrap();
        let mut buffer = [0; 4];
        stream.read_exact(&mut buffer).await.unwrap();
        stream.write_all(&buffer).await.unwrap();
        head
    });

    let mut api = Api::new("Test", "1");
    api.handle("/", proxy(&target).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(api.build().serve(listener, std::future::pending()));

    let mut client = TcpStream::connect(address).await.unwrap();
    client
        .write_all(
            b"GET /a?b=1 HTTP/1.1\r\nHost: front\r\nX-Forwarded-For: 6.6.6.6\r\n\
              Connection: close, x-drop\r\nX-Drop: 1\r\n\r\n",
        )
        .await
        .unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 201"), "{response}");
    assert!(response.ends_with("ok"), "{response}");

    let mut client = TcpStream::connect(address).await.unwrap();
    client
        .write_all(
            b"GET /ws HTTP/1.1\r\nHost: front\r\nConnection: upgrade\r\nUpgrade: echo\r\n\r\n",
        )
        .await
        .unwrap();
    assert!(read_head(&mut client).await.starts_with("http/1.1 101"));
    client.write_all(b"ping").await.unwrap();
    let mut echoed = [0; 4];
    client.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"ping");

    let head = server.await.unwrap();
    assert!(head.starts_with("get /base/a?b=1 http/1.1"), "{head}");
    assert!(head.contains("x-forwarded-for: 127.0.0.1"), "{head}");
    assert!(head.contains("x-forwarded-host: front"), "{head}");
    assert!(head.contains("x-forwarded-proto: http"), "{head}");
    assert!(
        !head.contains("6.6.6.6") && !head.contains("x-drop"),
        "{head}"
    );
}

#[tokio::test]
async fn answers_502_without_an_upstream() {
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let mut api = Api::new("Test", "1");
    api.handle("/", proxy(&target).unwrap());
    Client::new(api).get("/x").await.status(502);
    assert!(proxy("ftp://example.com").is_err());
    assert!(proxy("/relative").is_err());
}
