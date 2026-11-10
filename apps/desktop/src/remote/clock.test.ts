import { describe, expect, it } from 'vitest';
import { RemoteClock, formatCountdown, formatRemaining, formatTimecode } from './clock.js';

const NS_PER_MS = 1e6;

/** A page clock the test drives by hand, in nanoseconds. */
function fakeClock() {
  let now = 0;
  return {
    now: (): number => now,
    advance(ms: number): void {
      now += ms * NS_PER_MS;
    },
  };
}

describe('timecode formatting', () => {
  it('formats the rates a show uses', () => {
    expect(formatTimecode(0, '25')).toBe('00:00:00:00');
    expect(formatTimecode(1_000_000_000, '25')).toBe('00:00:01:00');
    expect(formatTimecode(1_040_000_000, '25')).toBe('00:00:01:01');
    expect(formatTimecode(1_000_000_000, '24')).toBe('00:00:01:00');
    expect(formatTimecode(3_600_000_000_000, '25')).toBe('01:00:00:00');
  });

  it('matches the desktop formatter', () => {
    // The same values the Rust fixtures pin down, so the phone and the control machine never
    // disagree about what second the show is in.
    const cases: [number, string][] = [
      [0, '00:00:00:00'],
      [40_000_000, '00:00:00:01'],
      [1_000_000_000, '00:00:01:00'],
      [61_000_000_000, '00:01:01:00'],
    ];
    for (const [ns, expected] of cases) {
      expect(formatTimecode(ns, '25'), String(ns)).toBe(expected);
    }
  });

  it('never shows a negative or fractional frame', () => {
    expect(formatTimecode(-5, '25')).toBe('00:00:00:00');
    expect(formatTimecode(39_999_999, '25')).toBe('00:00:00:00');
  });

  it('falls back to 25 fps for an unknown rate instead of NaN', () => {
    expect(formatTimecode(1_000_000_000, 'nonsense')).toBe('00:00:01:00');
  });
});

describe('remaining and countdown', () => {
  it('formats a length as minutes and seconds, adding hours only when needed', () => {
    expect(formatRemaining(7_000_000_000)).toBe('0:07');
    expect(formatRemaining(187_000_000_000)).toBe('3:07');
    expect(formatRemaining(3_727_000_000_000)).toBe('1:02:07');
    expect(formatRemaining(-1)).toBe('0:00');
  });

  it('a countdown is negative and keeps the frames', () => {
    expect(formatCountdown(3_120_000_000, '25')).toBe('-00:00:03:03');
  });
});

describe('the clock offset', () => {
  it('shows nothing before an anchor has arrived', () => {
    const p = fakeClock();
    const clock = new RemoteClock({ now: p.now });
    expect(clock.position()).toBeNull();
  });

  it('holds a paused position', () => {
    const p = fakeClock();
    const clock = new RemoteClock({ now: p.now });
    const sent = clock.ping();
    p.advance(1);
    clock.onPong(sent, 1_000_001_000);
    clock.onAnchor({ mono: 1_000_001_000, show: 4_500_000_000, playing: false });
    p.advance(500);
    expect(clock.position()).toBe(4_500_000_000);
  });

  it('advances while playing, from the server reading rather than from arrival', () => {
    const p = fakeClock();
    const clock = new RemoteClock({ now: p.now });
    // A one millisecond round trip: the offset estimate is exact here, so the arithmetic
    // is visible. The page pings, one millisecond passes, the answer comes back.
    const sent = clock.ping();
    const serverAt = 10_000_000_000;
    p.advance(1);
    clock.onPong(sent, serverAt);
    clock.onAnchor({ mono: serverAt + 500_000, show: 2_000_000_000, playing: true });
    // Half a second later the playhead has moved half a second.
    p.advance(500);
    expect(clock.position()).toBe(2_500_000_000);
  });
});

