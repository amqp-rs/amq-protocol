use crate::{
    frame::{GenError, gen_frame, parsing::traits::ParsableInput, serialized_len},
    protocol::*,
    types::*,
};
use std::fmt;

/// The size of what precedes a frame's payload: its type, its channel and the
/// size of the payload
pub const FRAME_HEADER_SIZE: usize = 7;
/// The size of the frame end octet, which follows a frame's payload
pub const FRAME_END_SIZE: usize = 1;
/// What a frame adds to the size of its payload: its header and its end octet
pub const FRAME_OVERHEAD: usize = FRAME_HEADER_SIZE + FRAME_END_SIZE;
/// What a method frame adds to the size of its method, that is of the method
/// id and the arguments, which is what the serializer of a single method
/// writes ([queue::gen_declare] for `queue.declare`): [FRAME_OVERHEAD] and
/// the class id that starts the payload. The serializer of a class
/// ([queue::gen_queue], [gen_class]) writes that class id itself, so its
/// frame only adds [FRAME_OVERHEAD].
pub const METHOD_FRAME_OVERHEAD: usize = FRAME_OVERHEAD + size_of::<Identifier>();
/// The size of the protocol header, which has neither the header nor the end
/// octet of a frame
pub const PROTOCOL_HEADER_SIZE: usize = 8;

/// Enum representing an AMQP channel
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AMQPChannel {
    /// The Global (id 0) AMQP channel used for creating other channels and for heartbeat
    Global,
    /// A regular AMQP channel
    Id(ChannelId),
}

impl AMQPChannel {
    /// Get the channel id
    #[must_use]
    pub fn get_id(self) -> ChannelId {
        match self {
            AMQPChannel::Global => 0,
            AMQPChannel::Id(id) => id,
        }
    }
}

impl From<ChannelId> for AMQPChannel {
    fn from(id: ChannelId) -> AMQPChannel {
        match id {
            0 => AMQPChannel::Global,
            id => AMQPChannel::Id(id),
        }
    }
}

/// The type of AMQP Frame
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AMQPFrameType {
    /// The Protocol Header,
    ProtocolHeader,
    /// Call a method
    Method,
    /// Content header
    Header,
    /// Content body
    Body,
    /// Heartbeat frame
    Heartbeat,
}

/// The different possible frames
#[derive(Clone, PartialEq)]
pub enum AMQPFrame {
    /// Protocol header frame
    ProtocolHeader(ProtocolVersion),
    /// Method call
    Method(ChannelId, AMQPClass),
    /// Content header
    Header(ChannelId, AMQPContentHeader),
    /// Content body
    Body(ChannelId, Vec<u8>),
    /// Heartbeat frame (Channel 0 enforced as per specifications)
    Heartbeat,
    /// Heartbeat frame on a channel other than 0, which the specification
    /// forbids (see [AMQPFrame::validate])
    InvalidHeartbeat(ChannelId),
}

impl fmt::Debug for AMQPFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProtocolHeader(version) => {
                f.debug_tuple("ProtocolHeader").field(version).finish()
            }
            // Methods carrying credentials redact them in their own Debug output
            Self::Method(channel, method) => f
                .debug_tuple("Method")
                .field(channel)
                .field(method)
                .finish(),
            // Leave out the properties and payload, which carry application data
            Self::Header(channel, header) => f
                .debug_struct("Header")
                .field("channel", channel)
                .field("class_id", &header.class_id)
                .field("body_size", &header.body_size)
                .finish_non_exhaustive(),
            Self::Body(channel, payload) => f
                .debug_struct("Body")
                .field("channel", channel)
                .field("len", &payload.len())
                .finish_non_exhaustive(),
            Self::Heartbeat => f.write_str("Heartbeat"),
            Self::InvalidHeartbeat(channel) => {
                f.debug_tuple("InvalidHeartbeat").field(channel).finish()
            }
        }
    }
}

impl AMQPFrame {
    /// Return whether this frame is an AMQPFrame::Header or not
    #[must_use]
    pub fn is_header(&self) -> bool {
        matches!(self, AMQPFrame::Header(..))
    }

