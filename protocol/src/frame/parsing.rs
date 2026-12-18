/// Traits required for parsing
pub use crate::types::parsing::traits;
use crate::{
    frame::*,
    protocol::{basic::parse_properties, *},
    types::parsing::*,
};
use nom::{
    Parser,
    bytes::streaming::{tag, take},
    combinator::{all_consuming, complete, cut, eof, flat_map, map, map_opt},
    error::context,
};
use traits::ParsableInput;

/// Parse a channel id
pub fn parse_channel<I: ParsableInput>(i: I) -> ParserResult<I, AMQPChannel> {
    context("parse_channel", map(parse_id, From::from)).parse(i)
}

/// Parse the protocol header
pub fn parse_protocol_header<I: ParsableInput>(i: I) -> ParserResult<I, ProtocolVersion> {
    context(
        "parse_protocol_header",
        map(
            (
                tag(&metadata::NAME.as_bytes()[1..]),
                tag(&[0][..]),
                parse_short_short_uint,
                parse_short_short_uint,
                parse_short_short_uint,
            ),
            |(_, _, major, minor, revision)| ProtocolVersion {
                major,
                minor,
                revision,
            },
        ),
    )
    .parse(i)
}

/// Parse the frame type
pub fn parse_frame_type<I: ParsableInput>(i: I) -> ParserResult<I, AMQPFrameType> {
    context(
        "parse_frame_type",
        map_opt(parse_short_short_uint, |method| match method {
            c if c == metadata::NAME.as_bytes()[0] => Some(AMQPFrameType::ProtocolHeader),
            constants::FRAME_METHOD => Some(AMQPFrameType::Method),
            constants::FRAME_HEADER => Some(AMQPFrameType::Header),
            constants::FRAME_BODY => Some(AMQPFrameType::Body),
            constants::FRAME_HEARTBEAT => Some(AMQPFrameType::Heartbeat),
            _ => None,
        }),
    )
    .parse(i)
}

/// The total length on the wire of the frame that starts `i`, its header and
/// its end octet included, or what is missing to tell it
///
/// It only reads the first [`FRAME_HEADER_SIZE`] bytes, and never allocates:
/// a caller can bound a frame, or make room for it, before buffering its
/// payload. A protocol header, which starts with `AMQP`, is always
/// [`PROTOCOL_HEADER_SIZE`] bytes long. Nothing else is checked: an unknown
/// frame type is still followed by the size of its payload, and
/// [`parse_frame`] is what refuses a malformed frame.
pub fn frame_len<I: ParsableInput>(i: I) -> Result<u64, traits::Needed> {
    let mut header = [0; FRAME_HEADER_SIZE];
    let mut read = 0;
    for (byte, value) in header.iter_mut().zip(i.iter_elements()) {
        *byte = value;
        read += 1;
    }
    let name = metadata::NAME.as_bytes();
    let named = read.min(name.len());
    if named > 0 && header[..named] == name[..named] {
        if named < name.len() {
            return Err(traits::Needed::new(name.len() - named));
        }
        return Ok(PROTOCOL_HEADER_SIZE as u64);
    }
    if read < FRAME_HEADER_SIZE {
        return Err(traits::Needed::new(FRAME_HEADER_SIZE - read));
    }
    let [_, _, _, size @ ..] = header;
    Ok(u64::from(u32::from_be_bytes(size)) + FRAME_OVERHEAD as u64)
}

