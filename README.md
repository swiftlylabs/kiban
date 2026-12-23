# Kiban

The SwiftlyLabs application libraries for Rust.

| Crate | Purpose |
| ----- | ------- |
| [`kiban-types`](crates/types) | Data types. |
| [`kiban-logging`](crates/logging) | Logging with colored markup and background listeners. |
| [`kiban-cli`](crates/cli) | Command-line apps with typed flags, help and shell completion. |
| [`kiban-server`](crates/server) | HTTP servers with typed handlers, validation, OpenAPI and MCP. |

## ByteSize

```rust
use kiban_types::ByteSize;

let size: ByteSize = "1.5 GiB".parse()?;
assert_eq!(size, ByteSize(1_610_612_736));
assert_eq!(size.to_string(), "1536MiB");
assert_eq!(format!("{size:.2}"), "1.50GiB");
assert_eq!(format!("{size:#.2}"), "1.61GB");
```

- Units are `B`, `KB` to `EB` (powers of 1000) and `KiB` to `EiB` (powers of 1024). A number without a unit is bytes.
- Units ignore case, so `Mb` means megabytes, not megabits.
- A fraction of a byte is rounded down.
- `{}` writes the exact size, which parses back to the same value. `{:.N}` writes a rounded size in 1024-based units, `{:#.N}` in 1000-based units. `N` is capped at 18.
- The largest size is `u64::MAX` bytes, just under 16 EiB.
- The `serde` feature reads and writes sizes as strings.

## CBitVector

A fixed number of bits, like Source's `CBitVec`. Use `set`, `clear` and `get` for one bit, and `and`, `or`, `xor` and `not` to combine whole vectors in place. Both vectors must have the same length.

## Logging

A `Logger` sends messages from named channels to listeners on a background thread, so a slow listener does not hold up the caller. `Channel::info` and the other level methods take markup such as `[red]error[/]`. `Channel::log_fmt` prints its arguments as plain text, so use `escape` on any text that contains brackets before putting it into markup. `plain_listener` and `color_listener` write lines to any writer, and `Logger::flush` waits for the messages logged before the call and for what listeners log while handling them, but not for longer chains. What a listener logs keeps its order.

## CLI

An app is a tree of commands. Each command declares its flags as a struct, and its handler receives that struct, so a misspelled flag or a wrong type does not compile.

```rust
use std::process::ExitCode;

use kiban_cli::{App, Command, Flag, Invocation, choices, flags};

choices! {
    enum Format {
        Text = "text",
        Json = "json",
    }
}

flags! {
    struct Global {
        verbose: bool = Flag::switch().short('v').help("log more"),
    }
}

flags! {
    struct Migrate {
        steps: u32 = Flag::new(1).short('s').help("how many to apply"),
        format: Format = Flag::new(Format::Text).choices(Format::CHOICES).help("output format"),
    }
}

fn main() -> ExitCode {
    let migrate = Command::new("migrate")
        .summary("Apply migrations")
        .run(|inv: &mut Invocation<Global>, flags: Migrate| {
            let verbose = inv.global.verbose;
            writeln!(inv.stdout, "{} {} {verbose}", flags.steps, flags.format)?;
            Ok(())
        });
    App::new(Command::new("myapp").command(migrate))
        .version("1.0.0")
        .main()
}
```

| Need | Use |
| ---- | --- |
| A flag with a default | `Flag::new(value)` |
| A flag that must be given | `Flag::required()` |
| A flag that may be left out | `Flag::optional()` on an `Option<T>` field |
| An on/off flag | `Flag::switch()` |
| Short form, help, suggested values | `.short('s')`, `.help("...")`, `.complete(...)` |
| Fixed choices | a `choices!` enum with `.choices(Format::CHOICES)` |
| Positional arguments | `.args("<file>...", 1..)` and `inv.args`; by default none are allowed |
| Exit statuses | 0, 1 for an error, 2 for `Error::usage(...)` and bad command lines, or `Error::exit(3)` |

- Any type with `FromStr` can be a flag, for example `ByteSize`. A flag with a default also needs `Display`, which `PathBuf` does not have.
- The flag name is the field name with `_` written as `-`.
- Global flags are one struct for the whole app, the type parameter of `App`. Use `()` for none.
- Flags are written `--name value` or `--name=value`, with one dash or two. `--` ends the flags. A command's own flags come after its name. Short flags can be grouped, so `-vs3` is `-v -s 3`.
- The first Ctrl+C makes `inv.cancelled()` true, and the second ends the program. A long-running command has to check it.
- Every command has `--help`. An app with subcommands also has `help` and `completion <bash|zsh|fish|powershell>`.
- `inv.call` and `inv.output` run another command line of the same app. `App::run_with` takes your own input and output streams.
- The app logs to a `cli` channel of `app.logger()`: each command that runs (debug), usage errors (warning), exit statuses (info) and failures (error). Nothing is printed unless a listener is attached, for example `app.logger().listen(color_listener(io::stderr(), Verbosity::Brief), &[])`. Command output still goes to `inv.stdout`, not the logger.

