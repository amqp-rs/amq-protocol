use amq_protocol_types::{
    generation::{gen_field_table, gen_short_string, gen_value},
    parsing::{parse_field_table, parse_short_string, parse_value},
    *,
};

use cookie_factory::{GenError, r#gen as cf_gen, gen_simple};

#[test]
fn test_full_integration() {
    let mut table = FieldTable::default();
    let mut table2 = FieldTable::default();

    table2.insert(
        "foo".into(),
        AMQPValue::DecimalValue(DecimalValue {
            scale: 55,
            value: 999,
        }),
    );
    table2.insert("baz".into(), AMQPValue::LongString("blah42".into()));

    table.insert(
        "foo".into(),
        AMQPValue::FieldArray(vec![AMQPValue::Boolean(true), AMQPValue::Void].into()),
    );
    table.insert("oof".into(), AMQPValue::FieldArray(FieldArray::default()));
    table.insert("bar".into(), AMQPValue::FieldTable(FieldTable::default()));
    table.insert("blah".into(), AMQPValue::Boolean(false));
    table.insert("aaaa".into(), AMQPValue::ShortShortInt(42));
    table.insert("bbbb".into(), AMQPValue::ShortShortUInt(64));
    table.insert("cccc".into(), AMQPValue::ShortInt(32));
    table.insert("dddd".into(), AMQPValue::ShortUInt(132));
    table.insert("eeee".into(), AMQPValue::LongInt(-53));
    table.insert("ffff".into(), AMQPValue::LongUInt(66666));
    table.insert("gggg".into(), AMQPValue::LongLongInt(-9999));
    table.insert(
        "hhhh".into(),
        AMQPValue::ByteArray(vec![42u8, 1u8, 2u8, 3u8].into()),
    );
    table.insert("iiii".into(), AMQPValue::Float(42.3));
    table.insert("tabl".into(), AMQPValue::FieldTable(table2));
    table.insert("jjjj".into(), AMQPValue::Double(0.00987654321));
    table.insert("kkkk".into(), AMQPValue::Timestamp(1234567890));
    table.insert("llll".into(), AMQPValue::Void);

    let value = AMQPValue::FieldTable(table);
    let mut buf: [u8; 199] = [0; 199];

    cf_gen(gen_value(&value), &mut buf[..]).unwrap();

    assert_eq!(parse_value(&buf[..]), Ok((&[][..], value)));
}

#[test]
fn invalid_short_strings_are_rejected() {
    assert!(serde_json::from_str::<ShortString>(&format!("\"{}\"", "a".repeat(256))).is_err());
    assert!(matches!(
        gen_simple(gen_short_string(&"a".repeat(256)), Vec::new()),
        Err(GenError::CustomError(generation::INVALID_LENGTH))
    ));
    assert!(matches!(
        gen_simple(gen_short_string("a\0b"), Vec::new()),
        Err(GenError::CustomError(generation::INVALID_VALUE))
    ));
    // Peers may relay short strings containing NUL; accept them when parsing
    assert_eq!(
        parse_short_string(&[3, b'a', 0, b'b'][..]),
        Ok((&[][..], ShortString::from("a\0b")))
    );
    assert!(matches!(
        gen_simple(gen_value(&AMQPValue::ShortString("ok".into())), Vec::new()),
        Err(GenError::CustomError(generation::INVALID_VALUE))
    ));
    assert!(is_sendable_short_string(&"a".repeat(255)));
    assert!(!is_sendable_short_string(&"a".repeat(256)));
    assert!(!is_sendable_short_string("a\0b"));
}

#[test]
fn rabbitmq_field_names_round_trip() {
    let mut table = FieldTable::default();
    for key in [
        "trace.id",
        "other:key",
        "café",
        "",
        "x-dead-letter-exchange",
    ] {
        table.insert(key.into(), AMQPValue::Void);
    }
    table.insert("x".repeat(255).into(), AMQPValue::Void);
    let bytes = gen_simple(gen_field_table(&table), Vec::new()).unwrap();
    assert_eq!(parse_field_table(bytes.as_slice()), Ok((&[][..], table)));
}

#[test]
fn short_strings_deserialize_from_strings_and_sequences() {
    use serde::{
        Deserialize,
        de::value::{Error, SeqDeserializer},
    };

    let short: ShortString = serde_json::from_str("\"abc\"").unwrap();
    assert_eq!(short.as_str(), "abc");
    // Formats that serialize newtype structs as one-element sequences
    let short = ShortString::deserialize(SeqDeserializer::<_, Error>::new(
        ["abc".to_string()].into_iter(),
    ))
    .unwrap();
    assert_eq!(short.as_str(), "abc");
    let too_long = SeqDeserializer::<_, Error>::new(["a".repeat(256)].into_iter());
    assert!(ShortString::deserialize(too_long).is_err());
}
