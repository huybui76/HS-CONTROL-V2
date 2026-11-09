//! OSC remote control of the app itself, in our own `/hs/` namespace:
//!
//! | Address | Arguments | Meaning |
//! |---|---|---|
//! | `/hs/play` | none | play |
//! | `/hs/pause` | none | pause |
//! | `/hs/stop` | none | stop and return to the start |
//! | `/hs/jump` | `s` folder id, `i` frame | jump to a frame of a folder |

use crate::arg::Arg;

/// A command received over OSC. `frame` is a frame number at the project's frame rate;
/// the engine converts it with the project's [`hs_timecode::Fps`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCommand {
    Play,
    Pause,
    Stop,
    Jump { folder: String, frame: i64 },
}

/// Read a `/hs/...` message. Anything else, or a malformed `/hs/` message, gives `None`.
pub fn parse_command(address: &str, args: &[Arg]) -> Option<RemoteCommand> {
    match (address, args) {
        ("/hs/play", []) => Some(RemoteCommand::Play),
        ("/hs/pause", []) => Some(RemoteCommand::Pause),
        ("/hs/stop", []) => Some(RemoteCommand::Stop),
        ("/hs/jump", [Arg::Str(folder), frame]) if !folder.is_empty() => {
            let frame = match frame {
                Arg::Int(v) => i64::from(*v),
                Arg::Long(v) => *v,
                _ => return None,
            };
            if frame < 0 {
                return None;
            }
            Some(RemoteCommand::Jump {
                folder: folder.clone(),
                frame,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_four_commands() {
        assert_eq!(parse_command("/hs/play", &[]), Some(RemoteCommand::Play));
        assert_eq!(parse_command("/hs/pause", &[]), Some(RemoteCommand::Pause));
        assert_eq!(parse_command("/hs/stop", &[]), Some(RemoteCommand::Stop));
        assert_eq!(
            parse_command("/hs/jump", &[Arg::Str("PZH_Z19M".into()), Arg::Int(120)]),
            Some(RemoteCommand::Jump {
                folder: "PZH_Z19M".into(),
                frame: 120
            })
        );
        assert_eq!(
            parse_command("/hs/jump", &[Arg::Str("A".into()), Arg::Long(7)]),
            Some(RemoteCommand::Jump {
                folder: "A".into(),
                frame: 7
            })
        );
    }

    #[test]
    fn rejects_anything_else() {
        let s = || Arg::Str("A".into());
        for (addr, args) in [
            ("/hs/play", vec![Arg::Int(1)]),
            ("/hs/jump", vec![]),
            ("/hs/jump", vec![s()]),
            ("/hs/jump", vec![s(), Arg::Float(1.0)]),
            ("/hs/jump", vec![s(), Arg::Int(-1)]),
            ("/hs/jump", vec![Arg::Str(String::new()), Arg::Int(1)]),
            ("/hs/jump", vec![Arg::Int(1), s()]),
            ("/hs/jump", vec![s(), Arg::Int(1), Arg::Int(2)]),
            ("/hs/unknown", vec![]),
            ("/hs", vec![]),
            ("/play", vec![]),
            ("/HS/play", vec![]),
        ] {
            assert_eq!(parse_command(addr, &args), None, "{addr} {args:?}");
        }
    }
}
