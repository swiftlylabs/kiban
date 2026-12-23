//! A notes API: `cargo run -p kiban-server --example demo`, then open `http://127.0.0.1:8080/docs`.
//! The token for `/admin` is `dev-token`. Add `openapi` to print the spec instead.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kiban_logging::{Verbosity, color_listener};
use kiban_server::idempotency::{Config, MemoryStore, idempotency};
use kiban_server::metrics::Metrics;
use kiban_server::middleware::{
    CompressionLayer, RateLimit, SecureHeaders, from_layer, rate_limit, request_id, request_log,
    secure_headers, timeout,
};
use kiban_server::web::{Files, StaticConfig, live, ready, static_files};
use kiban_server::{
    Api, Created, Error, Event, File, Form, Json, Page, PageBody, Path, Query, Result, Scheme, Sse,
    State, decode_cursor, paginate,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Serialize, JsonSchema)]
struct Note {
    id: u32,
    title: String,
}

#[derive(Deserialize, JsonSchema)]
struct NewNote {
    /// What the note is about
    #[schemars(length(min = 1, max = 64))]
    title: String,
}

#[derive(Deserialize, JsonSchema)]
struct Upload {
    file: File,
}

#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<Note>>>);

async fn list_notes(
    State(notes): State<Notes>,
    Query(page): Query<Page>,
) -> Result<PageBody<Note>> {
    let after: u32 = match page.cursor.as_str() {
        "" => 0,
        cursor => decode_cursor(cursor)?,
    };
    let rows: Vec<Note> = notes
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|note| note.id > after)
        .take(page.limit as usize + 1)
        .cloned()
        .collect();
    paginate(rows, page.limit, |note| note.id)
}

async fn create_note(
    State(notes): State<Notes>,
    Json(new): Json<NewNote>,
) -> Result<Created<Note>> {
    let mut notes = notes.0.lock().unwrap();
    let note = Note {
        id: notes.len() as u32 + 1,
        title: new.title,
    };
    notes.push(note.clone());
    let url = format!("/notes/{}", note.id);
    Ok(Created::new(note).at(url))
}

async fn get_note(State(notes): State<Notes>, Path(id): Path<u32>) -> Result<Note> {
    let notes = notes.0.lock().unwrap();
    let note = notes.iter().find(|note| note.id == id);
    note.cloned()
        .ok_or_else(|| Error::not_found("Unknown Note").code(10008))
}

async fn upload(Form(upload): Form<Upload>) -> Result<Value> {
    let file = upload.file;
    Ok(json!({ "name": file.name, "bytes": file.data.len() }))
}

async fn stats() -> Result<Value> {
    Ok(json!({ "uptime": "since start" }))
}

async fn clock() -> Result<Sse> {
    let ticks = futures_util::stream::unfold(1, |n| async move {
        if n > 5 {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let tick = Event::default().event("tick").data(n.to_string());
        Some((tick, n + 1))
    });
    Ok(Sse::new(ticks))
}

async fn check_token(token: String, _scopes: Vec<String>) -> Result<()> {
    match token.as_str() {
        "dev-token" => Ok(()),
        _ => Err(Error::unauthorized("Wrong token.")),
    }
}

fn middleware(api: &mut Api) {
    let logger = api.logger().clone();
    logger.listen(color_listener(io::stderr(), Verbosity::Brief), &[]);

    let metrics = Metrics::default();
    api.layer(request_id(true));
    api.layer(request_log(logger.channel("http")));
    api.layer(metrics.middleware());
    api.layer(secure_headers(SecureHeaders::default()));
    api.layer(rate_limit(RateLimit::new(50.0)));
    api.layer(idempotency(Config::new(MemoryStore::default())));
    api.layer(from_layer(CompressionLayer::new()));
    api.handle("GET /metrics", metrics.service());
}

fn routes(api: &mut Api) {
    let mut notes = api.group("/notes");
    notes.tag("notes");
    notes
        .get("", list_notes)
        .id("list-notes")
        .summary("List the notes")
        .mcp();
    notes
        .post("", create_note)
        .id("create-note")
        .summary("Create a note")
        .mcp();
    notes
        .get("/{id}", get_note)
        .summary("Read a note")
        .error(404);

    let mut files = api.group("/files");
    files.tag("files");
    files.layer(timeout(Duration::from_secs(30)));
    files.post("", upload).max_body(10 << 20);

    let mut admin = api.group("/admin");
    admin.tag("admin").secured("bearer", &[]);
    admin.get("/stats", stats);

    api.get("/clock", clock).summary("Five ticks").mcp();
}

fn pages(api: &mut Api) {
    let draining = api.draining();
    api.handle("GET /healthz", live());
    api.handle(
        "GET /readyz",
        ready(Duration::from_secs(2), [], Some(draining)),
    );
    let home = Files::embedded(&[(
        "index.html",
        b"<!doctype html><title>Notes</title><a href=docs>API docs</a>",
    )]);
    api.handle("/", static_files(home, StaticConfig::default()));
}

fn build() -> Api {
    let mut api = Api::new("Notes", "1.0.0");
    api.description = "A demo of kiban-server.".to_owned();
    api.shutdown_delay = Duration::from_secs(1);
    api.state(Notes::default());
    api.scheme("bearer", Scheme::bearer(check_token));

    middleware(&mut api);
    routes(&mut api);
    pages(&mut api);
    api
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let api = build();
    if std::env::args().nth(1).as_deref() == Some("openapi") {
        print!("{}", api.spec_json());
        return Ok(());
    }
    let address = std::env::var("ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    println!("listening on {address}");
    api.run(&address).await
}