/// Parse a full AMQP Frame (with contents)
///
/// Malformed input is a `nom::Err::Failure`: only missing bytes give
/// `nom::Err::Incomplete`. Frames that break the channel rules still parse:
/// [`AMQPFrame::validate`] tells which rule they break.
pub fn parse_frame<I: ParsableInput>(i: I) -> ParserResult<I, AMQPFrame> {
    context(
        "parse_frame",
        // More input cannot fix malformed input
        cut(move |i: I| {
            let (i, frame_type) = parse_frame_type(i)?;
            let raw_frame = |i| {
                let (i, frame) = parse_raw_frame(frame_type).parse(i)?;
                Ok((i, frame.channel_id, frame.payload))
            };
            // The payload has been read in full, so running out of it
            // means the frame is malformed, not that more input is needed
            match frame_type {
                AMQPFrameType::ProtocolHeader => {
                    map(parse_protocol_header, AMQPFrame::ProtocolHeader).parse(i)
                }
                AMQPFrameType::Method => {
                    let (i, channel_id, payload) = raw_frame(i)?;
                    let (_, method) = complete(all_consuming(parse_class)).parse(payload)?;
                    Ok((i, AMQPFrame::Method(channel_id, method)))
                }
                AMQPFrameType::Header => {
                    let (i, channel_id, payload) = raw_frame(i)?;
                    let (_, header) =
                        complete(all_consuming(parse_content_header)).parse(payload)?;
                    Ok((i, AMQPFrame::Header(channel_id, header)))
                }
                AMQPFrameType::Body => {
                    let (i, channel_id, payload) = raw_frame(i)?;
                    Ok((
                        i,
                        AMQPFrame::Body(channel_id, payload.iter_elements().collect()),
                    ))
                }
                AMQPFrameType::Heartbeat => {
                    let (i, channel_id, payload) = raw_frame(i)?;
                    eof.parse(payload)?;
                    let frame = if channel_id == 0 {
                        AMQPFrame::Heartbeat
                    } else {
                        AMQPFrame::InvalidHeartbeat(channel_id)
                    };
                    Ok((i, frame))
                }
            }
        }),
    )
    .parse(i)
}

/// Parse a raw AMQP frame
pub fn parse_raw_frame<I: ParsableInput>(
    frame_type: AMQPFrameType,
) -> impl FnMut(I) -> ParserResult<I, AMQPRawFrame<I>> {
    move |i: I| {
        context(
            "parse_raw_frame",
            flat_map((parse_id, parse_long_uint), move |(channel_id, size)| {
                map(
                    (take(size), tag(&[constants::FRAME_END][..])),
                    move |(payload, _)| AMQPRawFrame {
                        frame_type,
                        channel_id,
                        payload,
                    },
                )
            }),
        )
        .parse(i)
    }
}

