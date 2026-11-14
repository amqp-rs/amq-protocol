use crate::{
    frame::{AMQPFrame, METHOD_FRAME_OVERHEAD, ProtocolVersion},
    protocol::{basic::gen_properties, *},
    types::{generation::*, *},
};
use cookie_factory::{WriteContext, combinator::slice, sequence::tuple};
use std::io::{self, Write};

/// Serialize a frame in the given buffer
///
/// Frames that break the channel rules (see [`AMQPFrame::validate`]) are
/// refused with `GenError::CustomError(INVALID_FRAME)`. Method arguments,
/// content properties and bodies fail with the codes of the serializers in
/// [`crate::types::generation`].
#[must_use]
pub fn gen_frame<'a, W: Write + BackToTheBuffer + 'a>(
    frame: &'a AMQPFrame,
) -> impl SerializeFn<W> + 'a {
    move |x| {
        if !frame.is_valid() {
            return Err(GenError::CustomError(INVALID_FRAME));
        }
        match frame {
            AMQPFrame::ProtocolHeader(version) => gen_protocol_header(*version)(x),
            // validate only lets heartbeats through on channel 0
            AMQPFrame::Heartbeat | AMQPFrame::InvalidHeartbeat(_) => gen_heartbeat_frame()(x),
            AMQPFrame::Method(channel_id, method) => gen_method_frame(*channel_id, method)(x),
            AMQPFrame::Header(channel_id, header) => gen_content_header_frame(
                *channel_id,
                header.class_id,
                header.body_size,
                &header.properties,
            )(x),
            AMQPFrame::Body(channel_id, data) => gen_content_body_frame(*channel_id, data)(x),
        }
    }
}

/// A writer that keeps nothing: serializing into it checks that a value can be
/// serialized and counts its bytes, without a buffer to hold them (see
/// [`serialized_len`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Discard;

impl Write for Discard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl BackToTheBuffer for Discard {
    fn reserve_write_use<
        Tmp,
        Gen: Fn(WriteContext<Self>) -> Result<(WriteContext<Self>, Tmp), GenError>,
        Before: Fn(WriteContext<Self>, Tmp) -> GenResult<Self>,
    >(
        s: WriteContext<Self>,
        reserved: usize,
        generator: &Gen,
        before: &Before,
    ) -> GenResult<Self> {
        let start = s.position;
        let begin = start + reserved as u64;
        let (s, tmp) = generator(WriteContext {
            write: s.write,
            position: begin,
        })?;
        // As with a buffer, what is written back must fill the reserved space
        let filled = before(
            WriteContext {
                write: Discard,
                position: start,
            },
            tmp,
        )?;
        if filled.position != begin {
            return Err(GenError::BufferTooBig(
                usize::try_from(begin.abs_diff(filled.position)).unwrap_or(usize::MAX),
            ));
        }
        Ok(s)
    }
}

/// The number of bytes `f` serializes, without allocating a buffer for them
///
/// Fails as `f` does when writing into a buffer large enough: measuring a
/// [`gen_frame`] gives the length of the frame on the wire, or the reason why
/// it cannot be sent ([`AMQPFrame::serialized_len`] does just that).
pub fn serialized_len<F: SerializeFn<Discard>>(f: F) -> Result<u64, GenError> {
    f(Discard.into()).map(|context| context.position)
}

/// The length on the wire of the method frame that carries a method struct,
/// such as [`queue::Declare`], measured from the serializer of that struct
///
/// `gen_method` is the generated serializer of a single method,
/// [`queue::gen_declare`] for `queue.declare`, which writes the method id and
/// the arguments: the frame adds [`METHOD_FRAME_OVERHEAD`] to them, the class
/// id included.
///
/// The serializer of a class is not one to pass here: [`queue::gen_queue`],
/// which takes a [`queue::AMQPMethod`], and [`gen_class`] write the class id
/// themselves, and nothing tells the two kinds of serializer apart, so the
/// result would be 2 bytes too long. [`AMQPFrame::serialized_len`] measures
/// the frame of an [`AMQPClass`].
///
/// Fails as `gen_method` does, and as [`gen_frame`] does, with
/// [`INVALID_LENGTH`], for a method that makes the payload of the frame
/// longer than [`u32::MAX`] bytes.
pub fn method_struct_frame_len<F: SerializeFn<Discard>>(gen_method: F) -> Result<u64, GenError> {
    let method = serialized_len(gen_method)?;
    // The class id and the method make the payload, whose size is a long uint
    let max = u64::from(LongUInt::MAX) - size_of::<Identifier>() as u64;
    if method > max {
        return Err(GenError::CustomError(INVALID_LENGTH));
    }
    Ok(method + METHOD_FRAME_OVERHEAD as u64)
}

