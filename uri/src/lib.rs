#![deny(missing_docs, missing_debug_implementations, unsafe_code)]
#![warn(unreachable_pub, unused_qualifications, unused_lifetimes)]
#![warn(
    clippy::must_use_candidate,
    clippy::unwrap_in_result,
    clippy::panic_in_result_fn
)]

//! AMQP 0-9-1 URI parsing and construction.
//!
//! Parses `amqp://` and `amqps://` URIs into an [`AMQPUri`] struct and
//! provides `Display` / `FromStr` implementations for round-tripping.
//!
//! Parsing follows the RabbitMQ URI spec, except that a virtual host holding an
//! unescaped `/` is accepted as written (`amqp://host/a/b` selects `a/b`). The
//! virtual host is read verbatim, explicitly empty credentials are kept, and an
//! authority without a host gets the default one. URIs that cannot be used are
//! refused: those without `://` after the scheme, fragments, virtual hosts over
//! 255 bytes or containing NUL, hosts containing NUL, an unescaped backslash
//! after the host, where Url would end the port, and credentials containing NUL
//! with SASL PLAIN, the default mechanism. A zero `connection_timeout` means no
//! timeout.
//!
//! The message of a parse failure never holds the credentials: of the input,
//! it only quotes a scheme or a SASL mechanism name, and only when they are
//! well-formed.

use amq_protocol_types::{ChannelId, FrameSize, Heartbeat, Redacted, is_sendable_short_string};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use url::{Host, Url};

use std::{fmt, net::Ipv6Addr, num::ParseIntError, str::FromStr, time::Duration};

/// An AMQP Uri
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AMQPUri {
    /// The scheme used by the AMQP connection
    pub scheme: AMQPScheme,
    /// The connection information
    pub authority: AMQPAuthority,
    /// The target vhost
    pub vhost: String,
    /// The optional query string to pass parameters to the server
    pub query: AMQPQueryString,
}

/// The scheme used by the AMQP connection
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AMQPScheme {
    /// Plain AMQP
    #[default]
    AMQP,
    /// Encrypted AMQP over TLS
    AMQPS,
}

impl FromStr for AMQPScheme {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "amqp" => Ok(AMQPScheme::AMQP),
            "amqps" => Ok(AMQPScheme::AMQPS),
            s if is_scheme(s) => Err(format!("Invalid AMQP scheme: {s}")),
            _ => Err("Invalid AMQP scheme".to_string()),
        }
    }
}

/// Whether `s` is a scheme as RFC 3986 writes one, which leaves no room for
/// the credentials of a malformed URI
fn is_scheme(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

impl fmt::Display for AMQPScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AMQPScheme::AMQP => "amqp",
            AMQPScheme::AMQPS => "amqps",
        })
    }
}

/// The connection information
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AMQPAuthority {
    /// The credentials used to connect to the server
    pub userinfo: AMQPUserInfo,
    /// The server's host
    pub host: String,
    /// The port the server listens on
    pub port: u16,
}

/// The credentials used to connect to the server
#[derive(Clone, PartialEq, Eq)]
pub struct AMQPUserInfo {
    /// The username
    pub username: String,
    /// The password
    pub password: String,
}

impl fmt::Debug for AMQPUserInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AMQPUserInfo")
            .field("username", &self.username)
            .field("password", &Redacted)
            .finish()
    }
}

/// The optional query string to pass parameters to the server
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AMQPQueryString {
    /// The maximum size of an AMQP Frame
    pub frame_max: Option<FrameSize>,
    /// The maximum number of open channels
    pub channel_max: Option<ChannelId>,
    /// The maximum time between two heartbeats
    pub heartbeat: Option<Heartbeat>,
    /// The maximum time to wait (in milliseconds) for the connection to succeed;
    /// zero means no timeout: parsing turns it into `None`, `Display` leaves it
    /// out and [AMQPQueryString::connection_timeout] also applies it
    pub connection_timeout: Option<u64>,
    /// The SASL mechanism used for authentication
    pub auth_mechanism: Option<SASLMechanism>,
    // Fields available in Erlang implementation for SSL settings:
    // cacertfile, certfile, keyfile, verify, fail_if_no_peer_cert, password,
    // server_name_indication, depth
}

impl AMQPQueryString {
    /// The connection timeout to apply, if any: a zero `connection_timeout`
    /// means no timeout
    #[must_use]
    pub fn connection_timeout(&self) -> Option<Duration> {
        self.connection_timeout
            .filter(|&timeout| timeout != 0)
            .map(Duration::from_millis)
    }
}

