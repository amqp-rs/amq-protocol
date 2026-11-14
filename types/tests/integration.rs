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
    // The check that tells why gives the error of the serializer
    assert!(check_sendable_short_string(&"a".repeat(255)).is_ok());
    assert!(matches!(
        check_sendable_short_string(&"a".repeat(256)),
        Err(GenError::CustomError(generation::INVALID_LENGTH))
    ));
    assert!(matches!(
        check_sendable_short_string("a\0b"),
        Err(GenError::CustomError(generation::INVALID_VALUE))
    ));
    // As does the refusal to construct a short string that is too long
    let too_long = ShortString::try_new("a".repeat(256)).unwrap_err();
    assert!(matches!(
        GenError::from(too_long),
        GenError::CustomError(generation::INVALID_LENGTH)
    ));
    assert!(
        AMQPValue::try_from(&serde_json::json!("a".repeat(256)), AMQPType::ShortString).is_none()
    );
    assert!(AMQPValue::try_from(&serde_json::json!("a\0b"), AMQPType::ShortString).is_none());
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
fn duplicate_keys_keep_the_last_value() {
    let duplicate_table = [0, 0, 0, 8, 1, b'a', b't', 1, 1, b'a', b't', 0];
    let mut expected = FieldTable::default();
    expected.insert("a".into(), AMQPValue::Boolean(false));
    assert_eq!(
        parse_field_table(&duplicate_table[..]),
        Ok((&[][..], expected))
    );
}

/// Both serialization and parsing accept `MAX_FIELD_NESTING` levels of
/// `nested` values, encoded as `encoded`, and refuse one more
fn check_nesting_limit(nested: impl Fn(usize) -> AMQPValue, encoded: impl Fn(usize) -> Vec<u8>) {
    let deepest = nested(MAX_FIELD_NESTING);
    let bytes = gen_simple(gen_value(&deepest), Vec::new()).unwrap();
    assert_eq!(parse_value(bytes.as_slice()), Ok((&[][..], deepest)));
    assert!(matches!(
        gen_simple(gen_value(&nested(MAX_FIELD_NESTING + 1)), Vec::new()),
        Err(GenError::CustomError(generation::NESTING_TOO_DEEP))
    ));

    assert_eq!(
        parse_value(encoded(MAX_FIELD_NESTING).as_slice()),
        Ok((&[][..], nested(MAX_FIELD_NESTING)))
    );
    assert!(matches!(
        parse_value(encoded(MAX_FIELD_NESTING + 1).as_slice()),
        Err(nom::Err::Failure(_))
    ));
}

#[test]
fn deep_field_tables_are_rejected() {
    check_nesting_limit(
        |levels| {
            (0..levels).fold(AMQPValue::Void, |value, _| {
                let mut table = FieldTable::default();
                table.insert("".into(), value);
                AMQPValue::FieldTable(table)
            })
        },
        // Each level is a table holding one entry with an empty key
        |levels| {
            (0..levels).fold(vec![b'V'], |inner, _| {
                [
                    &b"F"[..],
                    &(inner.len() as u32 + 1).to_be_bytes(),
                    &[0u8],
                    &inner,
                ]
                .concat()
            })
        },
    );
}

#[test]
fn deep_field_arrays_are_rejected() {
    check_nesting_limit(
        |levels| {
            (0..levels).fold(AMQPValue::Void, |value, _| {
                AMQPValue::FieldArray(vec![value].into())
            })
        },
        |levels| {
            (0..levels).fold(vec![b'V'], |inner, _| {
                [&b"A"[..], &(inner.len() as u32).to_be_bytes(), &inner].concat()
            })
        },
    );
}

#[test]
fn compound_json_values_convert() {
    let json = serde_json::json!({"nested": [true, 12, "text"]});
    let value = AMQPValue::try_from(&json, AMQPType::FieldTable).unwrap();
    let bytes = gen_simple(gen_value(&value), Vec::new()).unwrap();
    assert_eq!(parse_value(bytes.as_slice()), Ok((&[][..], value)));
    assert_eq!(
        AMQPValue::try_from(&serde_json::json!([0, 255]), AMQPType::ByteArray),
        Some(AMQPValue::ByteArray(vec![0, 255].into()))
    );
    assert_eq!(
        AMQPValue::try_from(&serde_json::json!([0, 256]), AMQPType::ByteArray),
        None
    );
}

#[test]
fn json_conversion_obeys_field_nesting_limit() {
    let value = (0..MAX_FIELD_NESTING).fold(serde_json::Value::Null, |value, _| {
        serde_json::Value::Array(vec![value])
    });
    let converted = AMQPValue::try_from(&value, AMQPType::FieldArray).unwrap();
    assert!(gen_value(&converted)(Vec::new().into()).is_ok());

    let mut table = serde_json::Map::new();
    table.insert("nested".to_string(), value);
    assert!(AMQPValue::try_from(&serde_json::Value::Object(table), AMQPType::FieldTable).is_none());

    let tables = |levels| {
        (0..levels).fold(
            serde_json::Value::Null,
            |value, _| serde_json::json!({ "": value }),
        )
    };
    assert!(AMQPValue::try_from(&tables(MAX_FIELD_NESTING), AMQPType::FieldTable).is_some());
    assert!(AMQPValue::try_from(&tables(MAX_FIELD_NESTING + 1), AMQPType::FieldTable).is_none());

    assert_eq!(
        AMQPValue::try_from(&serde_json::json!([-1, 2, 0.5]), AMQPType::FieldArray),
        Some(AMQPValue::FieldArray(
            vec![
                AMQPValue::LongLongInt(-1),
                AMQPValue::LongLongInt(2),
                AMQPValue::Double(0.5),
            ]
            .into()
        ))
    );
    // Larger integers become doubles, as serde_json makes those beyond u64::MAX
    let large: serde_json::Value =
        serde_json::from_str("[18446744073709551615, 18446744073709551616]").unwrap();
    assert_eq!(
        AMQPValue::try_from(&large, AMQPType::FieldArray),
        Some(AMQPValue::FieldArray(
            vec![
                AMQPValue::Double(u64::MAX as f64),
                AMQPValue::Double(18446744073709551616.0),
            ]
            .into()
        ))
    );

    // Table keys are short strings, so they must be sendable too
    assert!(AMQPValue::try_from(&serde_json::json!({"a\0b": 1}), AMQPType::FieldTable).is_none());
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

#[test]
fn serde_deserialization_obeys_field_nesting_limit() {
    let nested = |levels| {
        (0..levels).fold(
            serde_json::json!("Void"),
            |value, _| serde_json::json!({ "FieldArray": [value] }),
        )
    };
    assert!(serde_json::from_value::<AMQPValue>(nested(MAX_FIELD_NESTING)).is_ok());
    assert!(serde_json::from_value::<AMQPValue>(nested(MAX_FIELD_NESTING + 1)).is_err());
    // An error leaves the nesting count balanced for later calls
    assert!(serde_json::from_value::<AMQPValue>(nested(MAX_FIELD_NESTING)).is_ok());
    let nested_tables = |levels| {
        (0..levels).fold(
            serde_json::json!("Void"),
            |value, _| serde_json::json!({ "FieldTable": { "": value } }),
        )
    };
    assert!(serde_json::from_value::<AMQPValue>(nested_tables(MAX_FIELD_NESTING)).is_ok());
    assert!(serde_json::from_value::<AMQPValue>(nested_tables(MAX_FIELD_NESTING + 1)).is_err());
}