## Server

An HTTP server with typed handlers, request validation and a generated OpenAPI 3.1 document, after [minato](https://github.com/swiftlylabs/minato) without gRPC and protobuf. It runs on `axum`, `hyper` and `tokio`.

```rust
use kiban_server::{Api, Path, Result};

async fn greet(Path(name): Path<String>) -> Result<String> {
    Ok(format!("Hello, {name}!"))
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut api = Api::new("My API", "1.0.0");
    api.get("/greet/{name}", greet);
    // Also serves /docs, /openapi.json and /openapi.yaml.
    api.run("127.0.0.1:8080").await
}
```

Add `tokio` (with `macros` and `rt-multi-thread`) next to `kiban-server`, and `serde` and `schemars` 1 for your own types.

### Handlers

A handler is an `async fn`. Its arguments say what it reads, and it returns `Result<T>`.

```rust
#[derive(Deserialize, JsonSchema)]
struct NewNote {
    #[schemars(length(min = 1, max = 64))]
    title: String,
}

async fn create_note(State(notes): State<Notes>, Json(new): Json<NewNote>) -> Result<Created<Note>> {
    let note = notes.add(new.title);
    let url = format!("/notes/{}", note.id);
    Ok(Created::new(note).at(url))
}

async fn get_note(State(notes): State<Notes>, Path(id): Path<u32>) -> Result<Note> {
    notes.find(id).ok_or_else(|| Error::not_found("no such note"))
}

api.state(Notes::default());
api.post("/notes", create_note).summary("Create a note");
api.get("/notes/{id}", get_note).summary("Read a note").error(404);
```

| Argument | What it is |
| -------- | ---------- |
| `Path<u32>`, `Path<MyStruct>` | The path parameter, or several of them by name |
| `Query<T>`, `Headers<T>`, `Cookies<T>` | A struct of them |
| `Json<T>`, `Option<Json<T>>` | The request body, required or not |
| `Form<T>` | An urlencoded or multipart form; `File` fields take uploads |
| `File`, `Option<File>` | The raw body |
| `State<T>` | A value given to `api.state(...)` |
| `Extension<T>` | A value added by middleware or a security scheme, such as the user |
| `Parts` | Method, URI, headers and extensions |

| Return | What is sent |
| ------ | ------------ |
| `Result<T>` | `T` as JSON; `()` is 204 |
| `Result<Created<T>>` | 201, with `Location` from `.at(url)` |
| `Result<Reply<T>>` | Your own `.status(...)` and `.header(...)` |
| `Result<File>`, `Result<Stream>`, `Result<Sse>` | Bytes, a stream, server-sent events |

A request that does not fit gets one 422 listing every problem. A mistake in a route, such as a `State` nobody gave or a path parameter that is not in the path, panics at startup.

### Validation, errors and formats

| Need | Use |
| ---- | --- |
| Validation rules | `#[schemars(...)]`: `length`, `range`, `email`, `url`, `regex`, `inner` |
| An optional field, or a default | `Option<T>`, or `#[serde(default)]` |
| Left out, but not `null` | `#[serde(default)] Optional<T>` |
| Left out, `null` or a value | `#[serde(default)] Nullable<T>` |
| Checks across fields | return `Error::invalid(vec![Detail::new("end", "END_TOO_EARLY", "Must be after start.")])` |
| Paging | `Query<Page>`, `paginate(...)`, `PageBody<T>` |

- After `get`, `post`, `put`, `patch` and `delete` come the route's settings: `.id`, `.summary`, `.description`, `.tag`, `.status`, `.error`, `.response`, `.max_body`, `.secured`, `.deprecated` and `.mcp`.
- Paths use `{name}`, and `{*name}` for the rest of a path.
- `api.format(...)` adds response formats picked by `Accept`, and `api.decoder(...)` request formats.
- `api.etag = true` answers 304 to clients that already have the response. A handler may set its own `ETag`.

### Errors

Every error response has this shape:

```json
{
  "code": 50035,
  "errors": {
    "activities": {
      "0": {
        "platform": {
          "_errors": [
            {
              "code": "BASE_TYPE_CHOICES",
              "message": "Value must be one of ('desktop', 'android', 'ios')."
            }
          ]
        }
      }
    }
  },
  "message": "Invalid Form Body"
}
```

- `errors` is nested like the input, and only there for field problems. Body and form fields, path and query parameters, headers and cookies are all named from the top. A problem with the whole body is in `errors._errors`.
- `code` is 50035 for an invalid request, 50109 for bad JSON and otherwise 0. Give your own with `.code(...)`: `Error::not_found("Unknown Note").code(10008)`.
- Without a message of your own it reads like `404: Not Found`.
- `?` on any other error gives an opaque 500 and logs it.
- MCP protocol errors keep the JSON-RPC shape.

### Groups, security and middleware

```rust
async fn check_token(token: String, scopes: Vec<String>) -> Result<User> {
    // Check the token, and that it grants the scopes. The handler takes `Extension<User>`.
}

api.scheme("bearer", Scheme::bearer(check_token));
let mut admin = api.group("/admin");
admin.secured("bearer", &["admin"]).tag("admin");
admin.layer(timeout(Duration::from_secs(5)));
admin.get("/stats", stats);
```

`api.layer(...)` wraps every request and `group.layer(...)` the routes registered after it. The first added runs first.

| Middleware | What it does |
| ---------- | ------------ |
| `request_id`, `request_log` | `X-Request-ID`, and one log line per request |
| `rate_limit` | A token bucket per client address |
| `idempotency` | Replays the answer to a repeated `Idempotency-Key`; bring your own `Store` |
| `concurrency_limit` | 503 when too many requests are being handled at once |
| `real_ip` | The client's address from `X-Forwarded-For`, believed only from proxies you trust |
| `allowed_hosts` | 421 for any other `Host`, against DNS rebinding |
| `cross_origin_protection` | 403 for writes a browser sends from another origin (CSRF) |
| `bearer`, `basic_auth` | A token, or a user and password, that your function checks |
| `timeout`, `secure_headers`, `trace` | As named |
| `Metrics::middleware` | Prometheus metrics, served with `metrics.service()` |
| `from_layer(CorsLayer::...)`, `from_layer(CompressionLayer::new())` | CORS, gzip and any other `tower` layer |
| `from_fn` | Your own |

Behind a proxy every client has the proxy's address. Add `real_ip` before `rate_limit` and `request_log`:

```rust
api.layer(real_ip(|proxy| proxy.is_loopback()));
api.layer(allowed_hosts(["api.example.com"]));
api.layer(rate_limit(RateLimit::new(20.0)));
```

### MCP, files, proxy, health

- `.mcp()` on a route makes it a [Model Context Protocol](https://modelcontextprotocol.io) tool at `/mcp`. A call runs through middleware, security and validation like the REST request. The endpoint itself is outside `api.layer`, so rate-limit it at the edge. `allowed_hosts` still covers the tool calls, which stops DNS rebinding from running them. `api.mcp_session_ttl` turns on sessions.
- `api.handle("/", web::static_files(Files::directory("dist")?, config))` serves a folder or embedded files, with an SPA fallback. Dotfiles and links that leave the folder are refused.
- `web::proxy("http://localhost:5173")` forwards requests and WebSockets.
- `web::live()` and `web::ready(...)` are health checks. Give `ready` `api.draining()` so that it fails as soon as a shutdown starts.

### Running and testing

`api.run` takes `host:port` or, on Unix, `unix:/path`, and stops on Ctrl+C or SIGTERM; `api.run_until` stops when your future resolves. Set `api.tls` for HTTPS with HTTP/2, and `shutdown_delay`, `shutdown_timeout`, `read_timeout`, `header_timeout` and `max_body_bytes` as needed. `api.build().serve(listener, shutdown)` serves your own listener, and code after it runs once the server stopped. `api.write_spec("openapi.yaml")` writes the spec without a server.

`testing::Client` calls an API in process:

```rust
let client = Client::new(api);
client.get("/users/99").await.status(404);
```

The docs page at `/docs` is minato's, built into the crate. Its source is in `crates/server/docs-ui` (React and Tailwind). To change it, run `npm ci` and then `npm run build` there, which writes the bundle to `crates/server/docsui`. Commit both. `api.docs` picks a plain page without JavaScript, or none.

## Development

```bash
cargo test --workspace --all-features
cargo bench --workspace
cargo run -p kiban-types --example demo --features serde
cargo run -p kiban-logging --example demo
cargo run -p kiban-cli --example demo
cargo run -p kiban-server --example demo
```

Add `-- abort` to the logging demo to see the `Abort` policy end the process.

Fuzzing needs a nightly toolchain and `cargo install cargo-fuzz`. On Windows, if a target does not start, add the Visual Studio folder that holds `clang_rt.asan_dynamic-x86_64.dll` to `PATH`. `kiban-types` has the targets `parse`, `format` and `cbit_vector`, `kiban-logging` has `markup`, `output` and `logger`, `kiban-cli` has `parse` and `completion`, and `kiban-server` has `request` and `mcp`:

```bash
cd crates/types
cargo +nightly fuzz run parse -- -dict=fuzz/units.dict
cargo +nightly fuzz run format
cargo +nightly fuzz run cbit_vector
cd ../logging
cargo +nightly fuzz run markup -- -dict=fuzz/markup.dict
cargo +nightly fuzz run output -- -dict=fuzz/markup.dict
cargo +nightly fuzz run logger
cd ../cli
cargo +nightly fuzz run parse -- -dict=fuzz/words.dict
cargo +nightly fuzz run completion -- -dict=fuzz/words.dict
cd ../server
cargo +nightly fuzz run request
cargo +nightly fuzz run mcp
```

## License

GPL-3.0. See [LICENSE](LICENSE).
