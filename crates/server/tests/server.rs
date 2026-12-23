use std::sync::{Arc, Mutex};

use kiban_server::http::{Method, header};
use kiban_server::testing::Client;
use kiban_server::{
    Api, Body, Cookies, Created, Detail, Docs, Error, Event, Extension, File, Form, Headers, Json,
    Nullable, Optional, Page, PageBody, Path, Query, Reply, Result, Scheme, Sse, State, Stream,
    bearer_token, decode_cursor, paginate,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
struct IdPath {
    id: u32,
}

#[derive(Deserialize, JsonSchema)]
struct Pair {
    a: u32,
    b: String,
}

#[derive(Deserialize, JsonSchema)]
struct Filter {
    #[serde(default)]
    tag: Vec<String>,
    #[serde(default)]
    #[schemars(range(min = 1, max = 100))]
    limit: Option<u8>,
    #[serde(default)]
    dry: bool,
}

#[derive(Deserialize, JsonSchema)]
struct Trace {
    #[serde(rename = "X-Trace")]
    trace: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct Session {
    session: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Seen {
    id: u32,
    tags: Vec<String>,
    limit: Option<u8>,
    dry: bool,
    trace: Option<String>,
    session: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Item {
    #[schemars(range(min = 1))]
    qty: u32,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Address {
    #[schemars(length(min = 2))]
    city: String,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct NewUser {
    /// Display name
    #[schemars(length(min = 1, max = 8))]
    name: String,
    #[schemars(email)]
    email: String,
    addr: Option<Address>,
    #[serde(default)]
    #[schemars(length(max = 3))]
    items: Vec<Item>,
}

#[derive(Deserialize, JsonSchema)]
struct PatchBody {
    #[serde(default)]
    name: Optional<String>,
    #[serde(default)]
    nick: Nullable<String>,
}

#[derive(Deserialize, JsonSchema)]
struct Upload {
    title: String,
    #[serde(default)]
    count: u32,
    file: File,
}

#[derive(Deserialize, JsonSchema)]
struct Login {
    user: String,
    #[serde(default)]
    roles: Vec<String>,
}

async fn read_user(
    Path(id): Path<u32>,
    Query(filter): Query<Filter>,
    Headers(trace): Headers<Trace>,
    Cookies(session): Cookies<Session>,
) -> Result<Seen> {
    Ok(Seen {
        id,
        tags: filter.tag,
        limit: filter.limit,
        dry: filter.dry,
        trace: trace.trace,
        session: session.session,
    })
}

async fn create(Json(user): Json<NewUser>) -> Result<Created<NewUser>> {
    if user.name == "taken" {
        return Err(Error::invalid(vec![Detail::new(
            "name",
            "NAME_TAKEN",
            "Name is taken.",
        )]));
    }
    Ok(Created::new(user).at("/users/1"))
}

async fn patch(Json(change): Json<PatchBody>) -> Result<Value> {
    let nick = match change.nick {
        Nullable::Missing => "missing".to_owned(),
        Nullable::Null => "null".to_owned(),
        Nullable::Value(v) => v,
    };
    Ok(json!({ "name": change.name.0, "nick": nick }))
}

async fn upload(Form(form): Form<Upload>) -> Result<Value> {
    Ok(json!({
        "title": form.title,
        "count": form.count,
        "name": form.file.name,
        "type": form.file.content_type,
        "data": String::from_utf8_lossy(&form.file.data),
    }))
}

async fn login(Form(login): Form<Login>) -> Result<Value> {
    Ok(json!({ "user": login.user, "roles": login.roles }))
}

async fn blob(file: File) -> Result<File> {
    Ok(file)
}

async fn list(Query(page): Query<Page>) -> Result<PageBody<u32>> {
    let after: u32 = match page.cursor.as_str() {
        "" => 0,
        cursor => decode_cursor(cursor)?,
    };
    let rows = (after + 1..=5).take(page.limit as usize + 1).collect();
    paginate(rows, page.limit, |last| *last)
}

async fn broken() -> Result<()> {
    Err(Error::from(std::io::Error::other("secret detail")))
}

async fn panics() -> Result<()> {
    panic!("secret detail");
}

async fn stream() -> Result<Stream> {
    Ok(Stream(Body::from("streamed")))
}

async fn events() -> Result<Sse> {
    let events = [
        Event::default().event("tick").data("one"),
        Event::default().data("two\nthree"),
    ];
    Ok(Sse::new(futures_util::stream::iter(events)))
}

fn api() -> Api {
    let mut api = Api::new("Test </script>", "1.0.0");
    api.get("/users/{id}", read_user);
    api.post("/users", create).summary("Create a user");
    api.patch("/users", patch);
    api.post("/upload", upload);
    api.post("/login", login);
    api.post("/blob", blob);
    api.get("/users", list);
    api.get("/nothing", || async { Ok(()) });
    api.get("/broken", broken);
    api.get("/panic", panics);
    api.get("/stream", stream);
    api.get("/events", events);
    api
}

#[tokio::test]
async fn binds_every_location() {
    let client = Client::new(api());
    let response = client
        .send(
            Method::GET,
            "/users/7?tag=a,b&tag=c+d&limit=5&dry=true",
            &[("x-trace", "t1"), ("cookie", "a=1; session=s1")],
            Body::empty(),
        )
        .await
        .status(200);
    assert_eq!(
        response.json::<Value>(),
        json!({ "id": 7, "tags": ["a", "b", "c d"], "limit": 5, "dry": true,
                "trace": "t1", "session": "s1" })
    );
}

#[tokio::test]
async fn reports_every_parameter_problem() {
    let client = Client::new(api());
    let problem: Value = client
        .get("/users/x?limit=0&dry=maybe")
        .await
        .status(422)
        .json();
    assert_eq!(problem["code"], 50035);
    assert_eq!(problem["message"], "Invalid Form Body");
    let code = |field: &str| problem["errors"][field]["_errors"][0]["code"].clone();
    assert_eq!(code("id"), "BASE_TYPE_BAD_TYPE", "{problem}");
    assert_eq!(code("limit"), "NUMBER_TYPE_MIN", "{problem}");
    assert_eq!(code("dry"), "BASE_TYPE_BAD_TYPE", "{problem}");

    client.get("/users/1?tag=%ff").await.status(422);
    // Too large for the type, which the schema only says through minimum and format.
    client.get("/users/99999999999").await.status(422);
    client.get("/users/1?limit=300").await.status(422);
}

#[tokio::test]
async fn validates_bodies_with_nested_locations() {
    let client = Client::new(api());
    let response = client
        .post(
            "/users",
            &json!({ "email": "nope", "addr": { "city": "x" }, "items": [{ "qty": 1 }, { "qty": 0 }] }),
        )
        .await
        .status(422);
    assert_eq!(response.header("content-type"), Some("application/json"));
    let one =
        |code: &str, message: &str| json!({ "_errors": [{ "code": code, "message": message }] });
    assert_eq!(
        response.json::<Value>()["errors"],
        json!({
            "name": one("BASE_TYPE_REQUIRED", "This field is required."),
            "email": one("EMAIL_TYPE_INVALID_EMAIL", "Not a well formed email address."),
            "addr": { "city": one("BASE_TYPE_MIN_LENGTH", "Must be 2 or more in length.") },
            "items": { "1": { "qty": one(
                "NUMBER_TYPE_MIN",
                "Value should be greater than or equal to 1.",
            ) } },
        })
    );

    let many = json!({ "name": "a", "email": "a@b.co", "items": vec![json!({ "qty": 1 }); 4] });
    let problem: Value = client.post("/users", &many).await.status(422).json();
    assert_eq!(
        problem["errors"]["items"],
        one("BASE_TYPE_MAX_LENGTH", "Must be 3 or fewer in length.")
    );
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Platform {
    Desktop,
    Android,
    Ios,
}

#[derive(Deserialize, JsonSchema)]
enum Colour {
    /// Warm
    Red,
    /// Cold
    Blue,
}

#[derive(Deserialize, JsonSchema)]
struct Activity {
    platform: Platform,
    #[serde(rename = "type")]
    #[schemars(extend("enum" = [0, 1, 2, 3, 4, 5]))]
    kind: u8,
    colour: Option<Colour>,
    shade: Option<Platform>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Presence {
    activities: Vec<Activity>,
}

#[tokio::test]
async fn answers_errors_in_the_nested_shape() {
    let mut api = Api::new("Test", "1");
    api.post("/presence", |Json(presence): Json<Presence>| async move {
        let first = presence.activities.first();
        Ok(first.map(|a| {
            let seen = (&a.platform, &a.colour, &a.shade);
            let _ = seen;
            a.kind
        }))
    });
    let client = Client::new(api);
    let send = async |body: Value| client.post("/presence", &body).await.status(422);
    let choices =
        |message: &str| json!({ "_errors": [{ "code": "BASE_TYPE_CHOICES", "message": message }] });
    let platforms = "Value must be one of ('desktop', 'android', 'ios').";

    let response = send(json!({ "activities": [{ "platform": "web", "type": 9 }] })).await;
    assert_eq!(
        response.json::<Value>(),
        json!({
            "code": 50035,
            "errors": { "activities": { "0": {
                "platform": choices(platforms),
                "type": choices("Value must be one of (0, 1, 2, 3, 4, 5)."),
            } } },
            "message": "Invalid Form Body"
        })
    );

    let body = json!({ "activities": [
        { "platform": "ios", "type": 0, "colour": "Green", "shade": "web" }
    ] });
    let problem: Value = send(body).await.json();
    let activity = &problem["errors"]["activities"]["0"];
    assert_eq!(
        activity["colour"],
        choices("Value must be one of ('Red', 'Blue').")
    );
    assert_eq!(activity["shade"], choices(platforms));

    let problem: Value = send(json!({ "activities": [], "extra": 1 })).await.json();
    assert_eq!(
        problem["errors"]["extra"]["_errors"][0]["code"],
        "MODEL_TYPE_UNKNOWN_FIELD"
    );

    let response = client
        .send(Method::POST, "/presence", &[], "{")
        .await
        .status(400);
    assert_eq!(
        response.json::<Value>(),
        json!({ "code": 50109, "message": "The request body contains invalid JSON." })
    );
    let missing: Value = client.get("/nope").await.status(404).json();
    assert_eq!(missing, json!({ "code": 0, "message": "404: Not Found" }));
}

#[tokio::test]
async fn answers_bodies_and_refuses_bad_ones() {
    let client = Client::new(api());
    let user = json!({ "name": "Ada", "email": "ada@example.com" });
    let response = client.post("/users", &user).await.status(201);
    assert_eq!(response.header("location"), Some("/users/1"));
    client
        .post("/users", &json!({ "name": "taken", "email": "a@b.co" }))
        .await
        .status(422);

    let send = async |kind: &str, body: &'static str| {
        let headers = [("content-type", kind)];
        client.send(Method::POST, "/users", &headers, body).await
    };
    send("text/plain", r#"{"name":"a","email":"a@b.co"}"#)
        .await
        .status(415);
    send("application/json", "{").await.status(400);
    send(
        "application/merge-patch+json",
        r#"{"name":"a","email":"a@b.co"}"#,
    )
    .await
    .status(201);
    send("application/json", "").await.status(422);
    client
        .send(Method::POST, "/users", &[], vec![b' '; (1 << 20) + 1])
        .await
        .status(413);
    client
        .send(Method::PUT, "/users", &[], "")
        .await
        .status(405);
    client.get("/nope").await.status(404);
}

#[tokio::test]
async fn tells_missing_null_and_value_apart() {
    let client = Client::new(api());
    let run = async |body: Value| client.patch("/users", &body).await;
    assert_eq!(
        run(json!({})).await.status(200).json::<Value>(),
        json!({ "name": null, "nick": "missing" })
    );
    assert_eq!(
        run(json!({ "name": "a", "nick": null }))
            .await
            .json::<Value>(),
        json!({ "name": "a", "nick": "null" })
    );
    run(json!({ "name": null })).await.status(422);
}

#[tokio::test]
async fn binds_forms_and_uploads() {
    let client = Client::new(api());
    let body = "--x\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nReport\r\n\
                --x\r\nContent-Disposition: form-data; name=\"count\"\r\n\r\n3\r\n\
                --x\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a b;.txt\"\r\n\
                Content-Type: text/plain\r\n\r\nhello\r\n--x--\r\n";
    let kind = [("content-type", "multipart/form-data; boundary=x")];
    let response = client
        .send(Method::POST, "/upload", &kind, body)
        .await
        .status(200);
    assert_eq!(
        response.json::<Value>(),
        json!({ "title": "Report", "count": 3, "name": "a b;.txt", "type": "text/plain",
                "data": "hello" })
    );

    let urlencoded = [("content-type", "application/x-www-form-urlencoded")];
    client
        .send(Method::POST, "/upload", &urlencoded, "title=x")
        .await
        .status(415);
    let response = client
        .send(
            Method::POST,
            "/login",
            &urlencoded,
            "user=a+b&roles=x&roles=y",
        )
        .await
        .status(200);
    assert_eq!(
        response.json::<Value>(),
        json!({ "user": "a b", "roles": ["x", "y"] })
    );
    client
        .send(Method::POST, "/login", &urlencoded, "")
        .await
        .status(422);
    let large = body.replace("hello", &"x".repeat(1 << 20));
    client
        .send(Method::POST, "/upload", &kind, large)
        .await
        .status(413);
}

#[tokio::test]
async fn passes_bytes_through() {
    let client = Client::new(api());
    let kind = [("content-type", "image/png")];
    let response = client
        .send(Method::POST, "/blob", &kind, vec![0, 159, 146, 150])
        .await
        .status(200);
    assert_eq!(response.header("content-type"), Some("image/png"));
    assert_eq!(&response.body[..], [0, 159, 146, 150]);
}

#[tokio::test]
async fn paginates() {
    let client = Client::new(api());
    let first: Value = client.get("/users?limit=3").await.status(200).json();
    assert_eq!(first["items"], json!([1, 2, 3]));
    let cursor = first["next_cursor"].as_str().unwrap();
    let second: Value = client
        .get(&format!("/users?limit=3&cursor={cursor}"))
        .await
        .json();
    assert_eq!(second, json!({ "items": [4, 5] }));
    client.get("/users?cursor=%21").await.status(422);
}

#[tokio::test]
async fn hides_internal_errors() {
    let client = Client::new(api());
    for path in ["/broken", "/panic"] {
        let response = client.get(path).await.status(500);
        assert!(!response.text().contains("secret"), "{}", response.text());
    }
    client.get("/nothing").await.status(204);
}

#[tokio::test]
async fn streams_and_sends_events() {
    let client = Client::new(api());
    let response = client.get("/stream").await.status(200);
    assert_eq!(response.text(), "streamed");
    let response = client.get("/events").await.status(200);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    assert_eq!(
        response.text(),
        "event: tick\ndata: one\n\ndata: two\ndata: three\n\n"
    );
}

#[tokio::test]
async fn negotiates_formats_and_tags_responses() {
    let mut api = Api::new("Test", "1");
    api.etag = true;
    api.format("text/csv", |v| Ok(format!("n\n{v}\n").into_bytes()));
    api.decoder("application/x-lines", |b| {
        Ok(json!(
            String::from_utf8_lossy(b).lines().collect::<Vec<_>>()
        ))
    });
    api.get("/n", || async { Ok(5) });
    api.post("/lines", |Json(lines): Json<Vec<String>>| async move {
        Ok(lines.len())
    });
    let client = Client::new(api);

    let get = async |accept: &str, tag: &str| {
        let headers = [("accept", accept), ("if-none-match", tag)];
        client
            .send(Method::GET, "/n", &headers, Body::empty())
            .await
    };
    let json = get("*/*", "").await.status(200);
    assert_eq!(json.header("content-type"), Some("application/json"));
    assert_eq!(json.header("vary"), Some("Accept"));
    let csv = get("application/json;q=0.5, text/csv", "")
        .await
        .status(200);
    assert_eq!(csv.text(), "n\n5\n");
    let tag = json.header("etag").unwrap().to_owned();
    assert_ne!(csv.header("etag"), Some(tag.as_str()));
    get("application/json", &tag).await.status(304);
    get("image/png", "").await.status(406);

    let kind = [("content-type", "application/x-lines")];
    let response = client
        .send(Method::POST, "/lines", &kind, "a\nb")
        .await
        .status(200);
    assert_eq!(response.text(), "2");
}

#[tokio::test]
async fn enforces_security_schemes() {
    #[derive(Clone)]
    struct User(String);
    let mut api = Api::new("Test", "1");
    api.scheme(
        "bearer",
        Scheme::new(
            json!({ "type": "http", "scheme": "bearer" }),
            |mut parts: kiban_server::Parts, scopes: Vec<String>| async move {
                match bearer_token(&parts.headers) {
                    Some("admin") => {}
                    Some("user") if scopes.is_empty() => {}
                    Some("user") => return Err(Error::forbidden("needs admin")),
                    Some("down") => return Err(std::io::Error::other("database down").into()),
                    _ => return Err(Error::unauthorized("bad token")),
                }
                let token = bearer_token(&parts.headers).unwrap_or_default().to_owned();
                parts.extensions.insert(User(token));
                Ok(parts)
            },
        )
        .challenge("Bearer"),
    );
    let mut admin = api.group("/admin");
    admin.secured("bearer", &["admin"]).tag("admin");
    admin.get("/stats", |Extension(user): Extension<User>| async move {
        Ok(user.0)
    });
    let spec = api.spec();
    assert_eq!(
        spec["paths"]["/admin/stats"]["get"]["tags"],
        json!(["admin"])
    );
    assert!(spec["paths"]["/admin/stats"]["get"]["responses"]["401"].is_object());
    let client = Client::new(api);
    let get = async |token: &str| {
        let headers = [("authorization", token)];
        client
            .send(Method::GET, "/admin/stats", &headers, Body::empty())
            .await
    };
    assert_eq!(get("Bearer admin").await.status(200).text(), "\"admin\"");
    get("Bearer user").await.status(403);
    let denied = get("Bearer nobody").await.status(401);
    assert_eq!(denied.header("www-authenticate"), Some("Bearer"));
    assert!(
        !get("Bearer down")
            .await
            .status(401)
            .text()
            .contains("database")
    );
}

#[tokio::test]
async fn documents_the_routes() {
    let spec = api().spec();
    let read = &spec["paths"]["/users/{id}"]["get"];
    assert_eq!(read["operationId"], "get-users-by-id");
    assert_eq!(read["parameters"][0]["name"], "id");
    assert_eq!(read["parameters"][0]["required"], true);
    let create = &spec["paths"]["/users"]["post"];
    let body = &create["requestBody"]["content"]["application/json"]["schema"];
    assert_eq!(body["$ref"], "#/components/schemas/NewUser");
    assert!(create["responses"]["422"].is_object());
    assert!(create["responses"]["201"]["headers"]["location"].is_object());
    let schemas = spec["components"]["schemas"].as_object().unwrap();
    assert_eq!(schemas["NewUser"]["properties"]["name"]["maxLength"], 8);
    assert_eq!(
        schemas["NewUser"]["properties"]["name"]["description"],
        "Display name"
    );
    assert!(schemas.contains_key("ErrorModel"));
    assert!(!schemas.contains_key("Filter"), "only used as parameters");
    assert!(spec["paths"]["/nothing"]["get"]["responses"]["204"].is_object());
    let patch = &schemas["PatchBody"]["properties"];
    assert!(patch["name"].get("default").is_none(), "{patch}");
    assert!(patch["nick"].get("default").is_none(), "{patch}");
    let upload = &spec["paths"]["/upload"]["post"]["requestBody"]["content"];
    assert!(upload.get("application/x-www-form-urlencoded").is_none());

    let yaml = api().spec_yaml();
    assert!(
        yaml.starts_with("openapi: \"3.1.0\"\ninfo:\n  title: "),
        "{yaml}"
    );

    let client = Client::new(api());
    client.get("/openapi.json").await.status(200);
    client.get("/openapi.yaml").await.status(200);
    let page = client.get("/docs").await.status(200).text();
    assert!(
        page.contains("Test \\u003c/script>"),
        "the spec must not end its element"
    );

    let mut offline = api();
    offline.docs = Docs::Offline;
    let page = Client::new(offline).get("/docs").await.status(200).text();
    assert!(page.contains("Test &lt;/script&gt;") && page.contains("Create a user"));
}

#[tokio::test]
async fn runs_group_middleware_in_order() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mark = |name: &'static str, calls: &Arc<Mutex<Vec<&'static str>>>| {
        let calls = calls.clone();
        kiban_server::middleware::from_fn(move |request, next| {
            calls.lock().unwrap().push(name);
            next.run(request)
        })
    };
    let mut api = Api::new("Test", "1");
    let mut group = api.group("/a");
    group.layer(mark("outer", &calls));
    let mut inner = group.group("/b");
    inner.layer(mark("inner", &calls));
    inner.get("/c", || async { Ok(()) });
    api.layer(mark("global", &calls));
    Client::new(api).get("/a/b/c").await.status(204);
    assert_eq!(*calls.lock().unwrap(), ["global", "outer", "inner"]);
}

#[test]
#[should_panic(expected = "not registered")]
fn refuses_an_unknown_scheme() {
    let mut api = Api::new("Test", "1");
    api.get("/", || async { Ok(()) }).secured("typo", &[]);
    api.build();
}

#[test]
#[should_panic(expected = "is not in the path")]
fn refuses_a_path_parameter_the_path_lacks() {
    let mut api = Api::new("Test", "1");
    api.get(
        "/users",
        |Path(path): Path<IdPath>| async move { Ok(path.id) },
    );
    api.build();
}

#[test]
#[should_panic(expected = "needs one {name}")]
fn refuses_a_single_path_value_without_a_parameter() {
    let mut api = Api::new("Test", "1");
    api.get("/users", |Path(id): Path<u32>| async move { Ok(id) });
    api.build();
}

#[test]
#[should_panic(expected = "call api.state first")]
fn refuses_state_that_was_never_given() {
    let mut api = Api::new("Test", "1");
    api.get("/", |State(n): State<u32>| async move { Ok(n) });
    api.build();
}

#[test]
#[should_panic(expected = "two arguments read the body")]
fn refuses_two_bodies() {
    let mut api = Api::new("Test", "1");
    api.post("/", |_: File, _: Json<u32>| async { Ok(()) });
    api.build();
}

#[tokio::test]
async fn hands_over_state_and_optional_bodies() {
    let mut api = Api::new("Test", "1");
    api.get("/{a}/{b}", |Path(both): Path<Pair>, State(n): State<u32>| async move {
        Ok(json!([both.a, both.b, n]))
    });
    api.post("/note", |note: Option<Json<String>>| async move {
        Ok(note.map(|Json(text)| text))
    });
    api.post("/raw", |file: Option<File>| async move {
        Ok(file.map(|f| f.data.len()))
    });
    api.get("/user", |user: Extension<String>| async move { Ok(user.0) });
    api.get("/reply", || async {
        Ok(Reply::new("x").header(header::ETAG, "\"v1\""))
    });
    api.get("/{id}", |Path(id): Path<String>| async move { Ok(id) })
        .status(202)
        .error(404);
    // State and schemes may be given after the routes that use them.
    api.state(7_u32);
    let spec = api.spec();
    assert!(spec["paths"]["/{id}"]["get"]["responses"]["202"].is_object());
    assert_eq!(
        spec["paths"]["/note"]["post"]["requestBody"]["required"],
        false
    );
    let client = Client::new(api);
    assert_eq!(
        client.get("/1/x").await.status(200).json::<Value>(),
        json!([1, "x", 7])
    );
    assert_eq!(
        client.post("/note", &"hi").await.status(200).text(),
        "\"hi\""
    );
    assert_eq!(
        client.send(Method::POST, "/note", &[], "").await.text(),
        "null"
    );
    assert_eq!(
        client.send(Method::POST, "/raw", &[], "abc").await.text(),
        "3"
    );
    assert_eq!(
        client.send(Method::POST, "/raw", &[], "").await.text(),
        "null"
    );
    assert_eq!(client.get("/a%20b").await.status(202).text(), "\"a b\"");
    client.get("/user").await.status(500);
    assert_eq!(client.get("/reply").await.header("etag"), Some("\"v1\""));
}