/// The SASL mechanisms supported by RabbitMQ
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SASLMechanism {
    /// This is a legacy mechanism kept for backward compatibility
    AMQPlain,
    /// Anonymous authentication if supported by the RabbitMQ server
    Anonymous,
    /// Delegate all authentication to the transport instead of the RabbitMQ server
    External,
    /// Default plain login, this should be supported everywhere
    #[default]
    Plain,
    /// A demo of RabbitMQ SecureOk mechanism, offers the same level of security as Plain
    RabbitCrDemo,
}

impl SASLMechanism {
    /// Get the name of the SASL mechanism as str
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            SASLMechanism::AMQPlain => "AMQPLAIN",
            SASLMechanism::Anonymous => "ANONYMOUS",
            SASLMechanism::External => "EXTERNAL",
            SASLMechanism::Plain => "PLAIN",
            SASLMechanism::RabbitCrDemo => "RABBIT-CR-DEMO",
        }
    }
}

impl fmt::Display for SASLMechanism {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for SASLMechanism {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "amqplain" => Ok(SASLMechanism::AMQPlain),
            "anonymous" => Ok(SASLMechanism::Anonymous),
            "external" => Ok(SASLMechanism::External),
            "plain" => Ok(SASLMechanism::Plain),
            "rabbit-cr-demo" => Ok(SASLMechanism::RabbitCrDemo),
            s if is_mechanism_name(s) => Err(format!("Invalid SASL mechanism: {s}")),
            _ => Err("Invalid SASL mechanism".to_string()),
        }
    }
}

/// Whether `s` is a SASL mechanism name as RFC 4422 writes one, in any case,
/// which leaves no room for the credentials of a malformed URI
fn is_mechanism_name(s: &str) -> bool {
    (1..=20).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn percent_decode(s: &str) -> Result<String, String> {
    percent_encoding::percent_decode(s.as_bytes())
        .decode_utf8()
        .map(|s| s.to_string())
        .map_err(|e| e.to_string())
}

/// Every host character outside RFC 3986's unreserved set, so that Display
/// never writes one that ends or splits the host or that Url refuses in one
const HOST_ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

impl Default for AMQPUri {
    fn default() -> Self {
        AMQPUri {
            scheme: Default::default(),
            authority: Default::default(),
            vhost: "/".to_string(),
            query: Default::default(),
        }
    }
}

fn int_queryparam<T: FromStr<Err = ParseIntError>>(
    url: &Url,
    param: &str,
) -> Result<Option<T>, String> {
    url.query_pairs()
        .find(|(key, _)| key == param)
        .map_or(Ok(None), |(_, ref value)| value.parse::<T>().map(Some))
        .map_err(|e: ParseIntError| e.to_string())
}

impl FromStr for AMQPUri {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // The input may hold credentials, so do not echo it
        let no_separator = || "AMQP URI must include :// after its scheme".to_string();
        // Url normalizes dot segments, including percent-encoded ones. The AMQP
        // virtual host is opaque, so read it from the input, after the same
        // cleanup Url applies: surrounding C0 controls and spaces are trimmed,
        // tabs and newlines are dropped.
        let input = s
            .trim_matches(|c: char| c <= ' ')
            .replace(['\t', '\n', '\r'], "");
        let Some((raw_scheme, after_scheme)) = input.split_once("://") else {
            // Let Url explain what is wrong when it can
            Url::parse(&input).map_err(|e| e.to_string())?;
            return Err(no_separator());
        };
        let authority_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let (authority, rest) = after_scheme.split_at(authority_end);
        let default = AMQPUri::default();
        // The RabbitMQ URI spec gives an authority without a host the default
        // one, which Url refuses next to userinfo or a port
        let (userinfo_part, host_port) =
            authority.split_at(authority.rfind('@').map_or(0, |at| at + 1));
        // Url ends the port at a backslash, even for amqp, so the virtual
        // host would not start where Url's path does
        if host_port.contains('\\') {
            return Err("AMQP host and port must not contain a backslash".to_string());
        }
        let url = if host_port.is_empty() || host_port.starts_with(':') {
            Url::parse(&format!(
                "{raw_scheme}://{userinfo_part}{}{host_port}{rest}",
                default.authority.host
            ))
        } else {
            Url::parse(&input)
        }
        .map_err(|e| e.to_string())?;
        if !raw_scheme.eq_ignore_ascii_case(url.scheme()) {
            return Err(no_separator());
        }
        if url.fragment().is_some() {
            return Err("AMQP URI fragments are not supported".to_string());
        }
        let path = rest.split_once(['?', '#']).map_or(rest, |(path, _)| path);
        let raw_vhost = path.strip_prefix('/');
        let scheme = url.scheme().parse::<AMQPScheme>()?;
        let userinfo = userinfo_part.strip_suffix('@');
        let username = if userinfo.is_some() {
            percent_decode(url.username())?
        } else {
            default.authority.userinfo.username
        };
        let password = if userinfo.is_some_and(|userinfo| userinfo.contains(':')) {
            percent_decode(url.password().unwrap_or(""))?
        } else {
            default.authority.userinfo.password
        };
        let host = match url.host() {
            // amqp is not a special scheme, so IPv4 literals come as domains
            Some(Host::Domain(domain)) => percent_decode(domain)?,
            Some(Host::Ipv4(addr)) => addr.to_string(),
            Some(Host::Ipv6(addr)) => addr.to_string(),
            None => default.authority.host,
        };
        if host.contains('\0') {
            return Err("AMQP host must not contain NUL".to_string());
        }
        let port = url.port().unwrap_or_else(|| scheme.default_port());
        let vhost = raw_vhost.map_or(Ok(default.vhost), percent_decode)?;
        // connection.open sends the virtual host as a short string
        if !is_sendable_short_string(&vhost) {
            return Err("AMQP virtual host must be at most 255 bytes, without NUL".to_string());
        }
        let frame_max = int_queryparam(&url, "frame_max")?;
        let channel_max = int_queryparam(&url, "channel_max")?;
        let heartbeat = int_queryparam(&url, "heartbeat")?;
        let connection_timeout =
            int_queryparam(&url, "connection_timeout")?.filter(|&timeout: &u64| timeout != 0);
        let auth_mechanism = url
            .query_pairs()
            .find(|(key, _)| key == "auth_mechanism")
            .map_or(Ok(None), |(_, ref value)| value.parse().map(Some))?;
        // SASL PLAIN, the default mechanism, separates its fields with NUL
        if auth_mechanism.unwrap_or_default() == SASLMechanism::Plain
            && (username.contains('\0') || password.contains('\0'))
        {
            return Err("SASL PLAIN credentials must not contain NUL".to_string());
        }

        Ok(AMQPUri {
            scheme,
            authority: AMQPAuthority {
                userinfo: AMQPUserInfo { username, password },
                host,
                port,
            },
            vhost,
            query: AMQPQueryString {
                frame_max,
                channel_max,
                heartbeat,
                connection_timeout,
                auth_mechanism,
            },
        })
    }
}

