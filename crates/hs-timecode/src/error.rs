use thiserror::Error;

/// Everything that can go wrong when building, parsing or converting a timecode.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TimecodeError {
    /// A field is larger than the frame rate allows (e.g. frame 30 at 30 fps).
    #[error("{field} {value} is out of range (max {max})")]
    FieldOutOfRange {
        field: &'static str,
        value: u64,
        max: u64,
    },
    /// Drop-frame label that does not exist (`MM:00;00` and `MM:00;01` unless MM is a multiple of 10).
    #[error("this label is skipped in drop-frame timecode")]
    DroppedFrame,
    /// The timecode's drop flag does not match the frame rate it is converted with.
    #[error("timecode drop flag does not match the frame rate")]
    DropMismatch,
    /// The value does not fit the target integer type.
    #[error("value out of representable range")]
    Overflow,
    /// The text is not a timecode.
    #[error("invalid timecode text: {0}")]
    Syntax(&'static str),
}
