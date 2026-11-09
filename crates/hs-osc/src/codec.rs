//! Encode and decode OSC datagrams.
//!
//! Decoding is hardened: a datagram is untrusted input from the network. The `rosc`
//! decoder recurses once per nested bundle, so before it sees anything we measure the
//! bundle nesting ourselves with a loop and refuse anything deeper than
//! [`MAX_BUNDLE_DEPTH`]. Without this, a few kilobytes of nested `#bundle` headers could
//! overflow the stack, which no panic guard can catch.

use rosc::{OscBundle, OscMessage, OscPacket, OscTime};

use crate::address::validate_address;
use crate::arg::{to_osc, Arg};
use crate::error::OscError;

/// Largest payload of one UDP datagram over IPv4.
pub const MAX_UDP_PAYLOAD: usize = 65_507;
/// Deepest bundle nesting we decode. Real controllers use 0 or 1.
pub const MAX_BUNDLE_DEPTH: usize = 8;
/// Most messages we take from one datagram.
pub const MAX_MESSAGES_PER_PACKET: usize = 1024;

/// One OSC message, decoupled from `rosc` types.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub address: String,
    pub args: Vec<Arg>,
}

impl Message {
    pub fn new(address: impl Into<String>, args: Vec<Arg>) -> Self {
        Self {
            address: address.into(),
            args,
        }
    }
}

/// Why a datagram was dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    TooLarge,
    TooDeep,
    Malformed(String),
}

fn message_packet(msg: &Message) -> Result<OscPacket, OscError> {
    validate_address(&msg.address)?;
    let args = msg
        .args
        .iter()
        .map(|a| to_osc(a).ok_or(OscError::UnsupportedArg))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(OscPacket::Message(OscMessage {
        addr: msg.address.clone(),
        args,
    }))
}

fn finish(packet: &OscPacket) -> Result<Vec<u8>, OscError> {
    let bytes = rosc::encoder::encode(packet).map_err(|e| OscError::Encode(format!("{e:?}")))?;
    if bytes.len() > MAX_UDP_PAYLOAD {
        return Err(OscError::PacketTooLarge(bytes.len()));
    }
    Ok(bytes)
}

/// Encode a single message.
pub fn encode_message(msg: &Message) -> Result<Vec<u8>, OscError> {
    finish(&message_packet(msg)?)
}

/// Encode messages into one bundle. `timetag` of `None` means "immediately" (the
/// special value 0:1 from the OSC spec).
///
/// Whether the receiver honours a future timetag is up to the receiver: Resolume is
/// believed to execute on arrival, so timing comes from *when we send*, not from this.
pub fn encode_bundle(messages: &[Message], timetag: Option<OscTime>) -> Result<Vec<u8>, OscError> {
    let content = messages
        .iter()
        .map(message_packet)
        .collect::<Result<Vec<_>, _>>()?;
    let timetag = timetag.unwrap_or(OscTime {
        seconds: 0,
        fractional: 1,
    });
    finish(&OscPacket::Bundle(OscBundle { timetag, content }))
}

const BUNDLE_HEADER: &[u8] = b"#bundle\0";
/// `#bundle\0` plus the 8-byte timetag.
const BUNDLE_PREFIX_LEN: usize = 16;

/// Maximum bundle nesting of a datagram, found without recursion.
///
/// 0 means "not a bundle". Walks the element lists with an explicit stack of
/// `(next_offset, end_offset)` frames. Malformed structure just stops the walk; the real
/// decoder reports the error afterwards. Stops early once the limit is exceeded.
pub(crate) fn bundle_depth(data: &[u8]) -> usize {
    if !data.starts_with(BUNDLE_HEADER) || data.len() < BUNDLE_PREFIX_LEN {
        return 0;
    }
    let mut stack = vec![(BUNDLE_PREFIX_LEN, data.len())];
    let mut deepest = 1;

    while let Some(frame) = stack.last_mut() {
        let (pos, end) = *frame;
        let Some(size_bytes) = data.get(pos..end).and_then(|rest| rest.get(..4)) else {
            stack.pop();
            continue;
        };
        let size = u32::from_be_bytes([size_bytes[0], size_bytes[1], size_bytes[2], size_bytes[3]]);
        let start = pos + 4;
        let Some(elem_end) = usize::try_from(size)
            .ok()
            .and_then(|n| start.checked_add(n))
            .filter(|e| *e <= end)
        else {
            stack.pop();
            continue;
        };
        frame.0 = elem_end;
        let element = &data[start..elem_end];
        if element.starts_with(BUNDLE_HEADER) && element.len() >= BUNDLE_PREFIX_LEN {
            stack.push((start + BUNDLE_PREFIX_LEN, elem_end));
            deepest = deepest.max(stack.len());
            if deepest > MAX_BUNDLE_DEPTH {
                return deepest;
            }
        }
    }
    deepest
}

