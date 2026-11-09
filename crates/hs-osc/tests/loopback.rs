//! Output pool + listener against real UDP sockets on loopback.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use hs_clock::{Clock, FakeClock, InternalClock, MonoTime};
use hs_osc::{
    codec, curve_from_values, Arg, ListenerConfig, Liveness, Message, OscError, OscListener,
    OscOutputPool, OutputConfig, OutputId, OutputState, Target,
};
use hs_timecode::ShowTime;
use resolume_sim::{Sim, SimConfig};

const WAIT: Duration = Duration::from_secs(2);

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn sim() -> Sim {
    Sim::start(SimConfig::new(loopback())).unwrap()
}

fn pool_for(sims: &[&Sim]) -> OscOutputPool {
    let pool = OscOutputPool::new();
    let configs = sims
        .iter()
        .enumerate()
        .map(|(i, s)| {
            OutputConfig::new(
                format!("o{i}"),
                format!("Out {i}"),
                "127.0.0.1",
                s.local_addr().port(),
            )
        })
        .collect();
    pool.configure(configs).unwrap();
    pool
}

fn listener() -> OscListener {
    OscListener::start(
        ListenerConfig::new(loopback()),
        Arc::new(InternalClock::new()),
    )
    .unwrap()
}

fn msg(addr: &str, args: Vec<Arg>) -> Message {
    Message::new(addr, args)
}

fn send_raw(to: SocketAddr, bytes: &[u8]) {
    UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .send_to(bytes, to)
        .unwrap();
}

// ---------------------------------------------------------------- output pool

#[test]
fn pool_delivers_a_clip_connect_to_resolume_sim() {
    let sim = sim();
    let pool = pool_for(&[&sim]);
    let m = msg("/composition/layers/1/clips/1/connect", vec![Arg::Int(1)]);
    let report = pool.send_message(&Target::All, &m).unwrap();
    assert_eq!(report.sent, 1);
    assert!(report.all_ok());

    let rec = sim.recv_timeout(WAIT).expect("delivered");
    assert_eq!(rec.addr, "/composition/layers/1/clips/1/connect");
    assert_eq!(rec.args, vec![serde_json::json!(1)]);
}

#[test]
fn pool_fans_out_to_every_enabled_output() {
    let (a, b, c) = (sim(), sim(), sim());
    let pool = OscOutputPool::new();
    let mut cfgs: Vec<_> = [&a, &b, &c]
        .iter()
        .enumerate()
        .map(|(i, s)| OutputConfig::new(format!("o{i}"), "x", "127.0.0.1", s.local_addr().port()))
        .collect();
    cfgs[2].enabled = false;
    pool.configure(cfgs).unwrap();

    let report = pool.send_message(&Target::All, &msg("/x", vec![])).unwrap();
    assert_eq!((report.sent, report.disabled), (2, 0));
    assert!(a.recv_timeout(WAIT).is_some());
    assert!(b.recv_timeout(WAIT).is_some());
    assert!(c.recv_timeout(Duration::from_millis(150)).is_none());
}

#[test]
fn pool_targets_specific_outputs_and_reports_the_rest() {
    let (a, b) = (sim(), sim());
    let pool = pool_for(&[&a, &b]);
    let target = Target::Only(vec![OutputId::new("o1"), OutputId::new("ghost")]);
    let report = pool.send_message(&target, &msg("/x", vec![])).unwrap();
    assert_eq!(report.sent, 1);
    assert_eq!(report.unknown, vec![OutputId::new("ghost")]);
    assert!(!report.all_ok());
    assert!(b.recv_timeout(WAIT).is_some());
    assert!(a.recv_timeout(Duration::from_millis(150)).is_none());
}

#[test]
fn an_explicitly_targeted_disabled_output_is_reported() {
    let a = sim();
    let pool = OscOutputPool::new();
    let mut cfg = OutputConfig::new("o0", "x", "127.0.0.1", a.local_addr().port());
    cfg.enabled = false;
    pool.configure(vec![cfg]).unwrap();
    let report = pool
        .send_message(&Target::Only(vec![OutputId::new("o0")]), &msg("/x", vec![]))
        .unwrap();
    assert_eq!((report.sent, report.disabled), (0, 1));
    assert_eq!(pool.status()[0].state, OutputState::Disabled);
}

#[test]
fn bundles_arrive_as_individual_messages_in_order() {
    let sim = sim();
    let pool = pool_for(&[&sim]);
    let list = vec![
        msg("/a", vec![]),
        msg("/b", vec![Arg::Int(2)]),
        msg("/c", vec![]),
    ];
    pool.send_bundle(&Target::All, &list, None).unwrap();
    let got: Vec<_> = sim.collect(3, WAIT).into_iter().map(|r| r.addr).collect();
    assert_eq!(got, ["/a", "/b", "/c"]);
}

