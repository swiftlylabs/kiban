use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kiban_server::http::{Method, StatusCode, header};
use kiban_server::idempotency::{Config, MemoryStore, check_store, idempotency};
use kiban_server::metrics::Metrics;
use kiban_server::middleware::{
    CompressionLayer, CorsLayer, Peer, RateLimit, SecureHeaders, Span, Tracer, allowed_hosts,
    basic_auth, bearer, concurrency_limit, cross_origin_protection, from_layer, rate_limit,
    real_ip, request_id, request_log, secure_headers, timeout, trace,
};
use kiban_server::testing::Client;
use kiban_server::{Api, Body, Error, Extension, Parts, Request};
use serde_json::json;

fn api() -> Api {
    let mut api = Api::new("Test", "1");
    api.get("/hello", || async { Ok("hello".repeat(100)) });
    api.get("/slow", || async {
        tokio::time::sleep(Duration::from_secs(60)).await;
        Ok(())
    });
    api
}

#[tokio::test(start_paused = true)]
async fn times_out() {
    let mut api = api();
    api.layer(timeout(Duration::from_secs(1)));
    Client::new(api).get("/slow").await.status(503);
}

#[tokio::test]
async fn sets_request_ids_and_secure_headers() {
    let mut api = api();
    api.layer(request_id(true));
    api.layer(secure_headers(SecureHeaders::default()));
    let client = Client::new(api);
    let kept = [("x-request-id", "abc-1")];
    let response = client.send(Method::GET, "/hello", &kept, "").await;
    assert_eq!(response.header("x-request-id"), Some("abc-1"));
    assert_eq!(response.header("x-frame-options"), Some("DENY"));
    let refused = [("x-request-id", "has space")];
    let response = client.send(Method::GET, "/missing", &refused, "").await;
    assert_eq!(response.header("x-request-id").unwrap().len(), 32);
}

#[tokio::test]
async fn takes_tower_layers() {
    let mut api = api();
    api.layer(from_layer(CompressionLayer::new()));
    api.layer(from_layer(CorsLayer::permissive()));
    let client = Client::new(api);
    let headers = [("accept-encoding", "gzip"), ("origin", "https://a.example")];
    let response = client
        .send(Method::GET, "/hello", &headers, "")
        .await
        .status(200);
    assert_eq!(response.header("content-encoding"), Some("gzip"));
    assert_eq!(response.header("access-control-allow-origin"), Some("*"));
}

#[tokio::test(start_paused = true)]
async fn limits_the_rate() {
    let mut api = api();
    let mut limit = RateLimit::new(1.0).key(|request: &Request| {
        let key = request.headers().get("x-key")?;
        Some(key.to_str().ok()?.to_owned())
    });
    limit.burst = 2;
    limit.max_keys = 2;
    api.layer(rate_limit(limit));
    let client = Client::new(api);
    let get = async |key: &str| {
        let headers = [("x-key", key)];
        client.send(Method::GET, "/hello", &headers, "").await
    };
    get("a").await.status(200);
    get("a").await.status(200);
    let limited = get("a").await.status(429);
    assert_eq!(limited.header("retry-after"), Some("1"));
    client.get("/hello").await.status(200);
    get("b").await.status(200);
    // The table is full, so newcomers share a bucket and nobody is reset.
    get("c").await.status(200);
    get("d").await.status(200);
    get("e").await.status(429);
    get("a").await.status(429);
    tokio::time::advance(Duration::from_secs(1)).await;
    get("a").await.status(200);
}

