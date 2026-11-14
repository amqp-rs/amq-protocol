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

impl connection::Tune {
    /// The `connection.tune-ok` that answers this `connection.tune`, from
    /// what the client wishes for each of the three values, 0 standing for
    /// no wish
    ///
    /// The wishes are a [TuneOk](connection::TuneOk) too, the one the client
    /// would send if the server offered no limit, so that each of them is
    /// named where it is given: the maximum number of channels and the
    /// heartbeat have the same type.
    ///
    /// ```
    /// use amq_protocol::protocol::connection::{Tune, TuneOk};
    ///
    /// let tune = Tune {
    ///     channel_max: 2047,
    ///     frame_max: 131_072,
    ///     heartbeat: 60,
    /// };
    /// let answer = tune.negotiate(&TuneOk {
    ///     channel_max: 0,
    ///     frame_max: 1_048_576,
    ///     heartbeat: 10,
    /// });
    /// assert_eq!(answer.channel_max, 2047);
    /// assert_eq!(answer.frame_max, 131_072);
    /// assert_eq!(answer.heartbeat, 10);
    /// ```
    ///
    /// The same rule gives each value. The server's offer and the client's
    /// wish are two limits, 0 is the absence of one, and the answer is the
    /// lower of the limits there are:
    ///
    /// | Server offers | Client wishes | Answer |
    /// |---------------|---------------|--------|
    /// | 0 | 0 | 0 |
    /// | 0 | `n` | `n` |
    /// | `n` | 0 | `n` |
    /// | `n` | `m` | the smaller of `n` and `m` |
    ///
    /// So an answer of 0 takes both peers: no limit on the number of
    /// channels beyond what a [ChannelId] holds, no limit on the size of a
    /// frame, no heartbeat. A client that wants no heartbeat whatever the
    /// server offers sets the field of the returned method to 0 itself.
    ///
    /// # Frame size
    ///
    /// A peer must accept frames of [FRAME_MIN_SIZE](constants::FRAME_MIN_SIZE)
    /// bytes, so a wish below that is raised to it. The answer never exceeds
    /// what the server offers, though: a server offering less than
    /// `FRAME_MIN_SIZE` gets its own offer back, as answering more would
    /// break the negotiation. A caller that counts on frames of
    /// `FRAME_MIN_SIZE` bytes fitting has to check the answer, and may
    /// rather close the connection.
    ///
    /// `FRAME_MIN_SIZE` is 8192, as in the RabbitMQ specification file this
    /// crate is generated from: RabbitMQ 4.1 and later refuse a client that
    /// asks for less. AMQP 0-9-1 itself says 4096, so a server following it
    /// may offer from 4096 to 8191, which is then the answer.
    ///
    /// A wish is a cap. A client that has no frame size to ask for, but does
    /// not take frames of any size either, passes the largest size it
    /// accepts as its wish: with 0, the answer to a server that has no limit
    /// is 0, and frames may then be as large as a [FrameSize] can tell.
    #[must_use]
    pub fn negotiate(&self, wishes: &connection::TuneOk) -> connection::TuneOk {
        let frame_max = match wishes.frame_max {
            0 => 0,
            wish => wish.max(constants::FRAME_MIN_SIZE),
        };
        connection::TuneOk {
            channel_max: lower_limit(self.channel_max, wishes.channel_max),
            frame_max: lower_limit(self.frame_max, frame_max),
            heartbeat: lower_limit(self.heartbeat, wishes.heartbeat),
        }
    }
}