fn gen_protocol_header<W: Write>(version: ProtocolVersion) -> impl SerializeFn<W> {
    tuple((
        slice(metadata::NAME.as_bytes()),
        gen_short_short_uint(0),
        gen_protocol_version(version),
    ))
}

fn gen_protocol_version<W: Write>(version: ProtocolVersion) -> impl SerializeFn<W> {
    tuple((
        gen_short_short_uint(version.major),
        gen_short_short_uint(version.minor),
        gen_short_short_uint(version.revision),
    ))
}

fn gen_heartbeat_frame<W: Write>() -> impl SerializeFn<W> {
    tuple((
        gen_short_short_uint(constants::FRAME_HEARTBEAT),
        gen_id(0),
        gen_long_uint(0),
        gen_short_short_uint(constants::FRAME_END),
    ))
}

fn gen_method_frame<'a, W: Write + BackToTheBuffer + 'a>(
    channel_id: ChannelId,
    class: &'a AMQPClass,
) -> impl SerializeFn<W> + 'a {
    tuple((
        gen_short_short_uint(constants::FRAME_METHOD),
        gen_id(channel_id),
        gen_with_len(gen_class(class)),
        gen_short_short_uint(constants::FRAME_END),
    ))
}

fn gen_content_header_frame<'a, W: Write + BackToTheBuffer + 'a>(
    channel_id: ChannelId,
    class_id: Identifier,
    length: PayloadSize,
    properties: &'a basic::AMQPProperties,
) -> impl SerializeFn<W> + 'a {
    tuple((
        gen_short_short_uint(constants::FRAME_HEADER),
        gen_id(channel_id),
        gen_with_len(tuple((
            gen_id(class_id),
            gen_short_uint(0 /* weight */),
            gen_long_long_uint(length),
            gen_properties(properties),
        ))),
        gen_short_short_uint(constants::FRAME_END),
    ))
}

