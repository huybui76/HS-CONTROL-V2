//! Tests that need a real audio output device. They are `#[ignore]` so CI machines without
//! audio stay green; run them on a show machine with:
//!
//! ```text
//! cargo nextest run -p hs-audio --run-ignored ignored-only
//! ```
//!
//! Output is audible: a 1 s click track, quiet.

use std::sync::Arc;
use std::time::Duration;

use hs_audio::decode::DecodedAudio;
use hs_audio::mix::{Clip, ClipSpec, Plan};
use hs_audio::output::{devices, AudioOutput, OutputEvent};
use hs_timecode::ShowTime;

fn click_track(rate: u32, seconds: f32) -> Arc<DecodedAudio> {
    let frames = (rate as f32 * seconds) as usize;
    let mut samples = vec![0.0f32; frames];
    // A quiet click every 500 ms.
    let step = (f64::from(rate) * 0.5) as usize;
    let mut at = 0;
    while at < frames {
        samples[at] = 0.2;
        at += step;
    }
    Arc::new(DecodedAudio {
        rate,
        channels: 2,
        samples: samples.iter().flat_map(|v| [*v, *v]).collect(),
    })
}

#[test]
#[ignore = "needs a real audio output device"]
fn the_device_opens_and_starts_where_asked() {
    let out = AudioOutput::open(None, 48_000, 2).expect("no output device");
    eprintln!(
        "device={} rate={} channels={}",
        out.device(),
        out.rate(),
        out.channels()
    );
    assert!(!out.device().is_empty());
    assert!(out.rate() >= 8_000);

    let event = out
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("started event");
    assert!(matches!(event, OutputEvent::Started { .. }));

    let plan = Plan::new(
        out.rate(),
        out.channels(),
        vec![Clip::build(
            click_track(out.rate(), 1.0),
            out.rate(),
            &ClipSpec::default(),
        )
        .unwrap()],
    );
    out.set_plan(plan);
    out.seek(0);
    out.set_silent(false);

    // Let it play; the device clock must advance by roughly the elapsed time.
    std::thread::sleep(Duration::from_millis(500));
    let played = out.played_frames();
    let heard = out.heard_position();
    let rate = f64::from(out.rate());
    eprintln!(
        "played={played} frames ({:.3} s), heard position={heard}, latency={} frames",
        played as f64 / rate,
        out.latency_frames()
    );
    assert!(
        played > out.rate() as u64 / 10,
        "the device barely ran: {played} frames"
    );
    assert!(
        played < out.rate() as u64 * 3,
        "the device ran far too long: {played} frames"
    );
    let elapsed_frames = (out.uptime().as_secs_f64() * rate) as i64;
    // The device clock and the wall clock agree to within 5 %, far tighter than a show needs.
    assert!((i64::try_from(played).unwrap() - elapsed_frames).abs() < elapsed_frames / 20);

    let peak = out.take_peak();
    eprintln!("peak={peak}");
    out.set_silent(true);
    out.close();
}

#[test]
#[ignore = "needs a real audio output device"]
fn seeking_moves_the_device_position() {
    let out = AudioOutput::open(None, 48_000, 2).expect("no output device");
    out.set_plan(Plan::new(
        out.rate(),
        out.channels(),
        vec![Clip::build(
            click_track(out.rate(), 2.0),
            out.rate(),
            &ClipSpec::default(),
        )
        .unwrap()],
    ));
    out.set_silent(false);
    out.seek(i64::from(out.rate()) * 3 / 2); // 1.5 s in
    assert_eq!(out.position(), i64::from(out.rate()) * 3 / 2);
    assert_eq!(out.played_frames(), 0, "a seek restarts the played count");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        out.played_frames() > 0,
        "it must keep playing after the seek"
    );
    out.close();
}

#[test]
#[ignore = "needs a real audio output device"]
fn the_device_list_is_not_empty_on_a_show_machine() {
    let list = devices();
    eprintln!("{} devices", list.len());
    assert!(!list.is_empty(), "no output devices");
    assert!(list.iter().any(|d| d.is_default), "no default device");
}

#[test]
fn the_click_track_builder_is_sane() {
    let a = click_track(48_000, 1.0);
    assert_eq!(a.frames(), 48_000);
    assert_eq!(a.channels, 2);
    assert_eq!(
        a.samples.iter().filter(|v| **v > 0.1).count(),
        4,
        "2 clicks, 2 channels"
    );
    let _ = ShowTime::ZERO;
}
