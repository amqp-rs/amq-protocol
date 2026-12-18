<div align="center">

[![API Docs](https://docs.rs/amq-protocol/badge.svg)](https://docs.rs/amq-protocol)
[![Build status](https://github.com/amqp-rs/amq-protocol/actions/workflows/build-and-test.yml/badge.svg)](https://github.com/amqp-rs/amq-protocol/actions/workflows/build-and-test.yml)
[![Downloads](https://img.shields.io/crates/d/amq-protocol.svg)](https://crates.io/crates/amq-protocol)
[![Dependency Status](https://deps.rs/repo/github/amqp-rs/amq-protocol/status.svg)](https://deps.rs/repo/github/amqp-rs/amq-protocol)
[![LICENSE](https://img.shields.io/crates/l/amq-protocol)](LICENSE)

**AMQP 0-9-1 protocol codec and TCP/TLS connection layer for Rust.**

</div>

This workspace provides the low-level AMQP 0-9-1 building blocks used by
[lapin](https://docs.rs/lapin). It is split into focused sub-crates that can
also be used independently.

The minimum supported Rust version is 1.91.

## Crates in this workspace

| Crate | docs.rs | Purpose |
|-------|---------|---------|
| [`amq-protocol`](protocol/) | [![docs](https://docs.rs/amq-protocol/badge.svg)](https://docs.rs/amq-protocol) | Main entry point; re-exports all sub-crates |
| [`amq-protocol-types`](types/) | [![docs](https://docs.rs/amq-protocol-types/badge.svg)](https://docs.rs/amq-protocol-types) | AMQP scalar and compound types, wire-format codec |
| [`amq-protocol-uri`](uri/) | [![docs](https://docs.rs/amq-protocol-uri/badge.svg)](https://docs.rs/amq-protocol-uri) | `amqp://` / `amqps://` URI parsing |
| [`amq-protocol-tcp`](tcp/) | [![docs](https://docs.rs/amq-protocol-tcp/badge.svg)](https://docs.rs/amq-protocol-tcp) | TCP/TLS connection from an `AMQPUri` |
| [`amq-protocol-codegen`](codegen/) | [![docs](https://docs.rs/amq-protocol-codegen/badge.svg)](https://docs.rs/amq-protocol-codegen) | Build-time code generation from the RabbitMQ spec |

Most users should depend on `amq-protocol` directly — it re-exports everything
and wires up the sub-crates. Depend on a sub-crate only when you need a strict
subset of the functionality.

## Feature flags

### Async runtimes (enable the runtimes your application uses)

The main `amq-protocol` crate does not enable a runtime by default. The
standalone `amq-protocol-tcp` crate defaults to `tokio`.

| Flag | Notes |
|------|-------|
| `tokio` | Requires a running Tokio runtime |
| `smol` | Uses the smol executor |
| `async-global-executor` | Uses async-global-executor |

Runtime features can be combined. Async connection methods use the runtime
supplied by the caller; features do not choose it implicitly.

### TLS backend (the first one enabled is used; `rustls` is the default)

| Flag | Notes |
|------|-------|
| `rustls` *(default)* | TLS via rustls |
| `openssl` | TLS via OpenSSL |
| `vendored-openssl` | `openssl`, with OpenSSL built from source |
| `native-tls` | TLS via the platform's native library |

An `amqps://` URI is upgraded with the first backend of this table that is
enabled; the certificate store features below select rustls as well.
Without a TLS backend, connecting to an `amqps://` URI fails before a socket
is opened. A backend that another crate enables on `tcp-stream` counts too.

### Rustls certificate store (only when `rustls` is active)

| Flag | Notes |
|------|-------|
| `rustls-platform-verifier` *(default)* | Uses the platform trust store |
| `rustls-native-certs` | Loads native root certificates |
| `rustls-webpki-roots-certs` | Uses the webpki bundled root set |
| `rustls-webpki-root-certs` | Alias of `rustls-webpki-roots-certs`: the name `lapin` and `tcp-stream` use |

### Rustls crypto provider (at least one must be enabled)

| Flag | Notes |
|------|-------|
| `rustls--aws_lc_rs` *(default)* | Uses aws-lc-rs |
| `rustls--ring` | Uses ring (more portable) |
| `rustls-aws-lc-rs` | Alias of `rustls--aws_lc_rs`: the name the next majors of `lapin` and `tcp-stream` use |
| `rustls-ring` | Alias of `rustls--ring`: the name the next majors of `lapin` and `tcp-stream` use |

### Miscellaneous

| Flag | Notes |
|------|-------|
| `codegen` | Force protocol code regeneration at build time |
| `verbose-errors` | More detailed AMQP parser error messages |
| `hickory-dns` | Use hickory-dns for name resolution |

## Example

Parse connection parameters from a URI, then write a frame and read it back:

```rust
use amq_protocol::{
    frame::{AMQPFrame, WriteContext, gen_frame, parse_frame},
    protocol::{AMQPClass, basic},
    uri::AMQPUri,
};

fn main() {
    // Connection parameters, as the RabbitMQ URI spec lays them out
    let uri: AMQPUri = "amqps://user:secret@rabbit.example.com/production?heartbeat=30"
        .parse()
        .unwrap();
    assert_eq!(uri.authority.port, 5671);
    assert_eq!(uri.vhost, "production");
    assert_eq!(uri.query.heartbeat, Some(30));

    // A basic.qos method frame for channel 1, serialized and parsed back
    let qos = basic::Qos {
        prefetch_count: 10,
        global: false,
    };
    let frame = AMQPFrame::Method(1, AMQPClass::Basic(basic::AMQPMethod::Qos(qos)));
    let (bytes, _) = gen_frame(&frame)(WriteContext::from(Vec::new()))
        .unwrap()
        .into_inner();
    let (rest, parsed) = parse_frame(bytes.as_slice()).unwrap();
    assert!(rest.is_empty());
    assert_eq!(parsed, frame);
}
```

## Codec and URI behaviour

Field tables and arrays are limited to 64 levels of nesting when parsing,
serializing, converting from JSON or deserializing with serde, to keep
untrusted data from exhausting the call stack. Formats with their own recursion
limit may stop earlier: serde_json, for instance, counts two levels per nested
field table or array. Field table keys may use RabbitMQ's application-defined
names. RabbitMQ relays field values from other clients unchecked, so parsing
tolerates short strings containing NUL bytes and field tables with duplicate
keys, keeping the last value; serialization rejects short strings containing
NUL. Short strings that are not valid UTF-8, such as a header table key, a
routing key or a message id, are decoded lossily, with U+FFFD in place of the
invalid bytes, as the RabbitMQ Java and .NET clients do, rather than failing
the frame; such a string does not come back as the same bytes when it is sent
again. In the same way, `parse_frame` hands frames breaking the channel rules to
the caller, which can then report the violation, while `gen_frame` refuses to
write them: `AMQPFrame::validate` names the broken rule, and its error gives
the reply code that AMQP 0-9-1 assigns to it.

A short string holds at most 255 bytes. `ShortString::truncated` builds one
from a longer text by cutting it at a char boundary, for texts meant to be
read, such as a reply text. `check_sendable_short_string` tells whether a
short string can be sent, with the error serializing it would give: too long,
which is also what a `ShortStringError` converts into, or containing NUL.

The `frame` module carries the frame geometry a client needs to respect the
negotiated maximum frame size: `FRAME_OVERHEAD` (the 7-byte header and the end
octet), `frame_len` to learn the length of an incoming frame from its first 7
bytes, and `AMQPFrame::serialized_len` (or `serialized_len` for any
serializer) to measure without allocating. `method_struct_frame_len` gives
the length of the frame of a method struct from the serializer of that struct
alone, such as `queue::gen_declare`: `METHOD_FRAME_OVERHEAD` counts the class
id that precedes the method along with the frame's own bytes. The serializer
of a class, such as `queue::gen_queue`, writes the class id itself and is not
one to pass there.

`connection::Tune::negotiate` answers the server's `connection.tune`: given
what the client wishes for the maximum number of channels, the maximum frame
size and the heartbeat, as a `connection::TuneOk` whose fields name them, it
returns the `connection.tune-ok` to send. For each value, 0 is the absence of
a limit and the answer is the lower of the limits there are. A frame size
wished below `FRAME_MIN_SIZE` is raised to it, but the answer never exceeds
what the server offers: a server offering less gets its offer back.
`FRAME_MIN_SIZE` is 8192, the value of RabbitMQ's specification file, where
AMQP 0-9-1 says 4096. A client that only wants to bound the frames it accepts
passes that bound as its wish.

`AMQPUri` implements the RabbitMQ URI spec with one leniency: an unescaped `/`
in the virtual host is kept, so `amqp://host/a/b` connects to the `a/b` virtual
host. The virtual host is read verbatim (`..` stays `..`), explicit empty
credentials stay empty, and an authority with credentials or a port but no
host, such as `amqp://user@` or `amqp://:10000`, gets the default host. IPv6
literal hosts are supported. It refuses URIs it could not use: those without
`://` after the scheme, or with a fragment, a virtual host over 255 bytes or
containing NUL, a host containing NUL, a host or port followed by an unescaped
backslash, or NUL in the credentials under SASL PLAIN, the default mechanism,
which separates its fields with NUL. A zero `connection_timeout` means no
timeout. The message of a refused URI never holds its credentials: of the
input, it only quotes the scheme or the SASL mechanism, when they are
well-formed.

`auth::Credentials` can be built from any username and password, so
`Credentials::try_sasl_auth_string` applies the same rule when it encodes them
for SASL PLAIN: it fails on a NUL, where `sasl_auth_string` encodes it as it
is.
