use thiserror::Error;

#[derive(Debug, Error)]
pub enum LtcError {
    #[error("no audio input device is available: {0}")]
    NoDevice(String),
    #[error("cannot open the audio input: {0}")]
    Device(String),
    #[error("input has {channels} channel(s), channel {channel} was requested")]
    NoChannel { channel: usize, channels: usize },
    #[error("cannot start the decode thread: {0}")]
    Thread(std::io::Error),
}
