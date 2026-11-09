use std::io;
use std::net::SocketAddr;

use thiserror::Error;

use crate::address::AddressError;

#[derive(Debug, Error)]
pub enum OscError {
    #[error("invalid OSC address: {0}")]
    Address(#[from] AddressError),
    #[error("argument type cannot be sent over OSC")]
    UnsupportedArg,
    #[error("packet is {0} bytes, the UDP limit is 65507")]
    PacketTooLarge(usize),
    #[error("cannot encode OSC packet: {0}")]
    Encode(String),
    /// Another program (or another HS Control instance) already uses this UDP port.
    #[error("UDP port {} is already in use ({})", .0.port(), .0)]
    PortInUse(SocketAddr),
    #[error("cannot bind {addr}: {source}")]
    Bind { addr: SocketAddr, source: io::Error },
    #[error("two outputs share the id {0:?}")]
    DuplicateOutput(String),
    #[error("cannot start thread: {0}")]
    Thread(io::Error),
}
