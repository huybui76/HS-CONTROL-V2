use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::Ordering;
use std::time::Duration;

use resolume_sim::{Sim, SimConfig};
use rosc::{encoder, OscBundle, OscMessage, OscPacket, OscTime, OscType};

const WAIT: Duration = Duration::from_secs(2);

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn sender() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").unwrap()
}

fn message(addr: &str, args: Vec<OscType>) -> OscPacket {
    OscPacket::Message(OscMessage {
        addr: addr.into(),
        args,
    })
}

#[test]
fn receives_a_clip_connect_message() {
    let sim = Sim::start(SimConfig::new(loopback())).unwrap();
    let pkt = message(
        "/composition/layers/1/clips/1/connect",
        vec![OscType::Int(1)],
    );
    sender()
        .send_to(&encoder::encode(&pkt).unwrap(), sim.local_addr())
        .unwrap();

    let rec = sim.recv_timeout(WAIT).expect("message");
    assert_eq!(rec.addr, "/composition/layers/1/clips/1/connect");
    assert_eq!(rec.args, vec![serde_json::json!(1)]);
}

#[test]
fn preserves_order_and_flattens_bundles() {
    let sim = Sim::start(SimConfig::new(loopback())).unwrap();
    let bundle = OscPacket::Bundle(OscBundle {
        timetag: OscTime {
            seconds: 0,
            fractional: 1,
        },
        content: vec![
            message("/a", vec![OscType::Float(0.5)]),
            message("/b", vec![OscType::String("x".into()), OscType::Bool(true)]),
        ],
    });
    let tx = sender();
    tx.send_to(&encoder::encode(&bundle).unwrap(), sim.local_addr())
        .unwrap();
    tx.send_to(
        &encoder::encode(&message("/c", vec![])).unwrap(),
        sim.local_addr(),
    )
    .unwrap();

    let got = sim.collect(3, WAIT);
    let addrs: Vec<_> = got.iter().map(|r| r.addr.as_str()).collect();
    assert_eq!(addrs, ["/a", "/b", "/c"]);
    assert_eq!(got[0].args, vec![serde_json::json!(0.5)]);
    assert_eq!(
        got[1].args,
        vec![serde_json::json!("x"), serde_json::json!(true)]
    );
}

#[test]
fn arrival_times_are_monotonic() {
    let sim = Sim::start(SimConfig::new(loopback())).unwrap();
    let tx = sender();
    for i in 0..50 {
        let pkt = message("/n", vec![OscType::Int(i)]);
        tx.send_to(&encoder::encode(&pkt).unwrap(), sim.local_addr())
            .unwrap();
    }
    let got = sim.collect(50, WAIT);
    assert_eq!(got.len(), 50);
    assert!(got.windows(2).all(|w| w[0].recv_ns <= w[1].recv_ns));
}

#[test]
fn garbage_is_counted_and_does_not_stop_the_sim() {
    let sim = Sim::start(SimConfig::new(loopback())).unwrap();
    let stats = sim.stats();
    let tx = sender();
    for len in [0usize, 1, 3, 17, 255] {
        tx.send_to(&vec![0xFF; len], sim.local_addr()).unwrap();
    }
    tx.send_to(
        &encoder::encode(&message("/ok", vec![])).unwrap(),
        sim.local_addr(),
    )
    .unwrap();

    assert_eq!(sim.recv_timeout(WAIT).expect("valid message").addr, "/ok");
    assert!(stats.malformed.load(Ordering::Relaxed) >= 4);
}

#[test]
fn echoes_feedback_to_reply_address() {
    let feedback = UdpSocket::bind("127.0.0.1:0").unwrap();
    feedback.set_read_timeout(Some(WAIT)).unwrap();
    let mut cfg = SimConfig::new(loopback());
    cfg.reply_to = Some(feedback.local_addr().unwrap());
    let sim = Sim::start(cfg).unwrap();

    let bytes = encoder::encode(&message("/echo", vec![OscType::Int(7)])).unwrap();
    sender().send_to(&bytes, sim.local_addr()).unwrap();

    let mut buf = [0u8; 512];
    let (n, _) = feedback.recv_from(&mut buf).expect("feedback");
    assert_eq!(&buf[..n], bytes.as_slice());
}

#[test]
fn writes_jsonl_file() {
    let dir = std::env::temp_dir().join(format!("resolume-sim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.jsonl");
    let mut cfg = SimConfig::new(loopback());
    cfg.jsonl = Some(path.clone());
    let sim = Sim::start(cfg).unwrap();
    let pkt = message(
        "/composition/layers/1/clips/2/connect",
        vec![OscType::Int(1)],
    );
    sender()
        .send_to(&encoder::encode(&pkt).unwrap(), sim.local_addr())
        .unwrap();
    sim.recv_timeout(WAIT).expect("message");
    sim.stop();

    let text = std::fs::read_to_string(&path).unwrap();
    let line: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(line["addr"], "/composition/layers/1/clips/2/connect");
    assert_eq!(line["args"][0], 1);
    assert!(line["recv_ns"].is_u64());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn binding_a_busy_port_fails_cleanly() {
    let first = Sim::start(SimConfig::new(loopback())).unwrap();
    let second = Sim::start(SimConfig::new(first.local_addr()));
    assert!(second.is_err());
}
