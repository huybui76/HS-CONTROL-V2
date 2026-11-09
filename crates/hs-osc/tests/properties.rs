use hs_osc::{
    decode_datagram, encode_bundle, encode_message, validate_address, Arg, Message,
    MAX_BUNDLE_DEPTH,
};
use proptest::prelude::*;

fn arg() -> impl Strategy<Value = Arg> {
    prop_oneof![
        any::<i32>().prop_map(Arg::Int),
        any::<i64>().prop_map(Arg::Long),
        any::<f32>()
            .prop_filter("not NaN", |f| !f.is_nan())
            .prop_map(Arg::Float),
        any::<f64>()
            .prop_filter("not NaN", |f| !f.is_nan())
            .prop_map(Arg::Double),
        "[ -~]{0,40}".prop_map(Arg::Str),
        any::<bool>().prop_map(Arg::Bool),
        prop::collection::vec(any::<u8>(), 0..64).prop_map(Arg::Blob),
        Just(Arg::Nil),
    ]
}

fn address() -> impl Strategy<Value = String> {
    prop::collection::vec("[A-Za-z0-9_.:-]{1,12}", 1..6).prop_map(|p| format!("/{}", p.join("/")))
}

fn message() -> impl Strategy<Value = Message> {
    (address(), prop::collection::vec(arg(), 0..8)).prop_map(|(a, args)| Message::new(a, args))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    #[test]
    fn single_messages_roundtrip(m in message()) {
        let bytes = encode_message(&m).unwrap();
        prop_assert_eq!(bytes.len() % 4, 0, "OSC packets are 4-byte aligned");
        prop_assert_eq!(decode_datagram(&bytes).unwrap(), vec![m]);
    }

    #[test]
    fn bundles_roundtrip(list in prop::collection::vec(message(), 0..12)) {
        let bytes = encode_bundle(&list, None).unwrap();
        prop_assert_eq!(decode_datagram(&bytes).unwrap(), list);
    }

    /// Whatever arrives from the network, decoding returns without panicking.
    #[test]
    fn random_bytes_never_panic(data in prop::collection::vec(any::<u8>(), 0..400)) {
        let _ = decode_datagram(&data);
    }

    /// Mutating one byte of a valid packet never panics either.
    #[test]
    fn corrupted_valid_packets_never_panic(
        list in prop::collection::vec(message(), 1..4),
        index in any::<prop::sample::Index>(),
        byte in any::<u8>(),
    ) {
        let mut bytes = encode_bundle(&list, None).unwrap();
        let i = index.index(bytes.len());
        bytes[i] = byte;
        let _ = decode_datagram(&bytes);
    }

    /// Cutting a valid packet anywhere never panics.
    #[test]
    fn truncated_packets_never_panic(list in prop::collection::vec(message(), 1..4), cut in any::<prop::sample::Index>()) {
        let bytes = encode_bundle(&list, None).unwrap();
        let _ = decode_datagram(&bytes[..cut.index(bytes.len() + 1)]);
    }

    /// Nesting beyond the limit is always refused, never decoded.
    #[test]
    fn deep_nesting_is_always_refused(extra in 1usize..40) {
        let mut data = encode_message(&Message::new("/x", vec![])).unwrap();
        for _ in 0..(MAX_BUNDLE_DEPTH + extra) {
            let mut outer = b"#bundle\0\0\0\0\0\0\0\0\x01".to_vec();
            outer.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
            outer.extend_from_slice(&data);
            data = outer;
        }
        prop_assert!(decode_datagram(&data).is_err());
    }

    #[test]
    fn generated_addresses_validate(a in address()) {
        prop_assert!(validate_address(&a).is_ok());
    }

    #[test]
    fn address_validation_never_panics(a in ".{0,300}") {
        let _ = validate_address(&a);
    }
}