    /// Returns the channel id associated with this frame
    #[must_use]
    pub fn channel_id(&self) -> ChannelId {
        match self {
            AMQPFrame::ProtocolHeader(_) => 0,
            AMQPFrame::Method(id, _) => *id,
            AMQPFrame::Header(id, _) => *id,
            AMQPFrame::Body(id, _) => *id,
            AMQPFrame::Heartbeat => 0,
            AMQPFrame::InvalidHeartbeat(id) => *id,
        }
    }

    /// The number of bytes this frame serializes to, without allocating a
    /// buffer for them
    ///
    /// Fails as [gen_frame] does.
    pub fn serialized_len(&self) -> Result<u64, GenError> {
        serialized_len(gen_frame(self))
    }

    /// Check the channel rules: methods of the connection class and
    /// heartbeats only on channel 0, other methods and content frames never
    /// on it, and content headers only for the basic class.
    ///
    /// The error tells which rule the frame breaks, and
    /// [AMQPFrameError::hard_error] the reply code of the `connection.close`
    /// that answers it. A content header on channel 0 is reported as such
    /// whatever its class. [gen_frame] refuses frames
    /// that break the rules, while [parse_frame](crate::frame::parse_frame)
    /// returns them so that the caller can answer.
    pub fn validate(&self) -> Result<(), AMQPFrameError> {
        match self {
            AMQPFrame::Method(channel, method) => match (*channel, method.is_channel0_only()) {
                (0, false) => Err(AMQPFrameError::MethodOnChannel0),
                (0, true) | (_, false) => Ok(()),
                (channel, true) => Err(AMQPFrameError::ConnectionMethodOnChannel(channel)),
            },
            AMQPFrame::Header(0, _) => Err(AMQPFrameError::ContentHeaderOnChannel0),
            AMQPFrame::Header(_, header) if header.class_id != basic::CLASS_ID => {
                Err(AMQPFrameError::ContentHeaderClass(header.class_id))
            }
            AMQPFrame::Body(0, _) => Err(AMQPFrameError::ContentBodyOnChannel0),
            AMQPFrame::InvalidHeartbeat(channel) if *channel != 0 => {
                Err(AMQPFrameError::HeartbeatOnChannel(*channel))
            }
            AMQPFrame::Header(..)
            | AMQPFrame::Body(..)
            | AMQPFrame::Heartbeat
            | AMQPFrame::InvalidHeartbeat(_)
            | AMQPFrame::ProtocolHeader(_) => Ok(()),
        }
    }

    /// Whether the frame follows the channel rules, which
    /// [validate](Self::validate) details
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.validate().is_ok()
    }
}

/// The channel rule a frame breaks, as [AMQPFrame::validate] reports it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AMQPFrameError {
    /// A method of the connection class on a channel other than 0, which is
    /// the one given
    ConnectionMethodOnChannel(ChannelId),
    /// A method of another class than connection on channel 0
    MethodOnChannel0,
    /// A content header frame on channel 0
    ContentHeaderOnChannel0,
    /// A content header frame for another class than basic, the only one
    /// whose methods carry content, with the id of that class
    ContentHeaderClass(Identifier),
    /// A content body frame on channel 0
    ContentBodyOnChannel0,
    /// A heartbeat frame on a channel other than 0, which is the one given
    HeartbeatOnChannel(ChannelId),
}

