//! Lists the machine's MIDI ports. Ignored by default; useful on a show machine.
#[test]
#[ignore = "reports the machine's MIDI setup"]
fn list_ports() {
    let ports = hs_midi::MidiPorts::new();
    let list = ports.list().expect("midi backend");
    eprintln!(
        "inputs: {:?}",
        list.inputs.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
    eprintln!(
        "outputs: {:?}",
        list.outputs.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
}
