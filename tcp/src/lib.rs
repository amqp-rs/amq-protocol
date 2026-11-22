#![deny(missing_docs, missing_debug_implementations, unsafe_code)]
#![warn(unreachable_pub, unused_qualifications, unused_lifetimes)]
#![warn(
    clippy::must_use_candidate,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]
#![allow(clippy::result_large_err)]

//! TCP/TLS connection helpers for AMQP URIs.
//!
//! Provides [`AMQPUriTcpExt`], a trait that extends [`AMQPUri`] with a
//! [`connect`](AMQPUriTcpExt::connect) method that opens a
//! [`TcpStream`] — with or without TLS — according to
//! the URI scheme and the active TLS feature flags.
//!
//! Connecting to an `amqps://` URI returns an `Unsupported` error before
//! opening a socket when tcp-stream has no TLS backend for it: a blocking one
//! for [`connect`](AMQPUriTcpExt::connect), an async one for
//! [`connect_async`](AMQPUriTcpExt::connect_async). Cargo unifies features, so
//! backends that other crates enable on tcp-stream count too.
//!
//! # Feature flags
//!
//! ## Async runtimes (enable the runtimes your application uses)
//!
//! | Flag | Notes |
//! |------|-------|
//! | `tokio` *(default)* | Requires a running Tokio runtime |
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
//! | `hickory-dns` | Use hickory-dns for name resolution |

use amq_protocol_uri::{AMQPScheme, AMQPUri};
use async_rs::{Runtime, traits::*};
use cfg_if::cfg_if;
use std::io;
use tracing::trace;

/// Re-export TcpStream
pub use tcp_stream::{
    AsyncTcpStream, HandshakeError, HandshakeResult, Identity, MidHandshakeTlsStream,
    OwnedIdentity, OwnedTLSConfig, TLSConfig, TcpStream,
};

#[cfg(feature = "native-tls")]
pub use tcp_stream::NativeTlsConnector;

#[cfg(feature = "openssl")]
pub use tcp_stream::OpensslConnector;

#[cfg(feature = "rustls-common")]
pub use tcp_stream::{RustlsConnector, RustlsConnectorConfig};

/// Trait providing a method to connect to a TcpStream
pub trait AMQPUriTcpExt {
    /// connect to a TcpStream
    fn connect(&self) -> HandshakeResult
    where
        Self: Sized,
    {
        self.connect_with_config(TLSConfig::default())
    }

    /// connect to a TcpStream with the given configuration
    fn connect_with_config(&self, config: TLSConfig<'_, '_, '_>) -> HandshakeResult;

    /// connect to a TcpStream
    fn connect_async<RK: RuntimeKit + Send + Sync>(
        &self,
        runtime: &Runtime<RK>,
    ) -> impl Future<Output = io::Result<AsyncTcpStream<<RK as Reactor>::TcpStream>>>
    where
        Self: Sized,
    {
        self.connect_with_config_async(TLSConfig::default(), runtime)
    }

    /// connect to a TcpStream with the given configuration
    fn connect_with_config_async<RK: RuntimeKit + Send + Sync>(
        &self,
        config: TLSConfig<'_, '_, '_>,
        runtime: &Runtime<RK>,
    ) -> impl Future<Output = io::Result<AsyncTcpStream<<RK as Reactor>::TcpStream>>>
    where
        Self: Sized;
}

/// Refuse `amqps://` when the TLS upgrade has no backend and would return the
/// plain stream. `has_tls` is [`tcp_stream::HAS_TLS`] for the blocking upgrade
/// and [`tcp_stream::HAS_ASYNC_TLS`] for the async one: tcp-stream reports the
/// backends it was built with, including those other crates enable.
fn ensure_tls_backend(scheme: &AMQPScheme, has_tls: bool) -> io::Result<()> {
    if *scheme == AMQPScheme::AMQPS && !has_tls {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "AMQPS requires a TLS backend",
        ));
    }
    Ok(())
}

impl AMQPUriTcpExt for AMQPUri {
    fn connect_with_config(&self, config: TLSConfig<'_, '_, '_>) -> HandshakeResult {
        ensure_tls_backend(&self.scheme, tcp_stream::HAS_TLS)?;
        cfg_if! {
            if #[cfg(feature = "hickory-dns")] {
                let uri = async_rs::HickoryToSocketAddrs::new(self.authority.host.clone(), self.authority.port);
            } else {
                let uri = (self.authority.host.as_str(), self.authority.port);
            }
        }
        trace!(uri = ?uri, "Connecting.");
        let stream = if let Some(timeout) = self.query.connection_timeout() {
            TcpStream::connect_timeout(uri, timeout)
        } else {
            TcpStream::connect(uri)
        }?;
        let stream = match self.scheme {
            AMQPScheme::AMQP => stream,
            AMQPScheme::AMQPS => stream.into_tls(&self.authority.host, config)?,
        };
        stream.set_nonblocking(true)?;
        Ok(stream)
    }

    fn connect_with_config_async<RK: RuntimeKit + Send + Sync>(
        &self,
        config: TLSConfig<'_, '_, '_>,
        runtime: &Runtime<RK>,
    ) -> impl Future<Output = io::Result<AsyncTcpStream<<RK as Reactor>::TcpStream>>>
    where
        Self: Sized,
    {
        cfg_if! {
            if #[cfg(feature = "hickory-dns")] {
                let uri = async_rs::HickoryToSocketAddrs::new(self.authority.host.clone(), self.authority.port);
            } else {
                let uri = runtime.to_socket_addrs((self.authority.host.clone(), self.authority.port));
            }
        }
        async move {
            ensure_tls_backend(&self.scheme, tcp_stream::HAS_ASYNC_TLS)?;
            trace!(uri = ?uri, "Connecting.");
            let stream = AsyncTcpStream::connect(runtime, uri).await?;
            let stream = match self.scheme {
                AMQPScheme::AMQP => stream,
                AMQPScheme::AMQPS => stream.into_tls(&self.authority.host, config).await?,
            };
            Ok(stream)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amqps_requires_a_tls_backend() {
        for has_tls in [false, true] {
            assert!(ensure_tls_backend(&AMQPScheme::AMQP, has_tls).is_ok());
            assert_eq!(
                ensure_tls_backend(&AMQPScheme::AMQPS, has_tls).is_ok(),
                has_tls
            );
        }
    }

    #[test]
    fn blocking_connect_refuses_amqps_without_a_tls_backend() {
        // With a backend, this would open a connection
        if tcp_stream::HAS_TLS {
            return;
        }
        let uri: AMQPUri = "amqps://127.0.0.1:1/".parse().unwrap();
        assert!(matches!(
            uri.connect(),
            Err(HandshakeError::Failure(err)) if err.kind() == io::ErrorKind::Unsupported
        ));
    }

    #[test]
    fn zero_connection_timeout_means_no_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut uri: AMQPUri = format!("amqp://127.0.0.1:{port}/").parse().unwrap();
        uri.query.connection_timeout = Some(0);
        assert!(uri.connect().is_ok());
    }

    // Every TLS feature gives tcp-stream both backends. Checking the tests of
    // each feature alone evaluates this, vendored-openssl included, which
    // gets there through openssl.
    #[cfg(any(
        feature = "rustls-common",
        feature = "native-tls",
        feature = "openssl",
        feature = "vendored-openssl"
    ))]
    const _: () = assert!(tcp_stream::HAS_TLS && tcp_stream::HAS_ASYNC_TLS);
}