impl AMQPFrameError {
    /// The error whose id is the reply code of the `connection.close` that
    /// answers the frame, as AMQP 0-9-1 assigns it
    ///
    /// | Frame | Reply code | Specification |
    /// |-------|------------|---------------|
    /// | Connection method off channel 0 | 503 command-invalid | 4.2.3 |
    /// | Other method on channel 0 | 504 channel-error | The definition of channel-error |
    /// | Content header or body on channel 0 | 504 channel-error | 4.2.6.1 |
    /// | Content header for another class than basic | 501 frame-error | 4.2.6.1 |
    /// | Heartbeat off channel 0 | 501 frame-error | 4.2.7 |
    ///
    /// The specification names no code for a method of another class on
    /// channel 0: channel-error is how it describes working with a channel
    /// that was not correctly opened, and what RabbitMQ answers. It asks for
    /// 501 when the class of a content header is not that of the method the
    /// content follows, which is always the case for another class than
    /// basic, the only one whose methods carry content. It names two codes
    /// for a heartbeat off channel 0: 501 where it defines heartbeat frames,
    /// which this follows, and 503 in the rule of 4.2.3 that also covers
    /// connection methods. RabbitMQ answers 505 (unexpected-frame) to such a
    /// heartbeat and to content frames on channel 0.
    #[must_use]
    pub fn hard_error(&self) -> AMQPHardError {
        match self {
            Self::ConnectionMethodOnChannel(_) => AMQPHardError::COMMANDINVALID,
            Self::MethodOnChannel0
            | Self::ContentHeaderOnChannel0
            | Self::ContentBodyOnChannel0 => AMQPHardError::CHANNELERROR,
            Self::ContentHeaderClass(_) | Self::HeartbeatOnChannel(_) => AMQPHardError::FRAMEERROR,
        }
    }
}

impl fmt::Display for AMQPFrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectionMethodOnChannel(channel) => {
                write!(f, "connection method on channel {channel}")
            }
            Self::MethodOnChannel0 => f.write_str("non-connection method on channel 0"),
            Self::ContentHeaderOnChannel0 => f.write_str("content header frame on channel 0"),
            Self::ContentHeaderClass(class_id) => {
                write!(f, "content header frame for class {class_id}")
            }
            Self::ContentBodyOnChannel0 => f.write_str("content body frame on channel 0"),
            Self::HeartbeatOnChannel(channel) => {
                write!(f, "heartbeat frame on channel {channel}")
            }
        }
    }
}

impl std::error::Error for AMQPFrameError {}

impl fmt::Display for AMQPFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AMQPFrame::ProtocolHeader(version) => {
                f.write_fmt(format_args!("AMQPFrame::ProtocolHeader({version})"))
            }
            AMQPFrame::Method(_, klass) => {
                f.write_fmt(format_args!("AMQPFrame::Method({klass:?})"))
            }
            AMQPFrame::Header(..) => f.write_str("AMQPFrame::Header"),
            AMQPFrame::Body(..) => f.write_str("AMQPFrame::Body"),
            AMQPFrame::Heartbeat => f.write_str("AMQPFrame::Heartbeat"),
            AMQPFrame::InvalidHeartbeat(id) => {
                f.write_fmt(format_args!("AMQPFrame::InvalidHeartbeat({id})"))
            }
        }
    }
}

/// Protocol version used
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolVersion {
    /// Major version of the protocol
    pub major: ShortShortUInt,
    /// Minor version of the protocol
    pub minor: ShortShortUInt,
    /// Revision of the protocol
    pub revision: ShortShortUInt,
}

impl ProtocolVersion {
    /// AMQP 0.9.1
    #[must_use]
    pub fn amqp_0_9_1() -> Self {
        Self {
            major: metadata::MAJOR_VERSION,
            minor: metadata::MINOR_VERSION,
            revision: metadata::REVISION,
        }
    }
}

impl fmt::Display for ProtocolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_fmt(format_args!(
            "{}.{}.{}",
            self.major, self.minor, self.revision
        ))
    }
}

/// Raw AMQP Frame
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AMQPRawFrame<I: ParsableInput> {
    /// The type of frame
    pub frame_type: AMQPFrameType,
    /// The id this frame was received on
    pub channel_id: ChannelId,
    /// The payload of the frame
    pub payload: I,
}

impl<I: ParsableInput> fmt::Debug for AMQPRawFrame<I> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The payload may hold credentials or application data
        f.debug_struct("AMQPRawFrame")
            .field("frame_type", &self.frame_type)
            .field("channel_id", &self.channel_id)
            .field("payload_len", &self.payload.input_len())
            .finish_non_exhaustive()
    }
}

/// Content header
#[derive(Clone, Debug, PartialEq)]
pub struct AMQPContentHeader {
    /// The class of content
    pub class_id: Identifier,
    /// The size of the content's body
    pub body_size: PayloadSize,
    /// The AMQP properties associated with the content
    pub properties: basic::AMQPProperties,
}