/// The lower of two limits, 0 being the absence of one
fn lower_limit<T: Copy + Default + Ord>(server: T, client: T) -> T {
    let none = T::default();
    if server == none {
        client
    } else if client == none {
        server
    } else {
        server.min(client)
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

    fn tune(
        channel_max: ChannelId,
        frame_max: FrameSize,
        heartbeat: Heartbeat,
    ) -> connection::Tune {
        connection::Tune {
            channel_max,
            frame_max,
            heartbeat,
        }
    }

    #[test]
    fn tune_negotiates_the_lower_channel_max() {
        let channel_max = |server, client| {
            let wishes = connection::TuneOk {
                channel_max: client,
                ..Default::default()
            };
            tune(server, 0, 0).negotiate(&wishes).channel_max
        };
        assert_eq!(channel_max(0, 0), 0);
        assert_eq!(channel_max(0, 10), 10);
        assert_eq!(channel_max(2047, 0), 2047);
        assert_eq!(channel_max(2047, 10), 10);
        assert_eq!(channel_max(10, 2047), 10);
        assert_eq!(channel_max(10, 10), 10);
        assert_eq!(channel_max(ChannelId::MAX, 1), 1);
    }

    #[test]
    fn tune_negotiates_the_lower_heartbeat() {
        let heartbeat = |server, client| {
            let wishes = connection::TuneOk {
                heartbeat: client,
                ..Default::default()
            };
            tune(0, 0, server).negotiate(&wishes).heartbeat
        };
        assert_eq!(heartbeat(0, 0), 0);
        assert_eq!(heartbeat(0, 30), 30);
        assert_eq!(heartbeat(60, 0), 60);
        assert_eq!(heartbeat(60, 30), 30);
        assert_eq!(heartbeat(30, 60), 30);
        assert_eq!(heartbeat(60, 60), 60);
    }

    #[test]
    fn tune_negotiates_the_lower_frame_max() {
        const MIN: FrameSize = constants::FRAME_MIN_SIZE;
        const CAP: FrameSize = 16 * 1024 * 1024;
        assert_eq!(MIN, 8192);
        let frame_max = |server, client| {
            let wishes = connection::TuneOk {
                frame_max: client,
                ..Default::default()
            };
            tune(0, server, 0).negotiate(&wishes).frame_max
        };

        // A server without a limit takes the client's wish, raised to the
        // minimum frame size
        assert_eq!(frame_max(0, 0), 0);
        assert_eq!(frame_max(0, CAP), CAP);
        assert_eq!(frame_max(0, MIN), MIN);
        assert_eq!(frame_max(0, MIN + 1), MIN + 1);
        assert_eq!(frame_max(0, 4096), MIN);
        assert_eq!(frame_max(0, 1), MIN);

        // A client without a wish takes the server's offer
        assert_eq!(frame_max(131_072, 0), 131_072);
        assert_eq!(frame_max(FrameSize::MAX, 0), FrameSize::MAX);

        // Otherwise, the smaller of the two
        assert_eq!(frame_max(131_072, 65_536), 65_536);
        assert_eq!(frame_max(131_072, CAP), 131_072);
        assert_eq!(frame_max(FrameSize::MAX, CAP), CAP);
        assert_eq!(frame_max(MIN, CAP), MIN);
        assert_eq!(frame_max(MIN, MIN), MIN);
        // A wish below the minimum is one for the minimum
        assert_eq!(frame_max(131_072, 100), MIN);
        assert_eq!(frame_max(MIN, 100), MIN);

        // A server offering less than the minimum of this crate, be it the
        // minimum of AMQP 0-9-1 or less, gets its offer back, whatever the
        // client wishes
        for server in [1, 100, 4095, 4096, 4097, 6000, MIN - 1] {
            for client in [0, 1, 100, 4096, server, MIN - 1, MIN, MIN + 1, CAP] {
                assert_eq!(frame_max(server, client), server, "{server} and {client}");
            }
        }
    }

    #[test]
    fn tune_never_answers_above_the_offer_of_the_server() {
        const MIN: FrameSize = constants::FRAME_MIN_SIZE;
        let sizes = [
            0,
            1,
            4095,
            4096,
            MIN - 1,
            MIN,
            MIN + 1,
            131_072,
            FrameSize::MAX,
        ];
        let counts = [0, 1, 30, 2047, ChannelId::MAX];
        for server_size in sizes {
            for client_size in sizes {
                let answer = tune(0, server_size, 0).negotiate(&connection::TuneOk {
                    frame_max: client_size,
                    ..Default::default()
                });
                let frame_max = answer.frame_max;
                let context = format!("{server_size} and {client_size} give {frame_max}");
                // No limit only when neither peer has one
                assert_eq!(
                    frame_max == 0,
                    server_size == 0 && client_size == 0,
                    "{context}"
                );
                if server_size != 0 {
                    assert!(frame_max <= server_size, "{context}");
                }
                // Below the minimum only when the server offers so
                if frame_max != 0 && frame_max < MIN {
                    assert_eq!(frame_max, server_size, "{context}");
                }
                // Above the wish only to reach the minimum
                if client_size != 0 && frame_max > client_size {
                    assert!(frame_max <= MIN, "{context}");
                }
            }
        }
        for server in counts {
            for client in counts {
                let answer = tune(server, 0, server).negotiate(&connection::TuneOk {
                    channel_max: client,
                    frame_max: 0,
                    heartbeat: client,
                });
                for value in [answer.channel_max, answer.heartbeat] {
                    let context = format!("{server} and {client} give {value}");
                    assert_eq!(value == 0, server == 0 && client == 0, "{context}");
                    if server != 0 {
                        assert!(value <= server, "{context}");
                    }
                    if client != 0 {
                        assert!(value <= client, "{context}");
                    }
                }
            }
        }
    }

    #[test]
    fn tune_negotiates_each_value_on_its_own() {
        assert_eq!(
            tune(2047, 131_072, 60).negotiate(&connection::TuneOk {
                channel_max: 0,
                frame_max: 16 * 1024 * 1024,
                heartbeat: 10,
            }),
            connection::TuneOk {
                channel_max: 2047,
                frame_max: 131_072,
                heartbeat: 10,
            }
        );
        assert_eq!(
            tune(0, 0, 0).negotiate(&connection::TuneOk {
                channel_max: 100,
                frame_max: 65_536,
                heartbeat: 0,
            }),
            connection::TuneOk {
                channel_max: 100,
                frame_max: 65_536,
                heartbeat: 0,
            }
        );
        assert_eq!(
            tune(0, 0, 0).negotiate(&connection::TuneOk::default()),
            connection::TuneOk::default()
        );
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