#[test]
fn bad_outputs_are_isolated_not_fatal() {
    let good = sim();
    let pool = OscOutputPool::new();
    pool.configure(vec![
        OutputConfig::new("bad-host", "x", "no-such-host.invalid", 7001),
        OutputConfig::new("bad-port", "x", "127.0.0.1", 0),
        OutputConfig::new("empty", "x", "  ", 7001),
        OutputConfig::new("good", "x", "127.0.0.1", good.local_addr().port()),
    ])
    .unwrap();

    let report = pool.send_message(&Target::All, &msg("/x", vec![])).unwrap();
    assert_eq!((report.sent, report.failed), (1, 3));
    assert!(good.recv_timeout(WAIT).is_some());

    let status = pool.status();
    assert_eq!(status.len(), 4);
    for s in &status[..3] {
        assert!(matches!(s.state, OutputState::Unavailable(_)), "{s:?}");
        assert!(s.last_error.is_some());
        assert_eq!(s.errors, 1);
    }
    assert_eq!(status[3].state, OutputState::Ready);
    assert_eq!(status[3].sent, 1);
    assert!(status[3].bytes > 0);
}

#[test]
fn duplicate_ids_are_rejected_and_nothing_changes() {
    let a = sim();
    let pool = pool_for(&[&a]);
    let port = a.local_addr().port();
    let err = pool
        .configure(vec![
            OutputConfig::new("same", "x", "127.0.0.1", port),
            OutputConfig::new("same", "y", "127.0.0.1", port),
        ])
        .unwrap_err();
    assert!(matches!(err, OscError::DuplicateOutput(_)));
    assert_eq!(pool.len(), 1, "old configuration stays");
    assert!(!pool.is_empty());
}

#[test]
fn an_empty_pool_sends_to_nobody() {
    let pool = OscOutputPool::new();
    assert!(pool.is_empty());
    let report = pool.send_message(&Target::All, &msg("/x", vec![])).unwrap();
    assert_eq!(report, Default::default());
    assert!(report.all_ok());
}

#[test]
fn invalid_messages_are_refused_before_touching_the_network() {
    let sim = sim();
    let pool = pool_for(&[&sim]);
    assert!(pool
        .send_message(&Target::All, &msg("no-slash", vec![]))
        .is_err());
    assert!(sim.recv_timeout(Duration::from_millis(100)).is_none());
    assert_eq!(pool.status()[0].sent, 0);
}

#[test]
fn sending_to_a_closed_port_never_blocks_or_panics() {
    // Bind then drop to learn a port nobody is listening on.
    let port = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let pool = OscOutputPool::new();
    pool.configure(vec![OutputConfig::new("o", "x", "127.0.0.1", port)])
        .unwrap();
    let start = std::time::Instant::now();
    for _ in 0..200 {
        let _ = pool.send_message(&Target::All, &msg("/x", vec![])).unwrap();
    }
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn sending_never_blocks_even_when_flooding() {
    let sim = sim();
    let pool = pool_for(&[&sim]);
    let m = msg("/flood", vec![Arg::Blob(vec![0; 1200])]);
    let start = std::time::Instant::now();
    let mut ok = 0usize;
    for _ in 0..20_000 {
        let r = pool.send_message(&Target::All, &m).unwrap();
        ok += r.sent;
    }
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "send loop stalled"
    );
    assert!(ok > 0);
    let st = &pool.status()[0];
    assert_eq!(st.sent as usize, ok);
}

// ------------------------------------------------------------------ listener

#[test]
fn listener_receives_and_timestamps_with_the_given_clock() {
    let clock = FakeClock::new();
    clock.advance_nanos(12_345);
    let l = OscListener::start(ListenerConfig::new(loopback()), Arc::new(clock.clone())).unwrap();
    let bytes = codec::encode_message(&msg(
        "/composition/layers/1/clips/2/connect",
        vec![Arg::Int(1)],
    ))
    .unwrap();
    send_raw(l.local_addr(), &bytes);

    let ev = l.events().recv_timeout(WAIT).expect("event");
    assert_eq!(ev.address, "/composition/layers/1/clips/2/connect");
    assert_eq!(ev.args, vec![Arg::Int(1)]);
    assert_eq!(ev.recv, MonoTime::from_nanos(12_345));
    assert!(ev.src.ip().is_loopback());
    assert_eq!(l.stats().messages.load(Ordering::Relaxed), 1);
}

