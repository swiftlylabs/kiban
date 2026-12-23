use criterion::{Criterion, criterion_group, criterion_main};
use kiban_server::testing::Client;
use kiban_server::{Api, Json};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize, Serialize, JsonSchema)]
struct User {
    #[schemars(length(min = 1, max = 64))]
    name: String,
    #[schemars(email)]
    email: String,
}

fn requests(c: &mut Criterion) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let mut api = Api::new("Bench", "1");
    api.get("/", || async { Ok("ok") });
    api.post("/users", |Json(user): Json<User>| async move { Ok(user) });
    let client = Client::new(api);

    c.bench_function("get", |b| {
        b.iter(|| runtime.block_on(client.get("/")).status(200))
    });
    let user = json!({ "name": "Ada", "email": "ada@example.com" });
    c.bench_function("post with validation", |b| {
        b.iter(|| runtime.block_on(client.post("/users", &user)).status(200))
    });
}

criterion_group!(benches, requests);
criterion_main!(benches);
