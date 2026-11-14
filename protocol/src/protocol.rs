use crate::types::{
    flags::*,
    generation::*,
    parsing::{traits::ParsableInput, *},
    *,
};
use nom::{
    Parser,
    combinator::{flat_map, map, map_opt},
    error::context,
};
use serde::{Deserialize, Serialize};
use std::{convert::TryFrom, error, fmt, io::Write};

#[cfg(feature = "codegen")]
include!(concat!(env!("OUT_DIR"), "/protocol.rs"));
#[cfg(not(feature = "codegen"))]
include!("generated.rs");

/// Type alias for AMQP BasicProperties
pub type BasicProperties = basic::AMQPProperties;

/// An AMQP Error
#[derive(Clone, Debug, PartialEq)]
pub struct AMQPError {
    kind: AMQPErrorKind,
    message: ShortString,
}

impl AMQPError {
    /// Create a new error
    #[must_use]
    pub fn new(kind: AMQPErrorKind, message: ShortString) -> Self {
        Self { kind, message }
    }

    /// Get the error corresponding to an id
    #[must_use]
    pub fn from_id(id: Identifier, message: ShortString) -> Option<Self> {
        AMQPErrorKind::from_id(id).map(|kind| Self { kind, message })
    }

    /// Get the kind of error
    #[must_use]
    pub fn kind(&self) -> &AMQPErrorKind {
        &self.kind
    }

    /// Get the id of the error
    #[must_use]
    pub fn get_id(&self) -> Identifier {
        self.kind.get_id()
    }

    /// Get the message of the error
    #[must_use]
    pub fn get_message(&self) -> &ShortString {
        &self.message
    }
}

impl TryFrom<channel::Close> for AMQPError {
    type Error = String;

    fn try_from(method: channel::Close) -> Result<Self, Self::Error> {
        Self::try_from(&method)
    }
}

/// The error a `channel.close` reports, leaving the method to the caller
///
/// Fails with a description of the method when its reply code is not that of
/// an error, as for a normal close (200).
impl TryFrom<&channel::Close> for AMQPError {
    type Error = String;

    fn try_from(method: &channel::Close) -> Result<Self, Self::Error> {
        Self::from_id(method.reply_code, method.reply_text.clone())
            .ok_or_else(|| format!("Couldn't convert method to error: {method:?}"))
    }
}

impl TryFrom<connection::Close> for AMQPError {
    type Error = String;

    fn try_from(method: connection::Close) -> Result<Self, Self::Error> {
        Self::try_from(&method)
    }
}

/// The error a `connection.close` reports, leaving the method to the caller
///
/// Fails with a description of the method when its reply code is not that of
/// an error, as for a normal close (200).
impl TryFrom<&connection::Close> for AMQPError {
    type Error = String;

    fn try_from(method: &connection::Close) -> Result<Self, Self::Error> {
        Self::from_id(method.reply_code, method.reply_text.clone())
            .ok_or_else(|| format!("Couldn't convert method to error: {method:?}"))
    }
}

impl fmt::Display for AMQPError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl error::Error for AMQPError {}

/// The kind of AMQP Error
#[derive(Clone, Debug, PartialEq)]
pub enum AMQPErrorKind {
    /// A soft AMQP error
    Soft(AMQPSoftError),
    /// A hard AMQP error
    Hard(AMQPHardError),
}

impl AMQPErrorKind {
    /// Get the id of the error
    #[must_use]
    pub fn get_id(&self) -> Identifier {
        match *self {
            AMQPErrorKind::Soft(ref s) => s.get_id(),
            AMQPErrorKind::Hard(ref h) => h.get_id(),
        }
    }

    /// Get the error kind corresponding to an id
    pub fn from_id(id: Identifier) -> Option<Self> {
        AMQPSoftError::from_id(id)
            .map(AMQPErrorKind::Soft)
            .or_else(|| AMQPHardError::from_id(id).map(AMQPErrorKind::Hard))
    }
}

impl fmt::Display for AMQPErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AMQPErrorKind::Soft(err) => write!(f, "AMQP soft error: {err}"),
            AMQPErrorKind::Hard(err) => write!(f, "AMQP hard error: {err}"),
        }
    }
}

impl From<AMQPSoftError> for AMQPErrorKind {
    fn from(error: AMQPSoftError) -> Self {
        Self::Soft(error)
    }
}