/// Decode one UDP datagram into its messages (bundles are flattened in order).
///
/// Never panics and never recurses deeper than [`MAX_BUNDLE_DEPTH`]. At most
/// [`MAX_MESSAGES_PER_PACKET`] messages are returned.
pub fn decode_datagram(data: &[u8]) -> Result<Vec<Message>, DecodeError> {
    if data.len() > MAX_UDP_PAYLOAD {
        return Err(DecodeError::TooLarge);
    }
    if bundle_depth(data) > MAX_BUNDLE_DEPTH {
        return Err(DecodeError::TooDeep);
    }
    let (rest, packet) =
        rosc::decoder::decode_udp(data).map_err(|e| DecodeError::Malformed(e.to_string()))?;
    // `rosc` stops at the first bad bundle element and returns what it had. Unread bytes
    // after a bundle mean it was truncated or corrupt. A plain message with trailing bytes
    // is tolerated: some senders pad.
    if !rest.is_empty() && matches!(packet, OscPacket::Bundle(_)) {
        return Err(DecodeError::Malformed(
            "bundle has unreadable trailing data".into(),
        ));
    }
    let mut out = Vec::new();
    flatten(&packet, &mut out);
    Ok(out)
}

fn flatten(packet: &OscPacket, out: &mut Vec<Message>) {
    match packet {
        OscPacket::Message(m) => {
            if out.len() < MAX_MESSAGES_PER_PACKET {
                out.push(Message {
                    address: m.addr.clone(),
                    args: m.args.iter().map(Arg::from).collect(),
                });
            }
        }
        OscPacket::Bundle(b) => {
            for inner in &b.content {
                flatten(inner, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(addr: &str, args: Vec<Arg>) -> Message {
        Message::new(addr, args)
    }

    /// Wrap `inner` in one more bundle level.
    fn nest(inner: &[u8]) -> Vec<u8> {
        let mut out = BUNDLE_HEADER.to_vec();
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        out.extend_from_slice(&u32::try_from(inner.len()).unwrap().to_be_bytes());
        out.extend_from_slice(inner);
        out
    }

    fn nested(levels: usize) -> Vec<u8> {
        let mut data = encode_message(&msg("/x", vec![Arg::Int(1)])).unwrap();
        for _ in 0..levels {
            data = nest(&data);
        }
        data
    }

    #[test]
    fn message_roundtrip_for_every_supported_type() {
        let m = msg(
            "/composition/layers/1/clips/1/connect",
            vec![
                Arg::Int(1),
                Arg::Long(-5),
                Arg::Float(0.25),
                Arg::Double(0.5),
                Arg::Str("hi".into()),
                Arg::Bool(true),
                Arg::Bool(false),
                Arg::Blob(vec![1, 2, 3]),
                Arg::Nil,
            ],
        );
        let bytes = encode_message(&m).unwrap();
        assert_eq!(decode_datagram(&bytes).unwrap(), vec![m]);
    }

    #[test]
    fn bundle_roundtrip_keeps_order() {
        let list = vec![
            msg("/a", vec![]),
            msg("/b", vec![Arg::Int(2)]),
            msg("/c", vec![]),
        ];
        let bytes = encode_bundle(&list, None).unwrap();
        assert_eq!(decode_datagram(&bytes).unwrap(), list);
        let bytes = encode_bundle(
            &list,
            Some(OscTime {
                seconds: 10,
                fractional: 20,
            }),
        )
        .unwrap();
        assert_eq!(decode_datagram(&bytes).unwrap(), list);
    }

    #[test]
    fn empty_bundle_decodes_to_nothing() {
        let bytes = encode_bundle(&[], None).unwrap();
        assert_eq!(decode_datagram(&bytes).unwrap(), vec![]);
    }

    #[test]
    fn encoding_rejects_bad_input() {
        assert!(matches!(
            encode_message(&msg("nope", vec![])),
            Err(OscError::Address(_))
        ));
        assert!(matches!(
            encode_message(&msg("/a", vec![Arg::Unsupported])),
            Err(OscError::UnsupportedArg)
        ));
        assert!(matches!(
            encode_bundle(&[msg("/a", vec![]), msg("/b/", vec![])], None),
            Err(OscError::Address(_))
        ));
        let huge = msg("/a", vec![Arg::Blob(vec![0; MAX_UDP_PAYLOAD])]);
        assert!(matches!(
            encode_message(&huge),
            Err(OscError::PacketTooLarge(_))
        ));
    }

    #[test]
    fn depth_is_measured_correctly() {
        assert_eq!(
            bundle_depth(&encode_message(&msg("/x", vec![])).unwrap()),
            0
        );
        assert_eq!(
            bundle_depth(&encode_bundle(&[msg("/x", vec![])], None).unwrap()),
            1
        );
        assert_eq!(bundle_depth(&nested(0)), 0);
        assert_eq!(bundle_depth(&nested(1)), 1);
        assert_eq!(bundle_depth(&nested(3)), 3);
        assert_eq!(bundle_depth(&[]), 0);
        assert_eq!(bundle_depth(b"#bundle\0\0\0"), 0);
    }

    #[test]
    fn moderate_nesting_decodes() {
        let data = nested(MAX_BUNDLE_DEPTH);
        assert_eq!(
            decode_datagram(&data).unwrap(),
            vec![msg("/x", vec![Arg::Int(1)])]
        );
    }

    #[test]
    fn excessive_nesting_is_refused_without_recursing() {
        assert_eq!(
            decode_datagram(&nested(MAX_BUNDLE_DEPTH + 1)),
            Err(DecodeError::TooDeep)
        );
        // 4000 levels is ~64 KB of headers: would overflow a recursive decoder.
        assert_eq!(decode_datagram(&nested(2500)), Err(DecodeError::TooDeep));
    }

    #[test]
    fn wide_bundles_are_capped() {
        let many: Vec<_> = (0..MAX_MESSAGES_PER_PACKET + 50)
            .map(|_| msg("/n", vec![]))
            .collect();
        let bytes = encode_bundle(&many, None).unwrap();
        assert_eq!(
            decode_datagram(&bytes).unwrap().len(),
            MAX_MESSAGES_PER_PACKET
        );
    }

    #[test]
    fn malformed_input_is_an_error_not_a_panic() {
        for bad in [
            &b""[..],
            b"\xff",
            b"/",
            b"/a\0\0\0",
            b"/a\0\0,i\0\0",
            b"#bundle\0",
            b"#bundle\0\0\0\0\0\0\0\0\x01\xff\xff\xff\xff",
            b"hello world",
        ] {
            assert!(decode_datagram(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn oversized_datagram_is_refused() {
        assert_eq!(
            decode_datagram(&vec![0; MAX_UDP_PAYLOAD + 1]),
            Err(DecodeError::TooLarge)
        );
    }

    #[test]
    fn bundle_element_sizes_that_lie_are_refused() {
        // Element claims 1000 bytes but only 4 follow.
        let mut data = BUNDLE_HEADER.to_vec();
        data.extend_from_slice(&[0; 7]);
        data.push(1);
        data.extend_from_slice(&1000u32.to_be_bytes());
        data.extend_from_slice(b"/a\0\0");
        assert!(decode_datagram(&data).is_err());
        assert!(bundle_depth(&data) <= 1);
    }
}
