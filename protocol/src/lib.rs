#![deny(missing_docs, missing_debug_implementations, unsafe_code)]
#![warn(unreachable_pub, unused_qualifications, unused_lifetimes)]
#![warn(
    clippy::must_use_candidate,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

//! AMQP 0-9-1 protocol codec for Rust.
//!
//! This crate is the main entry point for the `amq-protocol` workspace. It
//! re-exports the [`tcp`], [`types`], and [`uri`] sub-crates and provides the
//! code-generated [`protocol`] module (produced from the RabbitMQ spec), plus
//! [`auth`] helpers and [`frame`] serialisation/deserialisation utilities.
//!
//! [`frame::parse_frame`] returns frames that break the channel rules, so that
//! the caller can answer them with `connection.close`, and
//! [`frame::gen_frame`] refuses to write them;
//! [`frame::AMQPFrame::validate`] tells which rule a frame breaks, and the
//! reply code the specification assigns to it.
//!
//! The [`frame`] module also knows the geometry of frames:
//! [`frame::FRAME_OVERHEAD`], [`frame::frame_len`] for the length of an
//! incoming frame from its first bytes, and
//! [`frame::AMQPFrame::serialized_len`] to measure a frame without a buffer.
//! [`frame::method_struct_frame_len`] measures the frame of a method struct
//! from the serializer of that struct, which [`frame::METHOD_FRAME_OVERHEAD`]
//! bytes surround.
//!
//! [`protocol::AMQPClass`] tells what the specification says of a method
//! beyond its arguments: whether it is a synchronous request, whether content
//! follows it, which peer may send it and whether it belongs to channel 0.
//! The ids are constants: `CLASS_ID` in the module of each class, such as
//! [`protocol::queue::CLASS_ID`], and `METHOD_ID` on each method, such as
//! [`protocol::queue::Declare::METHOD_ID`].
//!
//! [`protocol::connection::Tune::negotiate`] is the rule that answers
//! `connection.tune`: it gives the [`protocol::connection::TuneOk`] to send
//! from the one that holds what the client wishes, and never more than the
//! server offers.
//!
//! # Feature flags
//!
//! ## Async runtimes (enable the runtimes your application uses)
//!
//! No runtime is enabled by default.
//!
//! | Flag | Notes |
//! |------|-------|
//! | `tokio` | Requires a running Tokio runtime |
//! | `smol` | Uses the smol executor |
//! | `async-global-executor` | Uses async-global-executor |
//!
//! Runtime features can be combined. Async connection methods use the runtime
//! supplied by the caller; features do not choose it implicitly.
//!
//! ## TLS backend (the first one enabled is used; `rustls` is the default)
//!
//! | Flag | Notes |
//! |------|-------|
//! | `rustls` *(default)* | TLS via rustls |
//! | `openssl` | TLS via OpenSSL |
//! | `vendored-openssl` | `openssl`, with OpenSSL built from source |
//! | `native-tls` | TLS via the platform's native library |
//!
//! An `amqps://` URI is upgraded with the first backend of this table that is
//! enabled; the certificate store features below select rustls as well.
//!
//! ## Rustls certificate store (only when `rustls` is active)
//!
//! | Flag | Notes |
//! |------|-------|
//! | `rustls-platform-verifier` *(default)* | Uses the platform trust store |
//! | `rustls-native-certs` | Loads native root certificates |
//! | `rustls-webpki-roots-certs` | Uses the webpki bundled root set |
//! | `rustls-webpki-root-certs` | Alias of `rustls-webpki-roots-certs`: the name `lapin` and `tcp-stream` use |
//!
//! ## Rustls crypto provider (at least one must be enabled)
//!
//! | Flag | Notes |
//! |------|-------|
//! | `rustls--aws_lc_rs` *(default)* | Uses aws-lc-rs |
//! | `rustls--ring` | Uses ring (more portable) |
//! | `rustls-aws-lc-rs` | Alias of `rustls--aws_lc_rs`: the name the next majors of `lapin` and `tcp-stream` use |
//! | `rustls-ring` | Alias of `rustls--ring`: the name the next majors of `lapin` and `tcp-stream` use |
//!
//! ## Miscellaneous
//!
//! | Flag | Notes |
//! |------|-------|
//! | `codegen` | Force protocol code regeneration at build time |
//! | `verbose-errors` | More detailed AMQP parser error messages |
//! | `hickory-dns` | Use hickory-dns for name resolution |

/// TCP/TLS connection helpers (re-export of `amq-protocol-tcp`).
pub use amq_protocol_tcp as tcp;
/// AMQP type system and wire-format codec (re-export of `amq-protocol-types`).
pub use amq_protocol_types as types;
/// AMQP URI parsing (re-export of `amq-protocol-uri`).
pub use amq_protocol_uri as uri;

/// SASL authentication helpers for AMQP connections.
pub mod auth;
/// AMQP frame serialisation and deserialisation.
pub mod frame;
/// Code-generated AMQP 0-9-1 method and property types derived from the RabbitMQ spec.
pub mod protocol;

// Runs the README's example as a doctest
#[cfg(all(doctest, readme))]
#[doc = include_str!(env!("AMQ_PROTOCOL_README"))]
struct ReadmeDoctests;