impl From<AMQPHardError> for AMQPErrorKind {
    fn from(error: AMQPHardError) -> Self {
        Self::Hard(error)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn method_metadata_follows_the_spec() {
        let publish = AMQPClass::Basic(basic::AMQPMethod::Publish(basic::Publish::default()));
        assert!(publish.has_content());
        assert!(!publish.is_synchronous());
        assert!(publish.can_be_sent_by_client());
        assert!(!publish.can_be_sent_by_server());
        assert!(!publish.is_channel0_only());

        let deliver = AMQPClass::Basic(basic::AMQPMethod::Deliver(basic::Deliver::default()));
        assert!(deliver.has_content());
        assert!(!deliver.can_be_sent_by_client());
        assert!(deliver.can_be_sent_by_server());

        let get = AMQPClass::Basic(basic::AMQPMethod::Get(basic::Get::default()));
        assert!(get.is_synchronous());
        assert!(!get.has_content());
        let get_ok = AMQPClass::Basic(basic::AMQPMethod::GetOk(basic::GetOk::default()));
        assert!(!get_ok.is_synchronous());
        assert!(get_ok.has_content());

        // Either peer may close a channel or the connection
        let close = AMQPClass::Channel(channel::AMQPMethod::Close(channel::Close::default()));
        assert!(close.is_synchronous());
        assert!(close.can_be_sent_by_client());
        assert!(close.can_be_sent_by_server());
        assert!(!close.is_channel0_only());
        let close =
            AMQPClass::Connection(connection::AMQPMethod::Close(connection::Close::default()));
        assert!(close.can_be_sent_by_client());
        assert!(close.can_be_sent_by_server());
        assert!(close.is_channel0_only());
    }

    #[test]
    fn method_ids_are_constants() {
        assert_eq!(queue::Declare::METHOD_ID, 10);
        assert_eq!(queue::DeclareOk::METHOD_ID, 11);
        assert_eq!(queue::Delete::METHOD_ID, 40);
        assert_eq!(basic::Publish::METHOD_ID, 40);
        assert_eq!(connection::Tune::METHOD_ID, 30);
        assert_eq!(
            queue::Declare::default().get_amqp_method_id(),
            queue::Declare::METHOD_ID
        );
        assert_eq!(
            connection::TuneOk::default().get_amqp_method_id(),
            connection::TuneOk::METHOD_ID
        );

        // They are the ids on the wire, after the class id
        let delete = AMQPClass::Queue(queue::AMQPMethod::Delete(queue::Delete::default()));
        let bytes = cookie_factory::gen_simple(gen_class(&delete), Vec::new()).unwrap();
        assert_eq!(bytes[..2], queue::CLASS_ID.to_be_bytes());
        assert_eq!(bytes[2..4], queue::Delete::METHOD_ID.to_be_bytes());
    }

    #[test]
    fn close_methods_convert_to_their_error_by_reference() {
        let close = channel::Close {
            reply_code: 404,
            reply_text: "NOT_FOUND - no queue 'missing'".into(),
            class_id: queue::CLASS_ID,
            method_id: queue::Declare::METHOD_ID,
        };
        let error = AMQPError::try_from(&close).unwrap();
        assert_eq!(error.kind(), &AMQPErrorKind::Soft(AMQPSoftError::NOTFOUND));
        assert_eq!(error.get_message(), &close.reply_text);
        assert_eq!(AMQPError::try_from(close.clone()), Ok(error));

        let close = connection::Close {
            reply_code: 320,
            reply_text: "CONNECTION_FORCED - broker forced connection closure".into(),
            class_id: 0,
            method_id: 0,
        };
        let error = AMQPError::try_from(&close).unwrap();
        assert_eq!(
            error.kind(),
            &AMQPErrorKind::Hard(AMQPHardError::CONNECTIONFORCED)
        );
        assert_eq!(error.get_message(), &close.reply_text);
        assert_eq!(AMQPError::try_from(close.clone()), Ok(error));

        // A normal close is not an error, by reference or by value
        let close = channel::Close {
            reply_code: constants::REPLY_SUCCESS,
            reply_text: "OK".into(),
            class_id: 0,
            method_id: 0,
        };
        let refusal = AMQPError::try_from(&close).unwrap_err();
        assert!(refusal.contains("reply_code: 200"), "{refusal}");
        assert_eq!(AMQPError::try_from(close.clone()), Err(refusal));
        let close = connection::Close {
            reply_code: constants::REPLY_SUCCESS,
            reply_text: "OK".into(),
            class_id: 0,
            method_id: 0,
        };
        let refusal = AMQPError::try_from(&close).unwrap_err();
        assert!(refusal.contains("reply_code: 200"), "{refusal}");
        assert_eq!(AMQPError::try_from(close.clone()), Err(refusal));
    }

    #[test]
    fn authentication_methods_redact_debug_output() {
        let secret = LongString::from("top-secret");
        // How the secret would print if it leaked
        let leaked = format!("{secret:?}");
        let redacted = |method: &dyn fmt::Debug, field: &str| {
            let debug = format!("{method:?}");
            assert!(!debug.contains(&leaked));
            assert!(!debug.contains("top-secret"));
            assert!(debug.contains(&format!("{field}: \"[REDACTED]\"")));
            debug
        };
        let start_ok = connection::StartOk {
            mechanism: "PLAIN".into(),
            response: secret.clone(),
            ..Default::default()
        };
        assert!(redacted(&start_ok, "response").contains("PLAIN"));
        let secure_ok = connection::SecureOk {
            response: secret.clone(),
        };
        redacted(&secure_ok, "response");
        let update_secret = connection::UpdateSecret {
            new_secret: secret,
            reason: "rotation".into(),
        };
        assert!(redacted(&update_secret, "new_secret").contains("rotation"));
    }

    #[test]
    fn test_description() {
        assert_eq!(
            format!(
                "{} - {}.{}.{}",
                metadata::NAME,
                metadata::MAJOR_VERSION,
                metadata::MINOR_VERSION,
                metadata::REVISION
            ),
            "AMQP - 0.9.1"
        );
    }
}
