// The remote's clock.
//
// The page has to show the playhead at 60 fps while the server only sends a reading ten times
// a second, over Wi-Fi that jitters. Two separate problems:
//
//   * **Rate.** Extrapolate between readings instead of stepping when one arrives.
//   * **Offset.** The server's monotonic clock has its own origin (machine start) and the
//     page's has another (page load). They also run at slightly different rates.
//
// Extrapolating from "when the message arrived" would inherit the network jitter as visible
// wobble. Instead the message carries the server's own reading of the instant its `show`
// position was sampled, and the page converts that reading into its own timebase:
//
//     anchorLocal = anchor.mono - offset
//     position(t) = anchor.show + (t - anchorLocal)   while playing
//
// `offset` is estimated NTP-style: `ping` carries the client's reading, `pong` echoes it and
// returns the server's. The reading with the smallest round trip wins, because its queueing
// delay is the smallest, and a slow filter follows long-term drift without letting a single
// spike move the picture. Because the anchor is re-based on every message, errors cannot
// accumulate: a wrong estimate costs a bounded wobble, never a growing drift.

/**
 * A reading of the playback anchor, as sent by the server.
 * @typedef {Object} Anchor
 * @property {number} mono  the server's monotonic reading, nanoseconds
 * @property {number} show  the show position at that reading, nanoseconds
 * @property {boolean} playing
 */

/** Nanoseconds in a millisecond. Positions are integers of nanoseconds. */
const NS_PER_MS = 1e6;

/**
 * The estimate that matters: how far the server's clock is ahead of ours.
 *
 * Samples are ranked by round trip, not averaged: an average over a jittery link is biased by
 * the worst queue the packets met, while the fastest sample is the closest thing to a
 * one-way measurement without synchronised clocks.
 */
export class RemoteClock {
  /**
   * @param {Object} [options]
   * @param {() => number} [options.now]  local monotonic time in nanoseconds; the tests
   *   inject one so they need not wait for a real clock.
   * @param {number} [options.trustedSamples]
   */
  constructor(options = {}) {
    this.now = options.now ?? (() => performance.now() * NS_PER_MS);
    this.trustedSamples = options.trustedSamples ?? 8;

    /** Server clock minus local clock, nanoseconds. */
    this.offset = 0;
    this.offsetKnown = false;
    /** Round trip of the sample `offset` came from, nanoseconds. */
    this.offsetRtt = Infinity;
    /** Recent samples, best (smallest round trip) first. */
    this.samples = [];

    /** @type {Anchor | null} */
    this.anchor = null;
    /** Local time at which the anchor was received. Used only for the review of staleness. */
    this.anchorReceived = 0;
    /** How long since a message arrived, so the page can dim itself when the link is gone. */
    this.lastMessage = 0;
  }

  /**
   * A message arrived. `anchor.mono` is the server's reading; `received` is ours.
   * @param {Anchor} anchor
   */
  onAnchor(anchor) {
    const received = this.now();
    this.anchor = {
      mono: Number(anchor.mono),
      show: Number(anchor.show),
      playing: Boolean(anchor.playing),
    };
    this.anchorReceived = received;
    this.lastMessage = received;
  }

  /**
   * Start a ping. Returns the local reading to put in the message.
   */
  ping() {
    return Math.round(this.now());
  }

  /**
   * A pong arrived. `client` is the reading echoed from the ping, `server` the server's own
   * reading at the moment it answered.
   * @param {number} client
   * @param {number} server
   */
  onPong(client, server) {
    const arrived = this.now();
    const sent = Number(client);
    const serverAt = Number(server);
    if (!Number.isFinite(sent) || !Number.isFinite(serverAt)) return;

    const rtt = arrived - sent;
    if (rtt <= 0) return;

    // The server's reading corresponds to the moment halfway through the trip. That is the
    // standard assumption, and it is the best available without synchronised clocks.
    const sampleOffset = serverAt + rtt / 2 - arrived;
    this.samples.push({ rtt, offset: sampleOffset });
    this.samples.sort((a, b) => a.rtt - b.rtt);
    while (this.samples.length > this.trustedSamples) this.samples.pop();

    const best = this.samples[0];
    if (!best) return;

    if (!this.offsetKnown) {
      // The first usable sample is taken as-is: a page that just connected should show the
      // right time immediately rather than easing into it.
      this.offset = best.offset;
      this.offsetKnown = true;
      this.offsetRtt = best.rtt;
      return;
    }

    // A better sample than the one in use is adopted outright; worse ones only nudge, so a
    // hiccup cannot move the clock. The cap keeps a large genuine correction reachable: if
    // the machine's clock really did jump, an unbounded slow filter would take minutes.
    this.offsetRtt = Math.min(this.offsetRtt, best.rtt);
    const drift = best.offset - this.offset;
    const cap = 50 * NS_PER_MS;
    const easing = 0.02;
    this.offset += Math.max(-cap, Math.min(cap, drift * easing));
  }

