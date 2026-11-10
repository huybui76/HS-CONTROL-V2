use thiserror::Error;

#[derive(Debug, Error)]
pub enum MidiError {
    #[error("cannot start the MIDI system: {0}")]
    Init(String),
    #[error("no MIDI input named {0:?}")]
    NoInput(String),
    #[error("no MIDI output named {0:?}")]
    NoOutput(String),
    #[error("cannot connect to MIDI port {port:?}: {reason}")]
    Connect { port: String, reason: String },
    #[error("cannot send MIDI: {0}")]
    Send(String),
}