describe('drift under a jittery link', () => {
  /**
   * The DoD asks for under one frame of drift with 0 to 80 ms of jitter over ten minutes.
   * A frame at 25 fps is 40 ms, so the budget is 40 ms. Ten minutes of a show is simulated by
   * stepping the fake clocks rather than waiting.
   */
  it('stays inside one frame over ten minutes with 0 to 80 ms of jitter', () => {
    const page = fakeClock();
    const clock = new RemoteClock({ now: page.now });

    // The two clocks start at different origins and run at very slightly different rates: a
    // real pair of crystals is out by tens of parts per million, which over ten minutes is a
    // few milliseconds. That is drift the estimator has to follow.
    const serverOrigin = 3_600_000 * NS_PER_MS; // an hour of uptime before the page loaded
    const rate = 1.000_02;
    const serverNow = (pageNs: number): number => serverOrigin + pageNs * rate;

    let worst = 0;
    let frame = 0;
    const FRAME = 40 * NS_PER_MS;
    const DURATION_MS = 10 * 60 * 1000;

    // Warm up until the offset is known: until the first pong lands the page has nothing to
    // show, which is correct but not what this test measures.
    while (!clock.offsetKnown) {
      const jitter = ((frame * 37) % 81) * NS_PER_MS;
      frame += 1;
      const sent = clock.ping();
      page.advance(jitter / NS_PER_MS + 1);
      clock.onPong(sent, serverNow(sent + jitter / 2));
    }

    // The show started when the page's own clock read zero, so the truth is the page clock.
    // The server's clock only differs from it by its origin and its slightly different rate.
    for (let t = 0; t < DURATION_MS; t += 100) {
      const jitter = ((frame * 37) % 81) * NS_PER_MS; // 0..80 ms, deterministic
      frame += 1;

      // The anchor was sampled `jitter` ago and has just arrived.
      const sampledAt = page.now() - jitter;
      clock.onAnchor({
        mono: serverNow(sampledAt),
        show: sampledAt,
        playing: true,
      });
      page.advance(100);

      // The page pings from its render loop and the answer takes the same trip.
      const sent = clock.ping();
      page.advance(jitter / NS_PER_MS);
      clock.onPong(sent, serverNow(sent + jitter / 2));

      const shown = clock.position() ?? 0;
      worst = Math.max(worst, Math.abs(shown - page.now()));
    }

    console.log(`drift: worst ${(worst / NS_PER_MS).toFixed(3)} ms over 10 min, jitter 0–80 ms`);
    expect(worst).toBeLessThan(FRAME);
    // And it is not merely lucky at the end: the estimate stayed usable throughout.
    expect(clock.uncertainty()).toBeLessThan(FRAME);
  });

  it('ignores a pong with a non-positive round trip', () => {
    const p = fakeClock();
    const clock = new RemoteClock({ now: p.now });
    // A reading from the future (the echoed value is ahead of our clock) means the round trip
    // computes as zero or negative: the sample is useless, so it is dropped.
    clock.onPong(5_000_000, 2_000);
    expect(clock.offsetKnown).toBe(false);
    const sent = clock.ping();
    p.advance(1);
    clock.onPong(sent, 1_000_000_000);
    expect(clock.offsetKnown).toBe(true);
  });

  it('prefers the sample with the smallest round trip', () => {
    const p = fakeClock();
    const clock = new RemoteClock({ now: p.now });
    // A slow reply: its offset estimate is biased by queueing.
    const slow = clock.ping();
    p.advance(50);
    clock.onPong(slow, 100_000_000);
    const afterSlow = clock.offset;
    expect(clock.offsetRtt).toBeGreaterThan(40 * NS_PER_MS);
    // A fast reply an instant later: better data, adopted outright.
    const fast = clock.ping();
    p.advance(1);
    clock.onPong(fast, 200_000_000);
    expect(clock.offset).not.toBe(afterSlow);
    expect(clock.offsetRtt).toBeLessThanOrEqual(2 * NS_PER_MS);
  });

  it('says when the link has gone quiet', () => {
    const p = fakeClock();
    const clock = new RemoteClock({ now: p.now });
    const sent = clock.ping();
    p.advance(1);
    clock.onPong(sent, 1_000);
    clock.onAnchor({ mono: 1_000, show: 0, playing: true });
    expect(clock.isLive()).toBe(true);
    p.advance(3000);
    expect(clock.isLive()).toBe(false);
  });
});
