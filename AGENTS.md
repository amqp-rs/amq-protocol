# AGENTS.md

This file provides guidance to coding agents working with code in this repository.

## Commands

```bash
# Build / check
cargo check --all --bins --examples --tests --all-features

# Test (the README's example runs as an amq-protocol doctest)
cargo test

# Lint
cargo clippy --all-features -- -W clippy::all

# Format check / apply
cargo fmt --all -- --check
cargo fmt --all

# Force-regenerate protocol.rs in Cargo's OUT_DIR from the AMQP spec
cargo build -p amq-protocol --features codegen

# Refresh the checked-in fallback after template or spec changes
./regen-code.sh
```

Minimum supported Rust version: **1.91.0** (edition 2024). The README states
it too.

## Workspace Structure

Five crates, one public API surface:

| Crate | Path | Role |
|---|---|---|
| `amq-protocol` | `protocol/` | Public API; re-exports `types`, `uri`, `tcp`; runs codegen |
| `amq-protocol-types` | `types/` | AMQP primitive types, serialization (cookie-factory), parsing (nom) |
| `amq-protocol-uri` | `uri/` | AMQP URI parsing |
| `amq-protocol-tcp` | `tcp/` | TCP/TLS async connection layer |
| `amq-protocol-codegen` | `codegen/` | Build-time code generator (library only, never a binary) |

`amq-protocol` is the entry point for consumers; the sub-crates are also published individually for fine-grained use.

## Code Generation Pipeline

Protocol code is generated at build time from the embedded RabbitMQ spec:

1. **Spec:** `codegen/specs/amqp-rabbitmq-0.9.1.json`
2. **Generator:** `codegen/src/specs.rs` loads and normalises the spec (`internal.rs` applies RabbitMQ-specific overrides)
3. **Template:** `protocol/templates/protocol.rs` (Handlebars)
4. **Build script:** `protocol/build.rs` writes the result to `OUT_DIR/protocol.rs`
5. **Fallback:** `protocol/src/generated.rs` is a pre-generated copy checked into the repo; it is used when the `codegen` feature is disabled

The protocol template emits the per-method facts of the spec data as `AMQPClass`
accessors: `is_synchronous`, `has_content`, `can_be_sent_by_client` and
`can_be_sent_by_server` from the `synchronous`, `content`, `c2s` and `s2c`
fields of codegen's `AMQPMethod`, and `is_channel0_only`, which the template
derives from the class being `connection`, as the spec data has no field for it.

Ids are generated as constants, so that a client names a method without a
literal: `CLASS_ID` in the module of each class and the `METHOD_ID` associated
constant of each method struct (`queue::CLASS_ID`, `queue::Declare::METHOD_ID`).
The template writes each id once, in its constant, which the rest of the
generated code names: the parsers, the serializers and the `AMQPClass`
accessors.

To update the checked-in fallback after changing the template or spec, run
`./regen-code.sh` and commit `protocol/src/generated.rs`. The `codegen` feature
regenerates Cargo's build output but does not refresh that fallback. The lint
workflow fails when the checked-in fallback differs from what `./regen-code.sh`
produces, and builds with the `codegen` feature and a custom codegen location.

## Feature Flags

`amq-protocol` and `amq-protocol-tcp` expose feature flags that select async runtime, TLS backend, and crypto provider:

- **Async runtime** (combinable; async connections use the runtime the caller passes): `tokio`, `smol`, `async-global-executor`. The main crate enables none by default; the standalone `tcp` crate defaults to `tokio`.
- **TLS backend** (the first one enabled in this order is used): `rustls` (default), `openssl` (`vendored-openssl` builds OpenSSL from source and enables `openssl`), `native-tls`. A cert store feature selects rustls as well.
- **rustls crypto provider** (at least one required): `rustls--aws_lc_rs` (default), `rustls--ring` (aliases: `rustls-aws-lc-rs` and `rustls-ring`, the names the next majors of `lapin` and `tcp-stream` use)
- **TLS cert store** (for rustls): `rustls-platform-verifier` (default, enabled transitively by `rustls`), `rustls-native-certs`, `rustls-webpki-roots-certs` (alias: `rustls-webpki-root-certs`, the name `lapin` and `tcp-stream` use)
- **DNS:** `hickory-dns`
- **Parser errors:** `verbose-errors`
- **Codegen:** `codegen` / `codegen-internal`

