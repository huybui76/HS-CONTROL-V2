//! MIDI ports: listing, opening and noticing when a device comes or goes.
//!
//! # Why hot-plug matters
//!
//! Controllers get replugged, USB hubs drop out, a laptop sleeps. A show must survive that:
//! a lost port must never stop the app, and a port that comes back should reconnect on its
//! own so the operator does not have to restart in the middle of a set.
//!
//! [`MidiPorts`] is a *poller*: it lists the system's ports on demand and compares them with
//! what it saw last time, so a caller with a timer can detect changes without the backend
//! needing to support hot-plug notifications (CoreMIDI, ALSA and WinMM all differ).

use std::collections::BTreeSet;

use midir::{MidiInput, MidiOutput, MidiOutputConnection};

use crate::error::MidiError;

/// A port as the system reports it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PortInfo {
    pub name: String,
    /// The backend's stable id, when it offers one (CoreMIDI does).
    pub id: String,
}

/// Snapshot of the system's ports at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortList {
    pub inputs: Vec<PortInfo>,
    pub outputs: Vec<PortInfo>,
}

impl PortList {
    pub fn has_input(&self, name: &str) -> bool {
        self.inputs.iter().any(|p| p.name == name)
    }

    pub fn has_output(&self, name: &str) -> bool {
        self.outputs.iter().any(|p| p.name == name)
    }
}

/// Changes since the previous poll.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortDelta {
    pub inputs_added: Vec<String>,
    pub inputs_removed: Vec<String>,
    pub outputs_added: Vec<String>,
    pub outputs_removed: Vec<String>,
}

impl PortDelta {
    pub fn is_empty(&self) -> bool {
        self.inputs_added.is_empty()
            && self.inputs_removed.is_empty()
            && self.outputs_added.is_empty()
            && self.outputs_removed.is_empty()
    }
}

/// Lists ports and reports what changed between calls.
#[derive(Debug, Default)]
pub struct MidiPorts {
    last: Option<PortList>,
}

impl MidiPorts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read the system's ports now. An error means the MIDI backend itself failed (rare);
    /// an empty list is normal on a machine with no interfaces.
    pub fn list(&self) -> Result<PortList, MidiError> {
        let inputs = {
            let input = MidiInput::new("HS Control").map_err(|e| MidiError::Init(e.to_string()))?;
            input
                .ports()
                .iter()
                .filter_map(|p| {
                    let name = input.port_name(p).ok()?;
                    Some(PortInfo { id: p.id(), name })
                })
                .collect()
        };
        let output = MidiOutput::new("HS Control").map_err(|e| MidiError::Init(e.to_string()))?;
        let outputs = output
            .ports()
            .iter()
            .filter_map(|p| {
                let name = output.port_name(p).ok()?;
                Some(PortInfo { id: p.id(), name })
            })
            .collect();
        Ok(PortList { inputs, outputs })
    }

    /// Read the ports and compare with the previous call. The first call reports every port
    /// as added.
    pub fn poll(&mut self) -> Result<(PortList, PortDelta), MidiError> {
        let now = self.list()?;
        let delta = match &self.last {
            None => PortDelta {
                inputs_added: now.inputs.iter().map(|p| p.name.clone()).collect(),
                outputs_added: now.outputs.iter().map(|p| p.name.clone()).collect(),
                ..PortDelta::default()
            },
            Some(before) => diff(before, &now),
        };
        self.last = Some(now.clone());
        Ok((now, delta))
    }

    /// The last list read, if any.
    pub fn last(&self) -> Option<&PortList> {
        self.last.as_ref()
    }
}

fn names(list: &[PortInfo]) -> BTreeSet<&str> {
    list.iter().map(|p| p.name.as_str()).collect()
}

fn diff(before: &PortList, now: &PortList) -> PortDelta {
    let (old_in, new_in) = (names(&before.inputs), names(&now.inputs));
    let (old_out, new_out) = (names(&before.outputs), names(&now.outputs));
    PortDelta {
        inputs_added: new_in
            .difference(&old_in)
            .map(|s| (*s).to_owned())
            .collect(),
        inputs_removed: old_in
            .difference(&new_in)
            .map(|s| (*s).to_owned())
            .collect(),
        outputs_added: new_out
            .difference(&old_out)
            .map(|s| (*s).to_owned())
            .collect(),
        outputs_removed: old_out
            .difference(&new_out)
            .map(|s| (*s).to_owned())
            .collect(),
    }
}

