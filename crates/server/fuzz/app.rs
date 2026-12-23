use std::sync::LazyLock;

use kiban_server::web::{Files, StaticConfig, static_files};
use kiban_server::{Api, File, Form, Headers, Json, Nullable, Page, Path, Query, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
struct Id {
    id: i64,
}

#[derive(Deserialize, JsonSchema)]
struct Flags {
    #[serde(rename = "x-flag")]
    flag: Option<bool>,
    #[serde(rename = "x-list", default)]
    list: Vec<u8>,
}

#[derive(Deserialize, JsonSchema)]
struct Item {
    #[schemars(length(max = 8), email)]
    name: String,
    #[schemars(range(min = 1, max = 9))]
    count: Option<u8>,
    #[serde(default)]
    note: Nullable<String>,
    #[serde(default)]
    #[schemars(length(max = 3))]
    nested: Vec<Item>,
}

#[derive(Deserialize, JsonSchema)]
struct Upload {
    title: String,
    #[serde(default)]
    files: Vec<File>,
}

async fn save(
    Path(path): Path<Id>,
    Query(page): Query<Page>,
    Headers(flags): Headers<Flags>,
    Json(item): Json<Item>,
) -> Result<()> {
    let _ = (path.id, page.limit, flags.flag, flags.list);
    let _ = (item.name, item.count, item.note, item.nested.len());
    Ok(())
}

async fn upload(Form(upload): Form<Upload>) -> Result<Value> {
    Ok(json!([upload.title, upload.files.len()]))
}

pub fn api() -> Api {
    let mut api = Api::new("Fuzz", "1");
    api.post("/items/{id}", save).id("save").mcp();
    api.post("/upload", upload).id("upload").mcp();
    let files = Files::embedded(&[("index.html", b"home"), ("a/b.txt", b"b")]);
    let config = StaticConfig {
        spa: true,
        immutable: Some("a".to_owned()),
    };
    api.handle("/", static_files(files, config));
    api
}

pub fn block_on<T>(future: impl Future<Output = T>) -> T {
    static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    });
    RUNTIME.block_on(future)
}