`amqps://` requires a TLS backend; without one, connection methods return an
error before opening a socket. They check tcp-stream's `HAS_TLS` (blocking) and
`HAS_ASYNC_TLS` (async), which also count backends other crates enable on it.
Field table and array parsing, serialization, JSON conversion and serde
deserialization reject nesting beyond 64 levels.
RabbitMQ permits application-defined field table keys beyond the AMQP
field-name grammar, so serialization must preserve any key a short string can
carry (at most 255 bytes, without NUL). Parsing must accept what RabbitMQ
relays unvalidated from other clients (NUL bytes in short strings; short
strings that are not UTF-8, decoded lossily and cut to 255 bytes as
`ShortString::truncated` does, since each U+FFFD takes three bytes; duplicate
table keys with the last value winning; unused property bits); serialization
rejects short strings containing NUL. Likewise, frame parsing returns frames
that break the channel rules so that the caller can answer with
`connection.close`, while frame serialization rejects them
(`AMQPFrame::validate` returns the broken rule as an `AMQPFrameError`, whose
`hard_error` is the reply code of the specification: 503 for a connection
method off channel 0, 504 for anything else than connection methods and
heartbeats on channel 0, 501 for a heartbeat off channel 0 and for a content
header of another class than basic; `is_valid` is `validate().is_ok()`). The
generated method structs derive `Default`; spec defaults are deferred to the
next breaking release.

When adding dependencies to `amq-protocol-tcp`, verify they work across all supported runtimes and TLS combinations.

## Key Design Patterns

- **Parsing** uses `nom` combinators; parsers live in `types/src/parsing.rs` and `protocol/src/frame/parsing.rs`.
- **Serialization** uses `cookie-factory`; generators live in `types/src/generation.rs` and `protocol/src/frame/generation.rs`.
- **Frame geometry** lives in `amq_protocol::frame`, so that clients do not re-derive the wire layout: `FRAME_HEADER_SIZE`, `FRAME_END_SIZE`, `FRAME_OVERHEAD` and `PROTOCOL_HEADER_SIZE`; `frame_len` gives a frame's total length from its first 7 bytes (`Err(Needed)` when they are not all there; a protocol header is known by its `AMQP` name) without parsing or allocating; `serialized_len` runs a serializer into the `Discard` writer to measure it (`AMQPFrame::serialized_len` for a frame); `method_struct_frame_len` measures the frame of a method struct from the serializer of that struct alone (`queue::gen_declare`), which writes the method id and the arguments, by adding `METHOD_FRAME_OVERHEAD`: `FRAME_OVERHEAD` and the class id. Both kinds of generated serializer have the same type, so only the name and the docs keep the serializer of a class (`queue::gen_queue`, `gen_class`), which writes the class id itself, away from it.
- **Tune negotiation**: `connection::Tune::negotiate`, written by hand in `protocol/src/protocol.rs`, turns the server's `connection.tune` and the client's wishes into the `connection.tune-ok` to send. The wishes are a `TuneOk` too (channel-max, frame-max, heartbeat; 0 for none), so that its fields name them: two of the three have the same type. Each value is the lower of the two limits, 0 being the absence of one. A frame-max wish is raised to `constants::FRAME_MIN_SIZE`, yet the answer never exceeds a non-zero server offer: a server offering less than `FRAME_MIN_SIZE` gets its own offer back. `FRAME_MIN_SIZE` comes from the RabbitMQ spec file, which says 8192 where AMQP 0-9-1 says 4096. A default cap on the frame size is the client's policy: it passes the cap as its wish.
- **URI parsing** (`uri/src/lib.rs`) follows the RabbitMQ URI spec, except that it accepts a virtual host holding an unescaped `/` as written. It reads the virtual host and whether credentials are present from the raw input, next to `url::Url`, which normalizes dot segments and refuses an empty host; it refuses URIs without `://` after the scheme, fragments, hosts containing NUL, an unescaped backslash after the host (where `url::Url` ends the port), and what `connection.open` or SASL PLAIN could not send. An error message must never hold credentials: of the input, it only quotes a well-formed scheme or SASL mechanism name (`is_scheme`, `is_mechanism_name`), since a malformed URI may have its userinfo in their place.
- **Short strings**: `ShortString::try_new` refuses a text over 255 bytes and `From` panics on one. `ShortString::truncated` cuts it at a char boundary instead, for texts meant to be read, such as a reply text. `check_sendable_short_string` returns the `GenError` that `gen_short_string` would fail with (`INVALID_LENGTH` over 255 bytes, `INVALID_VALUE` for NUL), and `is_sendable_short_string` whether there is one; `GenError: From<ShortStringError>` gives the former for a text refused at construction.
- **Credentials in `Debug` output** are replaced by `amq_protocol_types::Redacted`, which prints as `"[REDACTED]"`: in `AMQPUserInfo`, `Credentials` and the generated methods listed in codegen's `REDACTED_ARGUMENTS`. `LongString`'s own `Debug` shows its content, as text when it is valid UTF-8 and as a byte string literal otherwise, so a type that holds a credential in one has to redact it itself.
- **Authentication** (`protocol/src/auth.rs`) implements SASL mechanisms: `AMQPlain`, `Plain`, `External`, `Anonymous`, `RabbitCrDemo`. `Credentials::try_sasl_auth_string` fails with `CredentialsError` on NUL in SASL PLAIN credentials, which would shift the fields the server reads, and on AMQPLAIN credentials too long for their length prefixes; `sasl_auth_string` checks neither: it sends the former as they are and panics on the latter.
- AMQP type aliases (`ChannelId`, `DeliveryTag`, etc.) are defined in `types/src/types.rs` and re-exported through `amq-protocol`.
