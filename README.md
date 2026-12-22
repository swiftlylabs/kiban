# Kiban

The SwiftlyLabs application libraries for Rust.

| Crate | Purpose |
| ----- | ------- |
| [`kiban-types`](crates/types) | Data types. |
| [`kiban-logging`](crates/logging) | Logging with colored markup and background listeners. |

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

## Development

```bash
cargo test --workspace --all-features
cargo bench --workspace
cargo run -p kiban-types --example demo --features serde
cargo run -p kiban-logging --example demo
```

Add `-- abort` to the logging demo to see the `Abort` policy end the process.

Fuzzing needs a nightly toolchain and `cargo install cargo-fuzz`. On Windows, if a target does not start, add the Visual Studio folder that holds `clang_rt.asan_dynamic-x86_64.dll` to `PATH`. `kiban-types` has the targets `parse`, `format` and `cbit_vector`, and `kiban-logging` has `markup`, `output` and `logger`:

```bash
cd crates/types
cargo +nightly fuzz run parse -- -dict=fuzz/units.dict
cargo +nightly fuzz run format
cargo +nightly fuzz run cbit_vector
cd ../logging
cargo +nightly fuzz run markup -- -dict=fuzz/markup.dict
cargo +nightly fuzz run output -- -dict=fuzz/markup.dict
cargo +nightly fuzz run logger
```

## License

GPL-3.0. See [LICENSE](LICENSE).