#[test]
fn a_pool_can_talk_to_a_listener() {
    let l = listener();
    let pool = OscOutputPool::new();
    pool.configure(vec![OutputConfig::new(
        "o",
        "x",
        "127.0.0.1",
        l.local_addr().port(),
    )])
    .unwrap();
    pool.send_message(&Target::All, &msg("/hs/play", vec![]))
        .unwrap();
    assert_eq!(l.events().recv_timeout(WAIT).unwrap().address, "/hs/play");
}

#[test]
fn a_busy_port_is_a_clear_error_and_the_first_owner_keeps_working() {
    let first = listener();
    let err = OscListener::start(
        ListenerConfig::new(first.local_addr()),
        Arc::new(InternalClock::new()),
    )
    .unwrap_err();
    assert!(
        matches!(err, OscError::PortInUse(a) if a == first.local_addr()),
        "{err}"
    );
    assert!(err.to_string().contains("already in use"));

    send_raw(
        first.local_addr(),
        &codec::encode_message(&msg("/ok", vec![])).unwrap(),
    );
    assert_eq!(first.events().recv_timeout(WAIT).unwrap().address, "/ok");
}

#[test]
fn dropping_the_listener_frees_the_port() {
    let l = listener();
    let addr = l.local_addr();
    l.stop();
    OscListener::start(ListenerConfig::new(addr), Arc::new(InternalClock::new()))
        .unwrap()
        .stop();
}

