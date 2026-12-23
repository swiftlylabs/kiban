use std::sync::Arc;
use std::time::Duration;

use hyper_util::rt::{TokioExecutor, TokioIo};
use kiban_server::http::Request;
use kiban_server::middleware::Peer;
use kiban_server::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use kiban_server::rustls::{ClientConfig, RootCertStore, ServerConfig};
use kiban_server::{Api, Body, Parts};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsConnector;

const REQUEST: &[u8] = b"GET /slow HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";

fn api() -> Api {
    let mut api = Api::new("Test", "1");
    api.get("/slow", |parts: Parts| async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok(parts.extensions.get::<Peer>().map(|p| p.0.ip().to_string()))
    });
    api.get("/tool", || async { Ok(()) }).mcp();
    api
}

#[tokio::test]
async fn finishes_requests_before_stopping() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = api().build();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(app.clone().serve(listener, async {
        let _ = stopped.await;
    }));

    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(REQUEST).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.send(()).unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    assert!(response.ends_with("\"127.0.0.1\""), "{response}");
    server.await.unwrap().unwrap();
    assert!(app.draining());
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn gives_up_after_the_shutdown_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut api = api();
    api.shutdown_timeout = Duration::from_millis(10);
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(api.build().serve(listener, async {
        let _ = stopped.await;
    }));
    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(REQUEST).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.send(()).unwrap();
    let error = server.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}

#[tokio::test]
async fn closes_connections_that_send_no_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut api = api();
    api.header_timeout = Duration::from_millis(100);
    tokio::spawn(api.build().serve(listener, std::future::pending()));
    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
    let mut response = Vec::new();
    let closed = tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut response));
    closed.await.expect("the server closes the connection").ok();
}

#[tokio::test]
async fn serves_https_with_http2() {
    let provider = Arc::new(kiban_server::rustls::crypto::aws_lc_rs::default_provider());
    let key = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let certificate = key.cert.der().clone();
    let private = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()));
    let server = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], private)
        .unwrap();
    let mut api = api();
    api.tls = Some(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(api.build().serve(listener, std::future::pending()));

    let mut roots = RootCertStore::empty();
    roots.add(certificate).unwrap();
    let client = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connect = async |protocol: &[u8]| {
        let mut client = client.clone();
        client.alpn_protocols = vec![protocol.to_vec()];
        let tcp = TcpStream::connect(address).await.unwrap();
        let name = ServerName::try_from("localhost").unwrap();
        TlsConnector::from(Arc::new(client))
            .connect(name, tcp)
            .await
            .unwrap()
    };

    let mut stream = connect(b"http/1.1").await;
    stream.write_all(REQUEST).await.unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");

    let stream = connect(b"h2").await;
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    // There is no `Host` header over HTTP/2, and the origin check still has to match.
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let request = Request::post("https://localhost/mcp")
        .header("origin", "https://localhost")
        .body(Body::from(ping))
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    assert_eq!(response.status(), 200);
}

#[cfg(unix)]
#[tokio::test]
async fn serves_a_unix_socket_and_replaces_a_stale_one() {
    use tokio::net::UnixStream;

    let path = std::env::temp_dir().join(format!("kiban-server-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let address = format!("unix:{}", path.display());
    let server = {
        let address = address.clone();
        tokio::spawn(async move { api().run_until(&address, std::future::pending()).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut client = UnixStream::connect(&path).await.unwrap();
    client.write_all(REQUEST).await.unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");

    assert!(api().run_until(&address, async {}).await.is_err());
    server.abort();
    let file = path.with_extension("txt");
    std::fs::write(&file, "keep").unwrap();
    let address = format!("unix:{}", file.display());
    assert!(api().run_until(&address, async {}).await.is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
    std::fs::remove_file(file).unwrap();
    std::fs::remove_file(path).unwrap();
}
