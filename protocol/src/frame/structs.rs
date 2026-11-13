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
    /// forbids (see [AMQPFrame::is_valid])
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

    /// Whether the frame follows the channel rules: connection methods and
    /// heartbeats only on channel 0, other methods and content frames never on
    /// it, and content headers only for the basic class.
    ///
    /// [gen_frame] refuses frames that break them,
    /// while [parse_frame](crate::frame::parse_frame) returns them so that the
    /// caller can answer with `connection.close`.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        match self {
            AMQPFrame::Method(channel, method) => {
                matches!(method, AMQPClass::Connection(_)) == (*channel == 0)
            }
            AMQPFrame::Header(channel, header) => {
                *channel != 0 && header.class_id == basic::CLASS_ID
            }
            AMQPFrame::Body(channel, _) => *channel != 0,
            AMQPFrame::InvalidHeartbeat(channel) => *channel == 0,
            AMQPFrame::ProtocolHeader(_) | AMQPFrame::Heartbeat => true,
        }
    }
}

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