  /**
   * The playhead position now, in nanoseconds.
   *
   * `null` until an anchor has arrived: showing 00:00:00:00 when nothing is known would put a
   * wrong number in front of an operator.
   */
  position(at = this.now()) {
    if (!this.anchor || !this.offsetKnown) return null;
    if (!this.anchor.playing) return Math.max(0, this.anchor.show);
    const anchorLocal = this.anchor.mono - this.offset;
    return Math.max(0, this.anchor.show + (at - anchorLocal));
  }

  /** Whether the link looks alive. A stalled socket usually means the machine is gone. */
  isLive(at = this.now(), timeoutMs = 2000) {
    return this.lastMessage > 0 && at - this.lastMessage < timeoutMs * NS_PER_MS;
  }

  /** How far the current estimate might be wrong, in nanoseconds. Half the best round trip. */
  uncertainty() {
    if (!this.offsetKnown || !Number.isFinite(this.offsetRtt)) return null;
    return this.offsetRtt / 2;
  }
}

/**
 * Format a position as a timecode.
 *
 * Mirrors the desktop's `timecodeOf` for the rates a show uses. Non-integer rates drop frames
 * the way SMPTE does, so the number on the phone matches the number on the control machine.
 *
 * @param {number} nanos
 * @param {string} fpsId
 */
export function formatTimecode(nanos, fpsId) {
  const rate = RATE[String(fpsId)] ?? RATE['25'];
  const total = Math.max(0, Math.round(nanos));
  // The epsilon covers the float error in `total / 1e9`, nothing more: a value one
  // nanosecond short of a frame must stay in the previous frame, not round into the next.
  const frames = Math.floor((total * rate.nominal) / 1e9 + 1e-9);
  let remaining = frames;
  let f = remaining % rate.nominal;
  remaining = Math.floor(remaining / rate.nominal);
  let s = remaining % 60;
  remaining = Math.floor(remaining / 60);
  let m = remaining % 60;
  let h = Math.floor(remaining / 60);

  if (rate.drop && f < rate.drop) {
    // The first `drop` frame numbers of every minute except each tenth are skipped.
    const totalMinutes = h * 60 + m;
    const dropped = totalMinutes - Math.floor(totalMinutes / 10);
    const adjusted = frames + rate.drop * dropped;
    return formatTimecode(adjusted * (1e9 / rate.nominal), 'non-drop');
  }

  return `${pad(h)}:${pad(m)}:${pad(s)}:${pad(f)}`;
}

const RATE = {
  '23.976': { nominal: 24, drop: 0 },
  '24': { nominal: 24, drop: 0 },
  '25': { nominal: 25, drop: 0 },
  '29.97': { nominal: 30, drop: 0 },
  '29.97df': { nominal: 30, drop: 2 },
  '30': { nominal: 30, drop: 0 },
  'non-drop': { nominal: 24, drop: 0 },
};

function pad(value) {
  return String(Math.max(0, value)).padStart(2, '0');
}

/** A compact remaining time, e.g. "3:07" or "1:02:44". */
export function formatRemaining(nanos) {
  const seconds = Math.max(0, Math.floor(Number(nanos) / 1e9));
  const s = seconds % 60;
  const m = Math.floor(seconds / 60) % 60;
  const h = Math.floor(seconds / 3600);
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

/** A signed countdown, e.g. "-00:00:03:12". */
export function formatCountdown(nanos, fpsId) {
  return `-${formatTimecode(nanos, fpsId)}`;
}