impl fmt::Display for AMQPUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}://{}:{}@",
            self.scheme,
            utf8_percent_encode(&self.authority.userinfo.username, NON_ALPHANUMERIC),
            utf8_percent_encode(&self.authority.userinfo.password, NON_ALPHANUMERIC),
        )?;
        if self.authority.host.parse::<Ipv6Addr>().is_ok() {
            write!(f, "[{}]", self.authority.host)?;
        } else {
            write!(
                f,
                "{}",
                utf8_percent_encode(&self.authority.host, HOST_ESCAPED)
            )?;
        }
        write!(
            f,
            ":{}/{}",
            self.authority.port,
            utf8_percent_encode(&self.vhost, NON_ALPHANUMERIC)
        )?;
        let mut sep = '?';
        if let Some(v) = self.query.frame_max {
            write!(f, "{sep}frame_max={v}")?;
            sep = '&';
        }
        if let Some(v) = self.query.channel_max {
            write!(f, "{sep}channel_max={v}")?;
            sep = '&';
        }
        if let Some(v) = self.query.heartbeat {
            write!(f, "{sep}heartbeat={v}")?;
            sep = '&';
        }
        if let Some(timeout) = self.query.connection_timeout() {
            write!(f, "{sep}connection_timeout={}", timeout.as_millis())?;
            sep = '&';
        }
        if let Some(v) = self.query.auth_mechanism {
            write!(f, "{sep}auth_mechanism={v}")?;
        }
        Ok(())
    }
}

impl AMQPScheme {
    /// The default port for this scheme
    #[must_use]
    pub fn default_port(&self) -> u16 {
        match *self {
            AMQPScheme::AMQP => 5672,
            AMQPScheme::AMQPS => 5671,
        }
    }
}

