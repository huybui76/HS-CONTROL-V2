use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("cannot read the audio file: {0}")]
    Read(String),
    #[error("this audio format or codec is not supported: {0}")]
    Unsupported(String),
    #[error("the audio file is damaged: {0}")]
    Decode(String),
    #[error("the audio file has no channels")]
    NoChannels,
    #[error("the audio file's sample rate is unknown")]
    NoSampleRate,
    #[error("the audio file is longer than this app supports")]
    TooLong,
    #[error("no audio output device is available: {0}")]
    NoDevice(String),
    #[error("cannot open the audio output device: {0}")]
    Device(String),
    #[error("the audio output device was lost")]
    DeviceLost,
}