fn gen_content_body_frame<'a, W: Write + 'a>(
    channel_id: ChannelId,
    content: &'a [u8],
) -> impl SerializeFn<W> + 'a {
    tuple((
        gen_short_short_uint(constants::FRAME_BODY),
        gen_id(channel_id),
        gen_long_string(content),
        gen_short_short_uint(constants::FRAME_END),
    ))
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::frame::FRAME_OVERHEAD;

    #[test]
    fn generate_header_frame() {
        use crate::{
            frame::{AMQPContentHeader, WriteContext},
            protocol::BasicProperties,
        };

        let channel_id = 1;
        let hdr = AMQPContentHeader {
            class_id: 60,
            body_size: 5,
            properties: BasicProperties::default(),
        };
        let header = AMQPFrame::Header(channel_id, hdr);

        let buf = Vec::<u8>::new();
        let val = gen_frame::<Vec<u8>>(&header);

        let ctx = WriteContext::from(buf);
        let (frame, _size) = val(ctx).unwrap().into_inner();
        let expected = [
            2, // frame type
            0, 1, // channel ID
            0, 0, 0, 14, // payload size (of header frame)
            0, 60, // <-- method class id, not serialized, but should
            0, 0, // weight, basically unused
            0, 0, 0, 0, 0, 0, 0, 5, // body_size
            0, 0,   // property flags
            206, // 0xCE frame end marker
        ];

        assert_eq!(frame, expected);
    }

    fn declare() -> queue::Declare {
        let mut arguments = FieldTable::default();
        arguments.insert("x-max-length".into(), AMQPValue::LongUInt(10));
        queue::Declare {
            queue: "some_queue".into(),
            arguments,
            ..Default::default()
        }
    }

    fn frames() -> Vec<AMQPFrame> {
        use crate::frame::AMQPContentHeader;

        vec![
            AMQPFrame::ProtocolHeader(ProtocolVersion::amqp_0_9_1()),
            AMQPFrame::Heartbeat,
            AMQPFrame::Method(1, AMQPClass::Queue(queue::AMQPMethod::Declare(declare()))),
            AMQPFrame::Header(
                1,
                AMQPContentHeader {
                    class_id: basic::CLASS_ID,
                    body_size: 7,
                    properties: basic::AMQPProperties::default()
                        .with_content_type("text/plain".into()),
                },
            ),
            AMQPFrame::Body(1, b"payload".to_vec()),
        ]
    }

    #[test]
    fn serialized_len_is_the_length_of_the_serialized_frame() {
        for frame in frames() {
            let bytes = cookie_factory::gen_simple(gen_frame(&frame), Vec::new()).unwrap();
            assert_eq!(
                frame.serialized_len().unwrap(),
                bytes.len() as u64,
                "{frame}"
            );
            assert_eq!(
                crate::frame::frame_len(bytes.as_slice()),
                Ok(bytes.len() as u64),
                "{frame}"
            );
        }
        assert_eq!(
            AMQPFrame::Heartbeat.serialized_len().unwrap(),
            FRAME_OVERHEAD as u64
        );
        assert_eq!(
            AMQPFrame::Body(1, b"payload".to_vec())
                .serialized_len()
                .unwrap(),
            (FRAME_OVERHEAD + 7) as u64
        );
    }

    #[test]
    fn method_struct_frame_len_is_the_length_of_the_method_frame() {
        assert_eq!(METHOD_FRAME_OVERHEAD, 10);

        let declare = declare();
        let frame = AMQPFrame::Method(
            1,
            AMQPClass::Queue(queue::AMQPMethod::Declare(declare.clone())),
        );
        let len = method_struct_frame_len(queue::gen_declare(&declare)).unwrap();
        assert_eq!(len, frame.serialized_len().unwrap());
        assert_eq!(
            len,
            serialized_len(queue::gen_declare(&declare)).unwrap() + METHOD_FRAME_OVERHEAD as u64
        );

        // A method without arguments: the frame header, both ids, the frame end
        let commit = tx::Commit::default();
        let frame = AMQPFrame::Method(1, AMQPClass::Tx(tx::AMQPMethod::Commit(commit.clone())));
        assert_eq!(
            method_struct_frame_len(tx::gen_commit(&commit)).unwrap(),
            12
        );
        assert_eq!(frame.serialized_len().unwrap(), 12);
    }

    #[test]
    fn method_struct_frame_len_fails_as_serializing_the_frame_does() {
        let declare = queue::Declare {
            queue: "a\0b".into(),
            ..Default::default()
        };
        assert!(matches!(
            method_struct_frame_len(queue::gen_declare(&declare)),
            Err(GenError::CustomError(INVALID_VALUE))
        ));

        // The size of the payload, class id included, is a long uint
        let method_of = |len: u64| {
            method_struct_frame_len(move |mut x: WriteContext<Discard>| {
                x.position += len;
                Ok(x)
            })
        };
        let longest = u64::from(u32::MAX) - 2;
        assert_eq!(
            method_of(longest).unwrap(),
            u64::from(u32::MAX) + FRAME_OVERHEAD as u64
        );
        assert!(matches!(
            method_of(longest + 1),
            Err(GenError::CustomError(INVALID_LENGTH))
        ));
        assert!(matches!(
            method_of(u64::MAX),
            Err(GenError::CustomError(INVALID_LENGTH))
        ));
    }

    #[test]
    fn serialized_len_fails_as_serializing_does() {
        assert!(matches!(
            AMQPFrame::InvalidHeartbeat(1).serialized_len(),
            Err(GenError::CustomError(INVALID_FRAME))
        ));
        assert!(matches!(
            serialized_len(gen_short_string("a\0b")),
            Err(GenError::CustomError(INVALID_VALUE))
        ));
        assert_eq!(serialized_len(gen_short_string("ab")).unwrap(), 3);
        // What fills a reserved length prefix must have its size
        assert!(matches!(
            serialized_len(cookie_factory::combinator::back_to_the_buffer(
                4,
                |x| Ok((x, ())),
                |x, ()| gen_short_uint(0)(x),
            )),
            Err(GenError::BufferTooBig(2))
        ));
    }
}