impl Default for AMQPAuthority {
    fn default() -> Self {
        AMQPAuthority {
            userinfo: Default::default(),
            host: "localhost".to_string(),
            port: AMQPScheme::default().default_port(),
        }
    }
}

impl Default for AMQPUserInfo {
    fn default() -> Self {
        AMQPUserInfo {
            username: "guest".to_string(),
            password: "guest".to_string(),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn ipv6_hosts_round_trip() {
        let uri: AMQPUri = "amqp://[::1]/%2E%2E".parse().unwrap();
        assert_eq!(uri.authority.host, "::1");
        assert_eq!(uri.vhost, "..");
        assert_eq!(uri.to_string().parse::<AMQPUri>(), Ok(uri));
    }

    #[test]
    fn explicit_empty_credentials() {
        let uri: AMQPUri = "amqp://:@localhost/".parse().unwrap();
        assert_eq!(uri.authority.userinfo.username, "");
        assert_eq!(uri.authority.userinfo.password, "");
        let uri: AMQPUri = "amqp://user:@localhost/".parse().unwrap();
        assert_eq!(uri.authority.userinfo.username, "user");
        assert_eq!(uri.authority.userinfo.password, "");
    }

    #[test]
    fn zero_connection_timeout_means_none() {
        let uri: AMQPUri = "amqp://localhost/?connection_timeout=0".parse().unwrap();
        assert_eq!(uri.query.connection_timeout, None);
        let query = AMQPQueryString {
            connection_timeout: Some(0),
            ..AMQPQueryString::default()
        };
        assert_eq!(query.connection_timeout(), None);
        let uri = AMQPUri {
            query,
            ..AMQPUri::default()
        };
        assert_eq!(uri.to_string(), AMQPUri::default().to_string());
        let uri: AMQPUri = "amqp://localhost/?connection_timeout=50".parse().unwrap();
        assert_eq!(
            uri.query.connection_timeout(),
            Some(Duration::from_millis(50))
        );
    }

    #[test]
    fn unsendable_uris_are_refused() {
        for uri in [
            "amqp://localhost/v%00h",
            "amqp://h%00st/",
            "amqp://ad%00min:secret@localhost/",
            "amqp://admin:se%00cret@localhost/",
        ] {
            assert!(uri.parse::<AMQPUri>().is_err(), "{uri}");
        }
        assert!(
            "amqp://admin:se%00cret@localhost/?auth_mechanism=amqplain"
                .parse::<AMQPUri>()
                .is_ok()
        );
        let long = format!("amqp://localhost/{}", "a".repeat(256));
        assert!(long.parse::<AMQPUri>().is_err());
        let ok = format!("amqp://localhost/{}", "a".repeat(255));
        assert!(ok.parse::<AMQPUri>().is_ok());
    }

    #[test]
    fn hosts_with_delimiters_round_trip() {
        let with_host = |host: &str| AMQPUri {
            authority: AMQPAuthority {
                host: host.to_string(),
                ..AMQPAuthority::default()
            },
            ..AMQPUri::default()
        };
        for host in [
            "local/host",
            "a@b",
            "fe80::1%eth0",
            "with:colon",
            "a<b>c",
            "a^b|c",
            "a!$&'()*+,;=b",
            "a\"b`c{d}e f",
        ] {
            let uri = with_host(host);
            assert_eq!(uri.to_string().parse::<AMQPUri>(), Ok(uri));
        }
        let uri = with_host("rabbit_1.example-host.com");
        assert!(uri.to_string().contains("@rabbit_1.example-host.com:"));
        let uri: AMQPUri = "amqp://local%2Fhost/".parse().unwrap();
        assert_eq!(uri.authority.host, "local/host");
        assert_eq!(uri.to_string().parse::<AMQPUri>(), Ok(uri));
    }

    #[test]
    fn authorities_without_a_host_use_the_default_one() {
        let uri: AMQPUri = "amqp://user@".parse().unwrap();
        assert_eq!(uri.authority.host, "localhost");
        assert_eq!(uri.authority.userinfo.username, "user");
        assert_eq!(uri.authority.userinfo.password, "guest");
        let uri: AMQPUri = "amqp://user:pass@".parse().unwrap();
        assert_eq!(uri.authority.userinfo.password, "pass");
        let uri: AMQPUri = "amqp://:10000".parse().unwrap();
        assert_eq!(uri.authority.host, "localhost");
        assert_eq!(uri.authority.port, 10000);
        let uri: AMQPUri = "amqp:///vhost".parse().unwrap();
        assert_eq!(uri.authority.host, "localhost");
        assert_eq!(uri.vhost, "vhost");
        assert_eq!("amqp://".parse::<AMQPUri>(), Ok(AMQPUri::default()));
        for uri in ["amqp://user@#x", "amqp://:10000#x"] {
            assert_eq!(
                uri.parse::<AMQPUri>(),
                Err("AMQP URI fragments are not supported".to_string()),
                "{uri}"
            );
        }
    }

    #[test]
    fn errors_do_not_echo_credentials() {
        for uri in [
            "amqp:guest:s3cret@localhost/",
            // What precedes :// is not a scheme
            "guest:s3cret@localhost://vhost",
            "amqp:guest:s3cret@localhost://vhost",
            "s3cret@localhost://vhost",
            // Each failure past the userinfo
            "amqp://guest:s3cret@local host/",
            "amqp://guest:s3cret@localhost:port/",
            "amqp://guest:s3cret@localhost:5672\\vhost",
            "amqp://guest:s3cret@localhost/#fragment",
            "http://guest:s3cret@localhost/",
            "amqp://guest:s3cret%FF@localhost/",
            "amqp://guest:s3cret@local%FFhost/",
            "amqp://guest:s3cret@local%00host/",
            "amqp://guest:s3cret@localhost/v%FFhost",
            "amqp://guest:s3cret@localhost/v%00host",
            "amqp://guest:s3cret@localhost/?heartbeat=often",
            "amqp://guest:s3cret@localhost/?auth_mechanism=none",
            "amqp://guest:s3cret%00@localhost/",
            // What stands for the SASL mechanism is not a name
            "amqp://?auth_mechanism=guest:s3cret@localhost",
            "amqp://localhost/?auth_mechanism=s3cret%40localhost",
        ] {
            let err = uri.parse::<AMQPUri>().unwrap_err();
            assert!(!err.contains("s3cret"), "{uri}: {err}");
        }
        for scheme in ["guest:s3cret@localhost", "s3cret@localhost", "9p", ""] {
            assert_eq!(
                scheme.parse::<AMQPScheme>(),
                Err("Invalid AMQP scheme".to_string()),
                "{scheme}"
            );
        }
        for mechanism in ["guest:s3cret@localhost", "a-name-over-20-characters", ""] {
            assert_eq!(
                mechanism.parse::<SASLMechanism>(),
                Err("Invalid SASL mechanism".to_string()),
                "{mechanism}"
            );
        }
    }

    #[test]
    fn errors_name_a_well_formed_scheme_or_mechanism() {
        assert_eq!(
            "AMQP+ssl".parse::<AMQPScheme>(),
            Err("Invalid AMQP scheme: AMQP+ssl".to_string())
        );
        assert_eq!(
            "AMQP+ssl://localhost/".parse::<AMQPUri>(),
            Err("Invalid AMQP scheme: amqp+ssl".to_string())
        );
        assert_eq!(
            "SCRAM-SHA-256".parse::<SASLMechanism>(),
            Err("Invalid SASL mechanism: scram-sha-256".to_string())
        );
        assert_eq!(
            "amqp://localhost/?auth_mechanism=SCRAM-SHA-256".parse::<AMQPUri>(),
            Err("Invalid SASL mechanism: scram-sha-256".to_string())
        );
        assert_eq!(
            "amqp://localhost/?auth_mechanism=".parse::<AMQPUri>(),
            Err("Invalid SASL mechanism".to_string())
        );
    }

    #[test]
    fn whitespace_and_extra_slashes_in_paths() {
        let uri: AMQPUri = " amqp://localhost/v\th\n".parse().unwrap();
        assert_eq!(uri.vhost, "vh");
        let uri: AMQPUri = "amqp://localhost/%2f\n".parse().unwrap();
        assert_eq!(uri.vhost, "/");
        let uri: AMQPUri = "amqp://guest:guest@localhost:5672//".parse().unwrap();
        assert_eq!(uri.vhost, "/");
        let uri: AMQPUri = "amqp://localhost/a/b".parse().unwrap();
        assert_eq!(uri.vhost, "a/b");
    }

    #[test]
    fn debug_hides_password() {
        let uri: AMQPUri = "amqp://user:top-secret@localhost/".parse().unwrap();
        assert!(!format!("{uri:?}").contains("top-secret"));
    }

    #[test]
    fn backslashes_after_the_host_are_refused() {
        // Url would end the port there and read the rest as the path
        for uri in [
            "amqp://host:5672\\vhost",
            "amqp://host:5672\\x/prod",
            "amqp://host:\\vhost",
            "amqp://:5672\\vhost",
        ] {
            assert!(uri.parse::<AMQPUri>().is_err(), "{uri}");
        }
        // Credentials may hold one
        let uri: AMQPUri = "amqp://us\\er@host/".parse().unwrap();
        assert_eq!(uri.authority.userinfo.username, "us\\er");
    }

    #[test]
    fn opaque_vhosts_round_trip() {
        let uri: AMQPUri = "amqp://localhost/%2E%2E".parse().unwrap();
        assert_eq!(uri.vhost, "..");
        for vhost in [".", "..", "/"] {
            let uri = AMQPUri {
                vhost: vhost.to_string(),
                ..AMQPUri::default()
            };
            assert_eq!(uri.to_string().parse::<AMQPUri>(), Ok(uri));
        }
    }

    #[test]
    fn invalid_paths() {
        for uri in [
            "amqp:/orders",
            "amqp:/orders://elsewhere",
            "amqp://localhost/?heartbeat=10#fragment",
        ] {
            assert!(uri.parse::<AMQPUri>().is_err(), "{uri}");
        }
    }

    #[test]
    fn test_parse_amqp_no_path() {
        let uri = "amqp://localhost".parse();
        assert_eq!(uri, Ok(AMQPUri::default()));
    }

    #[test]
    fn test_parse_amqp() {
        let uri = "amqp://localhost/%2f".parse();
        assert_eq!(uri, Ok(AMQPUri::default()));
    }

    #[test]
    fn test_parse_amqps() {
        let uri = "amqps://localhost/".parse();
        assert_eq!(
            uri,
            Ok(AMQPUri {
                scheme: AMQPScheme::AMQPS,
                authority: AMQPAuthority {
                    port: 5671,
                    ..Default::default()
                },
                vhost: "".to_string(),
                ..Default::default()
            })
        );
    }

    #[test]
    fn test_parse_amqps_with_creds() {
        let uri = "amqps://user:pass@hostname/v?foo=bar".parse();
        assert_eq!(
            uri,
            Ok(AMQPUri {
                scheme: AMQPScheme::AMQPS,
                authority: AMQPAuthority {
                    userinfo: AMQPUserInfo {
                        username: "user".to_string(),
                        password: "pass".to_string(),
                    },
                    host: "hostname".to_string(),
                    port: 5671,
                },
                vhost: "v".to_string(),
                ..Default::default()
            })
        );
    }

    #[test]
    fn test_parse_amqps_with_creds_percent() {
        let uri = "amqp://user%61:%61pass@ho%61st:10000/v%2fhost".parse();
        assert_eq!(
            uri,
            Ok(AMQPUri {
                scheme: AMQPScheme::AMQP,
                authority: AMQPAuthority {
                    userinfo: AMQPUserInfo {
                        username: "usera".to_string(),
                        password: "apass".to_string(),
                    },
                    host: "hoast".to_string(),
                    port: 10000,
                },
                vhost: "v/host".to_string(),
                ..Default::default()
            })
        );
    }

    #[test]
    fn test_parse_with_heartbeat_frame_max() {
        let uri = "amqp://localhost/%2f?heartbeat=42&frame_max=64&connection_timeout=30000".parse();
        assert_eq!(
            uri,
            Ok(AMQPUri {
                query: AMQPQueryString {
                    frame_max: Some(64),
                    heartbeat: Some(42),
                    connection_timeout: Some(30000),
                    ..Default::default()
                },
                ..Default::default()
            })
        );
    }

    #[test]
    fn test_url_with_no_base() {
        let uri: Result<AMQPUri, String> = "foo".parse();
        assert_eq!(uri, Err("relative URL without a base".to_string()));
    }

    #[test]
    fn test_invalid_url() {
        let uri: Result<AMQPUri, String> = "foo:bar".parse();
        assert_eq!(
            uri,
            Err("AMQP URI must include :// after its scheme".to_string())
        );
    }

    #[test]
    fn test_invalid_scheme() {
        let uri: Result<AMQPUri, String> = "http://localhost/".parse();
        assert_eq!(uri, Err("Invalid AMQP scheme: http".to_string()));
    }
}