/// DoD: 10,000 random packets must not crash or wedge the listener.
#[test]
fn ten_thousand_garbage_packets_do_not_disturb_the_listener() {
    let l = listener();
    let stats = l.stats();
    let tx = UdpSocket::bind("127.0.0.1:0").unwrap();

    // Deterministic xorshift so a failure is reproducible.
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in 0..10_000u32 {
        let len = (next() % 200) as usize;
        let mut buf: Vec<u8> = (0..len).map(|_| (next() & 0xFF) as u8).collect();
        // Make some of them look almost like OSC to reach deeper parser paths.
        match i % 4 {
            0 => buf
                .splice(0..0, b"/a\0\0,ifs\0\0\0".iter().copied())
                .for_each(drop),
            1 => buf
                .splice(0..0, b"#bundle\0".iter().copied())
                .for_each(drop),
            _ => {}
        }
        tx.send_to(&buf, l.local_addr()).unwrap();
        // Pace lightly so loopback does not overflow the kernel buffer.
        if i % 64 == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    // Drain, then prove it still works.
    std::thread::sleep(Duration::from_millis(300));
    while l.events().try_recv().is_ok() {}
    send_raw(
        l.local_addr(),
        &codec::encode_message(&msg("/still/alive", vec![])).unwrap(),
    );
    loop {
        let ev = l.events().recv_timeout(WAIT).expect("listener wedged");
        if ev.address == "/still/alive" {
            break;
        }
    }
    assert!(
        stats.datagrams.load(Ordering::Relaxed) > 9_000,
        "kernel dropped too many"
    );
    assert!(stats.malformed.load(Ordering::Relaxed) > 5_000);
    assert_eq!(stats.panics.load(Ordering::Relaxed), 0);
}

#[test]
fn hostile_bundles_are_counted_and_survived() {
    let l = listener();
    let stats = l.stats();

    // 400 nested bundle headers (~8 KB, under macOS's 9216-byte loopback datagram limit):
    // far beyond MAX_BUNDLE_DEPTH, so it proves the guard without needing a huge packet.
    let mut data = codec::encode_message(&msg("/x", vec![])).unwrap();
    for _ in 0..400 {
        let mut outer = b"#bundle\0\0\0\0\0\0\0\0\x01".to_vec();
        outer.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        outer.extend_from_slice(&data);
        data = outer;
    }
    send_raw(l.local_addr(), &data);
    // Not OSC at all. (The TooLarge path, >65507 bytes, cannot be sent over UDP; it is
    // covered by a unit test in codec.rs.)
    send_raw(l.local_addr(), &vec![b'#'; 9_000]);

    send_raw(
        l.local_addr(),
        &codec::encode_message(&msg("/after", vec![])).unwrap(),
    );
    assert_eq!(l.events().recv_timeout(WAIT).unwrap().address, "/after");
    assert!(stats.too_deep.load(Ordering::Relaxed) >= 1);
    assert!(stats.malformed.load(Ordering::Relaxed) >= 2);
}

#[test]
fn a_slow_consumer_makes_the_listener_drop_new_messages_not_block() {
    let cfg = ListenerConfig {
        bind: loopback(),
        channel_capacity: 8,
    };
    let l = OscListener::start(cfg, Arc::new(InternalClock::new())).unwrap();
    let stats = l.stats();
    let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
    let bytes = codec::encode_message(&msg("/n", vec![])).unwrap();
    for _ in 0..100 {
        tx.send_to(&bytes, l.local_addr()).unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(l.events().len(), 8);
    assert!(stats.dropped.load(Ordering::Relaxed) >= 50);
    // The oldest messages are the ones kept.
    assert_eq!(l.events().recv_timeout(WAIT).unwrap().address, "/n");
}

#[test]
fn bundles_from_the_network_arrive_in_order() {
    let l = listener();
    let list = vec![msg("/1", vec![]), msg("/2", vec![]), msg("/3", vec![])];
    send_raw(l.local_addr(), &codec::encode_bundle(&list, None).unwrap());
    let got: Vec<_> = (0..3)
        .map(|_| l.events().recv_timeout(WAIT).unwrap().address)
        .collect();
    assert_eq!(got, ["/1", "/2", "/3"]);
}

// ----------------------------------------------------------------- learn mode

#[test]
fn learn_ranks_the_fader_that_moved() {
    let l = listener();
    let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
    let send = |addr: &str, arg: Arg| {
        tx.send_to(
            &codec::encode_message(&msg(addr, vec![arg])).unwrap(),
            l.local_addr(),
        )
        .unwrap();
    };
    send("/before/learn", Arg::Int(1));
    std::thread::sleep(Duration::from_millis(50));

    assert!(!l.is_learning());
    l.start_learn();
    assert!(l.is_learning());
    for i in 0..20 {
        send(
            "/composition/layers/2/video/opacity",
            Arg::Float(i as f32 / 20.0),
        );
        send("/composition/layers/1/clips/1/connect", Arg::Int(1));
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(150));

    let snap = l.learn_snapshot();
    assert_eq!(snap[0].address, "/composition/layers/2/video/opacity");
    assert!(snap[0].looks_continuous());
    let ranked = l.stop_learn();
    assert!(!l.is_learning());
    assert_eq!(
        ranked.len(),
        2,
        "/before/learn must not be included: {ranked:?}"
    );
    assert_eq!(ranked[0].count, 20);

    // After stopping, new traffic is not collected.
    send("/after/stop", Arg::Int(1));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(l.learn_snapshot().len(), 2);

    // A recorded fader move becomes a curve.
    let curve = curve_from_values(&ranked[0].values, 100);
    assert!(curve.len() >= 2);
    assert_eq!(curve[0].at, ShowTime::ZERO);
    assert!(curve.last().unwrap().value > curve[0].value);

    // Restarting clears the previous session.
    l.start_learn();
    assert!(l.learn_snapshot().is_empty());
}

// ------------------------------------------------------------------- liveness

#[test]
fn liveness_follows_incoming_traffic() {
    let clock = FakeClock::new();
    let l = OscListener::start(ListenerConfig::new(loopback()), Arc::new(clock.clone())).unwrap();
    let ip = "127.0.0.1".parse().unwrap();
    let timeout = ShowTime::from_secs(2);

    assert_eq!(l.liveness_of(ip, clock.now(), timeout), Liveness::Never);
    assert_eq!(l.liveness_summary(clock.now(), timeout), (0, 0));

    send_raw(
        l.local_addr(),
        &codec::encode_message(&msg("/x", vec![])).unwrap(),
    );
    l.events().recv_timeout(WAIT).unwrap();
    assert_eq!(l.liveness_of(ip, clock.now(), timeout), Liveness::Alive);
    assert_eq!(l.liveness_summary(clock.now(), timeout), (1, 1));

    clock.advance(Duration::from_secs(3));
    assert_eq!(l.liveness_of(ip, clock.now(), timeout), Liveness::Stale);
    assert_eq!(l.liveness_summary(clock.now(), timeout), (0, 1));

    // Even garbage proves the peer is there.
    send_raw(l.local_addr(), b"junk");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(l.liveness_of(ip, clock.now(), timeout), Liveness::Alive);
}

#[test]
fn binding_an_address_this_machine_does_not_own_is_a_bind_error() {
    // 203.0.113.0/24 is reserved for documentation and is never assigned locally.
    let cfg = ListenerConfig::new("203.0.113.7:0".parse().unwrap());
    let err = OscListener::start(cfg, Arc::new(InternalClock::new())).unwrap_err();
    assert!(matches!(err, OscError::Bind { .. }), "{err}");
    assert!(err.to_string().contains("203.0.113.7"));
}

#[test]
fn an_invalid_message_inside_a_bundle_refuses_the_whole_bundle() {
    let sim = sim();
    let pool = pool_for(&[&sim]);
    let list = vec![msg("/ok", vec![]), msg("/bad/", vec![])];
    assert!(pool.send_bundle(&Target::All, &list, None).is_err());
    assert!(sim.recv_timeout(Duration::from_millis(100)).is_none());
}