/// An open MIDI output.
pub struct MidiSender {
    connection: MidiOutputConnection,
    name: String,
}

impl std::fmt::Debug for MidiSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiSender")
            .field("name", &self.name)
            .finish()
    }
}

impl MidiSender {
    /// Open the output whose name matches exactly.
    pub fn open(name: &str) -> Result<Self, MidiError> {
        let output = MidiOutput::new("HS Control").map_err(|e| MidiError::Init(e.to_string()))?;
        let port = output
            .ports()
            .into_iter()
            .find(|p| output.port_name(p).is_ok_and(|n| n == name))
            .ok_or_else(|| MidiError::NoOutput(name.to_owned()))?;
        let connection = output
            .connect(&port, "hs-control")
            .map_err(|e| MidiError::Connect {
                port: name.to_owned(),
                reason: e.to_string(),
            })?;
        Ok(Self {
            connection,
            name: name.to_owned(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Send raw bytes.
    pub fn send(&mut self, bytes: &[u8]) -> Result<(), MidiError> {
        self.connection
            .send(bytes)
            .map_err(|e| MidiError::Send(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> PortInfo {
        PortInfo {
            id: format!("id-{name}"),
            name: name.to_owned(),
        }
    }

    fn list(inputs: &[&str], outputs: &[&str]) -> PortList {
        PortList {
            inputs: inputs.iter().map(|n| info(n)).collect(),
            outputs: outputs.iter().map(|n| info(n)).collect(),
        }
    }

    #[test]
    fn diff_reports_additions_and_removals() {
        let before = list(&["A", "B"], &["X"]);
        let now = list(&["B", "C"], &["X", "Y"]);
        let d = diff(&before, &now);
        assert_eq!(d.inputs_added, ["C"]);
        assert_eq!(d.inputs_removed, ["A"]);
        assert_eq!(d.outputs_added, ["Y"], "Y is new");
        assert!(d.outputs_removed.is_empty(), "X stays");
        assert!(!d.is_empty());
    }

    #[test]
    fn a_second_poll_is_quiet() {
        let before = list(&["A"], &["X"]);
        let d = diff(&before, &before.clone());
        assert!(d.is_empty());
    }

    #[test]
    fn an_unchanged_set_in_a_different_order_is_not_a_change() {
        let before = list(&["A", "B"], &[]);
        let now = list(&["B", "A"], &[]);
        assert!(diff(&before, &now).is_empty(), "order is not a change");
    }

    #[test]
    fn everything_can_vanish_and_come_back() {
        let full = list(&["A"], &["X"]);
        let empty = list(&[], &[]);
        let gone = diff(&full, &empty);
        assert_eq!(gone.inputs_removed, ["A"]);
        assert_eq!(gone.outputs_removed, ["X"]);
        let back = diff(&empty, &full);
        assert_eq!(back.inputs_added, ["A"]);
        assert_eq!(back.outputs_added, ["X"]);
    }

    #[test]
    fn lookups_by_name() {
        let l = list(&["Pads"], &["Lights"]);
        assert!(l.has_input("Pads"));
        assert!(!l.has_input("pads"), "names are exact");
        assert!(l.has_output("Lights"));
        assert!(!l.has_output(""));
    }

    #[test]
    fn a_first_poll_announces_everything() {
        let mut ports = MidiPorts::new();
        assert!(ports.last().is_none());
        // On a machine with no interfaces this still succeeds and is empty.
        let (first, delta) = ports.poll().expect("the MIDI backend should start");
        assert!(ports.last().is_some());
        assert_eq!(delta.inputs_added.len(), first.inputs.len());
        let (_, again) = ports.poll().expect("the MIDI backend should still start");
        assert!(
            again.is_empty(),
            "a second poll with nothing changed must be quiet"
        );
    }

    #[test]
    fn an_unknown_output_is_a_clear_error() {
        match MidiSender::open("no such midi output 12345") {
            Err(MidiError::NoOutput(name)) => assert_eq!(name, "no such midi output 12345"),
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("opened an output that does not exist"),
        }
    }

    #[test]
    fn listing_does_not_fail_without_hardware() {
        let ports = MidiPorts::new();
        let list = ports.list().expect("listing must not fail without devices");
        // Whatever the machine has, the list is consistent with itself.
        assert!(!list.has_input(""));
        for p in &list.inputs {
            assert!(list.has_input(&p.name));
        }
    }
}