/// Parse a content header frame
pub fn parse_content_header<I: ParsableInput>(i: I) -> ParserResult<I, AMQPContentHeader> {
    context(
        "parse_content_header",
        map(
            (
                parse_id,
                parse_short_uint,
                parse_long_long_uint,
                context("parse_properties", parse_properties),
            ),
            // weight is always 0 per the spec and unused; accept any value for compatibility
            |(class_id, _weight, body_size, properties)| AMQPContentHeader {
                class_id,
                body_size,
                properties,
            },
        ),
    )
    .parse(i)
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::types::{AMQPValue, ChannelId, FieldTable, Identifier, ShortString};

    #[test]
    fn test_protocol_header() {
        assert_eq!(
            parse_frame(&[b'A', b'M', b'Q', b'P', 0, 0, 9, 1][..]),
            Ok((
                &[][..],
                AMQPFrame::ProtocolHeader(ProtocolVersion::amqp_0_9_1())
            ))
        );
    }

    #[test]
    fn test_heartbeat() {
        assert_eq!(
            parse_frame(&[8, 0, 0, 0, 0, 0, 0, 206][..]),
            Ok((&[][..], AMQPFrame::Heartbeat))
        );
        assert_eq!(
            parse_frame(&[8, 0, 1, 0, 0, 0, 0, 206][..]),
            Ok((&[][..], AMQPFrame::InvalidHeartbeat(1)))
        );
    }

    #[test]
    fn frame_len_reads_the_frame_header() {
        use traits::Needed;

        // A body frame announcing 256 bytes of payload
        let header = [3, 0, 1, 0, 0, 1, 0];
        assert_eq!(frame_len(&header[..]), Ok(256 + FRAME_OVERHEAD as u64));
        // What follows the header is not needed
        assert_eq!(
            frame_len(&[3, 0, 1, 0, 0, 1, 0, 42, 42][..]),
            Ok(256 + FRAME_OVERHEAD as u64)
        );
        for missing in 1..=FRAME_HEADER_SIZE {
            assert_eq!(
                frame_len(&header[..FRAME_HEADER_SIZE - missing]),
                Err(Needed::new(missing))
            );
        }
        // The largest payload a frame can announce
        assert_eq!(
            frame_len(&[3, 0, 1, 255, 255, 255, 255][..]),
            Ok(u64::from(u32::MAX) + 8)
        );
        // A protocol header has no size field, and is known by its name
        assert_eq!(frame_len(&b"AMQP\0\0\x09\x01"[..]), Ok(8));
        assert_eq!(frame_len(&b"AMQP"[..]), Ok(8));
        assert_eq!(frame_len(&b"AM"[..]), Err(Needed::new(2)));
        assert_eq!(frame_len(&[b'A', 0, 0, 0, 0, 1, 0][..]), Ok(264));
        // An unknown frame type still announces its size
        assert_eq!(frame_len(&[7, 0, 0, 0, 0, 0, 2][..]), Ok(10));
    }

    #[test]
    fn malformed_frames_are_hard_failures() {
        for (input, case) in [
            (&b"AXYZ\0\0\x09\x01"[..], "malformed protocol header"),
            // The raw frame is complete, so this cannot be a request for more input
            (&[1, 0, 1, 0, 0, 0, 2, 0, 60, 206], "truncated method"),
            (&[2, 0, 1, 0, 0, 0, 2, 0, 60, 206], "truncated header"),
            (&[8, 0, 0, 0, 0, 0, 0, 0], "wrong frame end"),
            (&[8, 0, 0, 0, 0, 0, 1, 7, 206], "heartbeat with a payload"),
            (&[7, 0, 0, 0, 0, 0, 0, 206], "unknown frame type"),
        ] {
            assert!(
                matches!(parse_frame(input), Err(nom::Err::Failure(_))),
                "{case}"
            );
        }
        // Missing bytes are still a request for more input
        assert!(matches!(
            parse_frame(&[8, 0, 0, 0, 0, 0, 0][..]),
            Err(nom::Err::Incomplete(_))
        ));
    }

    #[test]
    fn channel_rules_are_enforced_when_generating_and_left_to_callers_when_parsing() {
        let refused = |frame: &AMQPFrame| {
            matches!(
                cookie_factory::gen_simple(gen_frame(frame), Vec::new()),
                Err(GenError::CustomError(INVALID_FRAME))
            )
        };
        let open = AMQPClass::Connection(connection::AMQPMethod::Open(connection::Open::default()));
        let connection = AMQPFrame::Method(1, open.clone());
        assert!(refused(&connection));
        assert!(refused(&AMQPFrame::Method(
            0,
            AMQPClass::Channel(channel::AMQPMethod::Open(channel::Open::default())),
        )));
        assert!(refused(&AMQPFrame::Body(0, b"payload".to_vec())));
        let header = |class_id| AMQPContentHeader {
            class_id,
            body_size: 0,
            properties: basic::AMQPProperties::default(),
        };
        assert!(!refused(&AMQPFrame::Header(1, header(basic::CLASS_ID))));
        assert!(refused(&AMQPFrame::Header(0, header(basic::CLASS_ID))));
        assert!(refused(&AMQPFrame::Header(1, header(connection::CLASS_ID))));
        assert!(refused(&AMQPFrame::InvalidHeartbeat(5)));
        let mut encoded =
            cookie_factory::gen_simple(gen_frame(&AMQPFrame::Method(0, open)), Vec::new()).unwrap();
        encoded[2] = 1;
        assert_eq!(parse_frame(encoded.as_slice()), Ok((&[][..], connection)));
        assert_eq!(
            parse_frame(&[3, 0, 0, 0, 0, 0, 1, 42, 206][..]),
            Ok((&[][..], AMQPFrame::Body(0, vec![42])))
        );
        // A content header for class 10 (connection), which only the basic
        // class may have, on channel 1: weight 0, body size 0, no property flags
        let header = [
            2, 0, 1, 0, 0, 0, 14, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 206,
        ];
        assert!(matches!(
            parse_frame(&header[..]),
            Ok((
                _,
                AMQPFrame::Header(
                    1,
                    AMQPContentHeader {
                        class_id: connection::CLASS_ID,
                        ..
                    }
                )
            ))
        ));
    }

    #[test]
    fn validate_names_the_broken_channel_rule_and_its_reply_code() {
        let open = AMQPClass::Connection(connection::AMQPMethod::Open(connection::Open::default()));
        let declare = AMQPClass::Queue(queue::AMQPMethod::Declare(queue::Declare::default()));
        let header = |class_id| AMQPContentHeader {
            class_id,
            body_size: 0,
            properties: basic::AMQPProperties::default(),
        };
        let body = b"payload".to_vec();
        for frame in [
            AMQPFrame::ProtocolHeader(ProtocolVersion::amqp_0_9_1()),
            AMQPFrame::Method(0, open.clone()),
            AMQPFrame::Method(1, declare.clone()),
            AMQPFrame::Header(1, header(basic::CLASS_ID)),
            AMQPFrame::Body(1, body.clone()),
            AMQPFrame::Heartbeat,
            AMQPFrame::InvalidHeartbeat(0),
        ] {
            assert_eq!(frame.validate(), Ok(()), "{frame}");
            assert!(frame.is_valid(), "{frame}");
        }
        for (frame, error, reply_code, text) in [
            (
                AMQPFrame::Method(5, open),
                AMQPFrameError::ConnectionMethodOnChannel(5),
                503,
                "connection method on channel 5",
            ),
            (
                AMQPFrame::Method(0, declare),
                AMQPFrameError::MethodOnChannel0,
                504,
                "non-connection method on channel 0",
            ),
            (
                AMQPFrame::Header(0, header(basic::CLASS_ID)),
                AMQPFrameError::ContentHeaderOnChannel0,
                504,
                "content header frame on channel 0",
            ),
            // The channel comes first when a header breaks both of its rules
            (
                AMQPFrame::Header(0, header(queue::CLASS_ID)),
                AMQPFrameError::ContentHeaderOnChannel0,
                504,
                "content header frame on channel 0",
            ),
            (
                AMQPFrame::Header(1, header(queue::CLASS_ID)),
                AMQPFrameError::ContentHeaderClass(queue::CLASS_ID),
                501,
                "content header frame for class 50",
            ),
            (
                AMQPFrame::Body(0, body),
                AMQPFrameError::ContentBodyOnChannel0,
                504,
                "content body frame on channel 0",
            ),
            (
                AMQPFrame::InvalidHeartbeat(5),
                AMQPFrameError::HeartbeatOnChannel(5),
                501,
                "heartbeat frame on channel 5",
            ),
        ] {
            assert_eq!(frame.validate(), Err(error), "{frame}");
            assert!(!frame.is_valid(), "{frame}");
            assert_eq!(error.hard_error().get_id(), reply_code, "{frame}");
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    fn validate_and_is_valid_follow_the_channel_rules_for_every_kind_of_frame() {
        // The channel rules, stated on their own
        let follows_the_rules = |frame: &AMQPFrame| match frame {
            AMQPFrame::Method(channel, method) => {
                matches!(method, AMQPClass::Connection(_)) == (*channel == 0)
            }
            AMQPFrame::Header(channel, header) => {
                *channel != 0 && header.class_id == basic::CLASS_ID
            }
            AMQPFrame::Body(channel, _) => *channel != 0,
            AMQPFrame::InvalidHeartbeat(channel) => *channel == 0,
            AMQPFrame::ProtocolHeader(_) | AMQPFrame::Heartbeat => true,
        };
        // Methods of every class
        let methods = [
            AMQPClass::Connection(connection::AMQPMethod::Open(connection::Open::default())),
            AMQPClass::Connection(connection::AMQPMethod::Close(connection::Close::default())),
            AMQPClass::Channel(channel::AMQPMethod::Open(channel::Open::default())),
            AMQPClass::Access(access::AMQPMethod::Request(access::Request::default())),
            AMQPClass::Exchange(exchange::AMQPMethod::Declare(exchange::Declare::default())),
            AMQPClass::Queue(queue::AMQPMethod::Declare(queue::Declare::default())),
            AMQPClass::Basic(basic::AMQPMethod::Publish(basic::Publish::default())),
            AMQPClass::Tx(tx::AMQPMethod::Select(tx::Select::default())),
            AMQPClass::Confirm(confirm::AMQPMethod::Select(confirm::Select::default())),
        ];
        let class_ids = [
            0,
            connection::CLASS_ID,
            channel::CLASS_ID,
            queue::CLASS_ID,
            basic::CLASS_ID - 1,
            basic::CLASS_ID,
            basic::CLASS_ID + 1,
            Identifier::MAX,
        ];
        let mut frames = vec![
            AMQPFrame::ProtocolHeader(ProtocolVersion::amqp_0_9_1()),
            AMQPFrame::Heartbeat,
        ];
        for channel in [0, 1, 5, ChannelId::MAX] {
            frames.extend(
                methods
                    .iter()
                    .map(|method| AMQPFrame::Method(channel, method.clone())),
            );
            frames.extend(class_ids.iter().map(|&class_id| {
                AMQPFrame::Header(
                    channel,
                    AMQPContentHeader {
                        class_id,
                        body_size: 0,
                        properties: basic::AMQPProperties::default(),
                    },
                )
            }));
            frames.push(AMQPFrame::Body(channel, Vec::new()));
            frames.push(AMQPFrame::Body(channel, b"payload".to_vec()));
            frames.push(AMQPFrame::InvalidHeartbeat(channel));
        }
        assert_eq!(frames.len(), 2 + 4 * (methods.len() + class_ids.len() + 3));
        for frame in frames {
            let expected = follows_the_rules(&frame);
            assert_eq!(frame.validate().is_ok(), expected, "{frame:?}");
            assert_eq!(frame.is_valid(), expected, "{frame:?}");
            // Serialization refuses the frames that break the rules, and no other
            assert_eq!(
                matches!(
                    frame.serialized_len(),
                    Err(GenError::CustomError(INVALID_FRAME))
                ),
                !expected,
                "{frame:?}"
            );
        }
    }

    #[test]
    fn frame_formatting_shows_method_arguments_but_not_credentials_or_payloads() {
        let frame = AMQPFrame::Method(
            1,
            AMQPClass::Queue(queue::AMQPMethod::Declare(queue::Declare {
                queue: "some_queue".into(),
                ..Default::default()
            })),
        );
        assert!(format!("{frame:?}").contains("some_queue"));
        assert!(frame.to_string().contains("some_queue"));
        let secret = crate::types::LongString::from("top-secret");
        // How the secret would print if it leaked
        let leaked = format!("{secret:?}");
        let frame = AMQPFrame::Method(
            0,
            AMQPClass::Connection(connection::AMQPMethod::StartOk(connection::StartOk {
                response: secret,
                ..Default::default()
            })),
        );
        assert!(!format!("{frame:?}").contains(&leaked));
        assert!(!format!("{frame:?}").contains("top-secret"));
        assert!(!frame.to_string().contains(&leaked));
        assert!(!frame.to_string().contains("top-secret"));
        assert!(format!("{frame:?}").contains("[REDACTED]"));
        assert_eq!(
            format!("{:?}", AMQPFrame::Body(1, b"top-secret".to_vec())),
            "Body { channel: 1, len: 10, .. }"
        );
        let header = AMQPFrame::Header(
            1,
            AMQPContentHeader {
                class_id: basic::CLASS_ID,
                body_size: 10,
                properties: basic::AMQPProperties::default().with_user_id("secret-user".into()),
            },
        );
        assert_eq!(
            format!("{header:?}"),
            "Header { channel: 1, class_id: 60, body_size: 10, .. }"
        );
        let (_, raw) =
            parse_raw_frame(AMQPFrameType::Body)(&[0, 1, 0, 0, 0, 3, 1, 2, 3, 206][..]).unwrap();
        assert_eq!(
            format!("{raw:?}"),
            "AMQPRawFrame { frame_type: Body, channel_id: 1, payload_len: 3, .. }"
        );
    }

    /// Serialize the frame, with each `XY` in it replaced with bytes that are
    /// not UTF-8, as RabbitMQ relays them from another client
    fn serialize_with_invalid_utf8(frame: &AMQPFrame) -> Vec<u8> {
        let mut buffer = gen_frame(frame)(Vec::new().into()).unwrap().into_inner().0;
        for i in 0..buffer.len() - 1 {
            if &buffer[i..i + 2] == b"XY" {
                buffer[i..i + 2].copy_from_slice(&[0xff, 0xfe]);
            }
        }
        buffer
    }

    #[test]
    fn deliveries_with_short_strings_that_are_not_utf8_still_parse() {
        let deliver = serialize_with_invalid_utf8(&AMQPFrame::Method(
            1,
            AMQPClass::Basic(basic::AMQPMethod::Deliver(basic::Deliver {
                consumer_tag: "ctag".into(),
                delivery_tag: 1,
                redelivered: false,
                exchange: "".into(),
                routing_key: "keyXY".into(),
            })),
        ));
        let Ok((_, AMQPFrame::Method(_, AMQPClass::Basic(basic::AMQPMethod::Deliver(deliver))))) =
            parse_frame(deliver.as_slice())
        else {
            panic!("the deliver frame did not parse");
        };
        assert_eq!(deliver.delivery_tag, 1);
        assert_eq!(deliver.routing_key.as_str(), "key\u{fffd}\u{fffd}");

        let mut headers = FieldTable::default();
        headers.insert("badXYkey".into(), AMQPValue::LongString("value".into()));
        let header = serialize_with_invalid_utf8(&AMQPFrame::Header(
            1,
            AMQPContentHeader {
                class_id: basic::CLASS_ID,
                body_size: 4,
                properties: basic::AMQPProperties::default()
                    .with_message_id("idXY".into())
                    .with_headers(headers),
            },
        ));
        let Ok((_, AMQPFrame::Header(1, header))) = parse_frame(header.as_slice()) else {
            panic!("the content header frame did not parse");
        };
        assert_eq!(header.body_size, 4);
        assert_eq!(
            header
                .properties
                .message_id()
                .as_ref()
                .map(ShortString::as_str),
            Some("id\u{fffd}\u{fffd}")
        );
        let headers = header.properties.headers().as_ref().unwrap();
        assert_eq!(
            headers.inner().get("bad\u{fffd}\u{fffd}key"),
            Some(&AMQPValue::LongString("value".into()))
        );
    }

    #[test]
    fn test_parse_declare_queue_frame() {
        let frame = AMQPFrame::Method(
            1,
            AMQPClass::Queue(queue::AMQPMethod::Declare(queue::Declare {
                queue: "some_queue".into(),
                passive: true,
                durable: true,
                exclusive: true,
                auto_delete: true,
                nowait: true,
                arguments: Default::default(),
            })),
        );

        let mut buffer = vec![0u8; 30];

        assert!(gen_frame(&frame)(buffer.as_mut_slice().into()).is_ok());
        assert_eq!(parse_frame(buffer.as_slice()), Ok((&[][..], frame)));
    }
}