#[tokio::test]
async fn checks_bearer_tokens() {
    let mut api = Api::new("Test", "1");
    let mut group = api.group("/private");
    group.layer(bearer(|token| async move {
        match token.as_str() {
            "good" => Ok("ann"),
            _ => Err(Error::unauthorized("no")),
        }
    }));
    group.get("/x", |_: Extension<&'static str>| async { Ok(()) });
    let client = Client::new(api);
    let get = async |value: &str| {
        let headers = [("authorization", value)];
        client.send(Method::GET, "/private/x", &headers, "").await
    };
    get("bearer good").await.status(204);
    get("Bearer bad").await.status(401);
    let missing = get("Basic x").await.status(401);
    assert_eq!(missing.header("www-authenticate"), Some("Bearer"));
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<(String, u16)>>>);

struct Recording(Recorder);

impl Tracer for Recorder {
    fn start(&self, _: &mut Request) -> Option<Box<dyn Span>> {
        Some(Box::new(Recording(self.clone())))
    }
}

impl Span for Recording {
    fn end(self: Box<Self>, route: &str, status: StatusCode) {
        self.0
            .0
            .lock()
            .unwrap()
            .push((route.to_owned(), status.as_u16()));
    }
}

#[tokio::test]
async fn measures_traces_and_logs_by_route() {
    let mut api = api();
    let metrics = Metrics::default();
    let recorder = Recorder::default();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let channel = api.logger().channel("http");
    let sink = lines.clone();
    let _listening = api.logger().listen(
        move |message| sink.lock().unwrap().push(message.text()),
        &[&channel],
    );
    api.layer(metrics.middleware());
    api.layer(trace(recorder.clone()));
    api.layer(request_log(channel));
    api.handle("GET /metrics", metrics.service());
    let logger = api.logger().clone();
    let client = Client::new(api);
    client.get("/hello?secret=1").await.status(200);
    client.get("/nope/123").await.status(404);
    let text = client.get("/metrics").await.status(200).text();
    assert!(
        text.contains(r#"http_requests_total{method="GET",route="GET /hello",status="200"} 1"#),
        "{text}"
    );
    assert!(text.contains(r#"route="unrouted",status="404""#), "{text}");
    assert!(text.contains("http_requests_in_flight 1"), "{text}");
    assert_eq!(
        recorder.0.lock().unwrap()[0],
        ("GET /hello".to_owned(), 200)
    );
    logger.flush();
    let lines = lines.lock().unwrap();
    assert!(lines[0].contains("GET \"/hello\" 200"), "{lines:?}");
    assert!(!lines[0].contains("secret"));
}

fn orders(count: &Arc<AtomicU32>) -> Api {
    let mut api = Api::new("Test", "1");
    let count = count.clone();
    api.layer(idempotency(Config::new(MemoryStore::default())));
    api.post("/orders", move || {
        let count = count.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(json!({ "order": count.fetch_add(1, Ordering::SeqCst) + 1 }))
        }
    });
    api.post("/failing", || async {
        Err::<(), _>(Error::new(StatusCode::BAD_GATEWAY, ""))
    });
    api
}

#[tokio::test]
async fn replays_idempotent_requests() {
    let count = Arc::new(AtomicU32::new(0));
    let client = Client::new(orders(&count));
    let post = async |path: &str, key: &str, who: &str, body: &'static str| {
        let headers = [("idempotency-key", key), ("authorization", who)];
        client.send(Method::POST, path, &headers, body).await
    };
    let first = post("/orders", "k1", "ann", "a").await.status(200);
    let again = post("/orders", "k1", "ann", "a").await.status(200);
    assert_eq!(again.body, first.body);
    assert_eq!(again.header("idempotent-replayed"), Some("true"));
    assert_eq!(
        again.header(header::CONTENT_TYPE.as_str()),
        Some("application/json")
    );
    post("/orders", "k1", "ann", "b").await.status(422);
    // Another caller can neither read the answer nor block the key.
    let other = post("/orders", "k1", "bob", "a").await.status(200);
    assert_eq!(other.header("idempotent-replayed"), None);
    assert_eq!(count.load(Ordering::SeqCst), 2);

    let (one, two) = tokio::join!(
        post("/orders", "k2", "ann", "a"),
        post("/orders", "k2", "ann", "a")
    );
    let mut statuses = [one.status.as_u16(), two.status.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);

    post("/failing", "k3", "ann", "").await.status(502);
    let retried = post("/failing", "k3", "ann", "").await.status(502);
    assert_eq!(retried.header("idempotent-replayed"), None);
    post("/orders", &"k".repeat(256), "ann", "")
        .await
        .status(400);
}

#[tokio::test]
async fn finishes_an_idempotent_request_whose_client_left() {
    let count = Arc::new(AtomicU32::new(0));
    let app = orders(&count).build();
    let request = || {
        let mut request = Request::new(Body::empty());
        *request.method_mut() = Method::POST;
        *request.uri_mut() = "/orders".parse().unwrap();
        request
            .headers_mut()
            .insert("idempotency-key", "gone".parse().unwrap());
        request
    };
    let abandoned = tokio::time::timeout(Duration::from_millis(10), app.handle(request()));
    assert!(abandoned.await.is_err());
    tokio::time::sleep(Duration::from_millis(100)).await;
    let response = app.handle(request()).await;
    assert_eq!(response.headers()["idempotent-replayed"], "true");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_memory_store_behaves() {
    check_store(MemoryStore::default).await;
}

#[tokio::test]
async fn checks_basic_credentials() {
    let mut api = Api::new("Test", "1");
    let mut group = api.group("/private");
    group.layer(basic_auth("admin", |user, password| async move {
        match (user.as_str(), password.as_str()) {
            ("ann", "a:b") => Ok(()),
            ("down", _) => Err(std::io::Error::other("database down").into()),
            _ => Err(Error::unauthorized("no")),
        }
    }));
    group.get("/x", || async { Ok(()) });
    let client = Client::new(api);
    let get = async |value: &str| {
        let headers = [("authorization", value)];
        client.send(Method::GET, "/private/x", &headers, "").await
    };
    // ann:a:b, ann:no, down:x
    get("Basic YW5uOmE6Yg==").await.status(204);
    get("basic YW5uOm5v").await.status(401);
    assert!(
        !get("Basic ZG93bjp4")
            .await
            .status(401)
            .text()
            .contains("database")
    );
    for bad in ["", "Basic !!!", "Basic YW5u", "Bearer YW5uOmE6Yg=="] {
        let response = get(bad).await.status(401);
        assert_eq!(
            response.header("www-authenticate"),
            Some("Basic realm=\"admin\", charset=\"UTF-8\""),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn takes_the_client_address_only_from_trusted_proxies() {
    let mut api = Api::new("Test", "1");
    api.layer(real_ip(|ip| {
        ip.is_loopback() || ip.to_string() == "10.0.0.2"
    }));
    api.get("/ip", |parts: Parts| async move {
        Ok(parts.extensions.get::<Peer>().map(|p| p.0.ip().to_string()))
    });
    let app = api.build();
    let seen = async |peer: &str, forwarded: &[&str]| {
        let mut request = Request::new(Body::empty());
        *request.uri_mut() = "/ip".parse().unwrap();
        request.extensions_mut().insert(Peer(peer.parse().unwrap()));
        for value in forwarded {
            request
                .headers_mut()
                .append("x-forwarded-for", value.parse().unwrap());
        }
        let body = app.handle(request).await.into_body();
        let body = axum::body::to_bytes(body, 100).await.unwrap();
        serde_json::from_slice::<String>(&body).unwrap()
    };
    assert_eq!(seen("127.0.0.1:1", &["6.6.6.6, 1.2.3.4"]).await, "1.2.3.4");
    assert_eq!(
        seen("127.0.0.1:1", &["6.6.6.6", "1.2.3.4:80, 10.0.0.2"]).await,
        "1.2.3.4"
    );
    assert_eq!(
        seen("[::ffff:127.0.0.1]:1", &["[2001:db8::1]:80"]).await,
        "2001:db8::1"
    );
    assert_eq!(seen("8.8.8.8:1", &["1.2.3.4"]).await, "8.8.8.8");
    assert_eq!(seen("127.0.0.1:1", &["1.2.3.4, junk"]).await, "127.0.0.1");
    assert_eq!(seen("127.0.0.1:1", &[]).await, "127.0.0.1");
}

#[tokio::test]
async fn refuses_unknown_hosts() {
    let mut api = api();
    api.layer(allowed_hosts(["api.example.com", "[::1]"]));
    let client = Client::new(api);
    let get = async |host: &str| {
        let headers = [("host", host)];
        client.send(Method::GET, "/hello", &headers, "").await
    };
    get("api.example.com").await.status(200);
    get("API.example.com:8080").await.status(200);
    get("[::1]:80").await.status(200);
    for host in [
        "evil.example",
        "api.example.com.evil.example",
        "evil@api.example.com",
        "",
    ] {
        get(host).await.status(421);
    }
    client.get("/hello").await.status(421);
}

#[tokio::test]
async fn refuses_cross_origin_writes() {
    let mut api = Api::new("Test", "1");
    api.layer(cross_origin_protection(["https://app.example"]));
    api.get("/x", || async { Ok(()) });
    api.post("/x", || async { Ok(()) });
    let client = Client::new(api);
    let send = async |method: Method, headers: &[(&str, &str)]| {
        client.send(method, "/x", headers, "").await.status.as_u16()
    };
    let host = ("host", "api.example");
    let cross = ("sec-fetch-site", "cross-site");
    let evil = ("origin", "https://evil.example");
    assert_eq!(send(Method::GET, &[host, cross, evil]).await, 204);
    assert_eq!(send(Method::POST, &[host]).await, 204);
    assert_eq!(send(Method::POST, &[host, cross]).await, 403);
    assert_eq!(
        send(Method::POST, &[host, ("sec-fetch-site", "same-site")]).await,
        403
    );
    assert_eq!(
        send(
            Method::POST,
            &[host, ("sec-fetch-site", "same-origin"), evil]
        )
        .await,
        204
    );
    assert_eq!(send(Method::POST, &[host, evil]).await, 403);
    assert_eq!(send(Method::POST, &[host, ("origin", "null")]).await, 403);
    assert_eq!(
        send(Method::POST, &[host, ("origin", "https://api.example")]).await,
        204
    );
    let trusted = ("origin", "https://app.example");
    assert_eq!(send(Method::POST, &[host, cross, trusted]).await, 204);
}

#[tokio::test(start_paused = true)]
async fn limits_concurrent_requests() {
    let mut api = api();
    let mut group = api.group("/g");
    group.layer(concurrency_limit(1));
    group.get("/slow", || async {
        tokio::time::sleep(Duration::from_secs(60)).await;
        Ok(())
    });
    group.get("/fast", || async { Ok(()) });
    let client = Client::new(api);
    let (slow, shed) = tokio::join!(client.get("/g/slow"), async {
        client.get("/hello").await.status(200);
        client.get("/g/fast").await
    });
    slow.status(204);
    assert_eq!(shed.status(503).header("retry-after"), Some("1"));
    client.get("/g/fast").await.status(204);

    // A client that goes away gives its place back.
    let gone = tokio::time::timeout(Duration::from_secs(1), client.get("/g/slow"));
    assert!(gone.await.is_err());
    client.get("/g/fast").await.status(204);
}
