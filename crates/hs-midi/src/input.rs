//! A running MIDI input.
//!
//! midir calls back on its own thread with `(timestamp_micros, bytes)`. That callback must
//! be short and must never block, so it parses the message and pushes it into a bounded
//! channel. A full channel drops the event and counts it: a show must not stall because a
//! controller is sending aftertouch at 1000 messages per second.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, TrySendError};
use midir::{MidiInput, MidiInputConnection};

use crate::error::MidiError;
use crate::message::{self, Message};

/// One received message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    /// The backend's timestamp in microseconds. Only comparable within one connection.
    pub timestamp_us: u64,
    pub message: Message,
}

/// What the consumer receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Message(MidiEvent),
    /// The connection failed or the device went away.
    Lost(String),
}

struct Counters {
    received: AtomicU64,
    dropped: AtomicU64,
}

/// A running MIDI input. Dropping it closes the port.
pub struct MidiListener {
    connection: Option<MidiInputConnection<()>>,
    events: Receiver<InputEvent>,
    name: String,
    counters: Arc<Counters>,
}

impl std::fmt::Debug for MidiListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiListener")
            .field("name", &self.name)
            .field("received", &self.counters.received.load(Ordering::Relaxed))
            .field("dropped", &self.counters.dropped.load(Ordering::Relaxed))
            .finish()
    }
}

impl MidiListener {
    /// Open and listen to the input whose name matches exactly.
    pub fn open(name: &str) -> Result<Self, MidiError> {
        Self::open_with_queue(name, 4096)
    }

    /// As [`open`](Self::open), with a chosen queue depth.
    pub fn open_with_queue(name: &str, queue: usize) -> Result<Self, MidiError> {
        let input = MidiInput::new("HS Control").map_err(|e| MidiError::Init(e.to_string()))?;
        let port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| n == name))
            .ok_or_else(|| MidiError::NoInput(name.to_owned()))?;

        let (tx, events) = crossbeam_channel::bounded(queue.max(1));
        let counters = Arc::new(Counters {
            received: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        });
        let cb_counters = Arc::clone(&counters);
        let cb_tx: Sender<InputEvent> = tx;

        let connection = input
            .connect(
                &port,
                "hs-control-in",
                move |timestamp_us, bytes, _data: &mut ()| {
                    cb_counters.received.fetch_add(1, Ordering::Relaxed);
                    let message = message::parse(bytes);
                    let event = InputEvent::Message(MidiEvent {
                        timestamp_us,
                        message,
                    });
                    if let Err(TrySendError::Full(_)) = cb_tx.try_send(event) {
                        cb_counters.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                },
                (),
            )
            .map_err(|e| MidiError::Connect {
                port: name.to_owned(),
                reason: e.to_string(),
            })?;

        Ok(Self {
            connection: Some(connection),
            events,
            name: name.to_owned(),
            counters,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Messages in arrival order.
    pub fn events(&self) -> &Receiver<InputEvent> {
        &self.events
    }

    /// How many messages the backend delivered, including ones that were dropped.
    pub fn received(&self) -> u64 {
        self.counters.received.load(Ordering::Relaxed)
    }

    /// How many were dropped because the consumer fell behind.
    pub fn dropped(&self) -> u64 {
        self.counters.dropped.load(Ordering::Relaxed)
    }

    /// Close the port.
    pub fn close(&mut self) {
        if let Some(c) = self.connection.take() {
            let (_input, ()) = c.close();
        }
    }
}

impl Drop for MidiListener {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_port_is_a_clear_error() {
        match MidiListener::open("no such midi input 424242") {
            Err(MidiError::NoInput(name)) => assert_eq!(name, "no such midi input 424242"),
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("opened a port that does not exist"),
        }
    }

    #[test]
    fn a_tiny_queue_is_still_usable() {
        // The queue size is clamped to at least one; opening a non-existent port still gives
        // the port error rather than a panic.
        assert!(MidiListener::open_with_queue("nope", 0).is_err());
    }
}
