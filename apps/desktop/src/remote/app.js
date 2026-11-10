// The remote's page logic.
//
// Small on purpose: the state comes from the server and the clock from `RemoteClock`; this
// file wires them to the document, sends commands, and reconnects. Nothing here decides what
// a cue means.
//
// Review mode is a route, not a different page: the same document with the controls removed,
// so a review page can never fire a cue even by a mis-tap.

import { RemoteClock, formatCountdown, formatRemaining, formatTimecode } from './clock.js';

const clock = new RemoteClock();
const review = window.location.pathname.startsWith('/review');

/** @type {any} */
let state = null;
let fps = '25';
let socket = null;
let reconnectDelay = 500;
let statusTimer = 0;
let lastPing = 0;
let lastRenderedSecond = -1;

const el = {
  link: document.getElementById('link'),
  project: document.getElementById('project'),
  folder: document.getElementById('folder'),
  stateBadge: document.getElementById('state'),
  now: document.getElementById('now'),
  remaining: document.getElementById('remaining'),
  countdown: document.getElementById('countdown'),
  next: document.getElementById('next'),
  play: document.getElementById('play'),
  transport: document.getElementById('transport'),
  cuelist: document.getElementById('cuelist'),
  status: document.getElementById('status'),
  review: document.getElementById('review'),
};

if (review) {
  document.body.classList.add('review');
  if (el.review) el.review.remove();
  if (el.transport) el.transport.remove();
  document.getElementById('cues')?.remove();
}

/** Bad news is shown, not swallowed: an operator who tapped stop twice deserves to know the
 *  second tap was sent to a machine that had gone. */
function say(text, bad = false) {
  if (!el.status) return;
  el.status.textContent = text;
  el.status.classList.toggle('bad', bad);
  clearTimeout(statusTimer);
  if (text) statusTimer = setTimeout(() => (el.status.textContent = ''), 4000);
}

/** POST a command. The PIN comes from the page's own storage, asked once. */
async function send(cmd, extra = {}) {
  const body = { cmd, ...extra };
  const pin = localStorage.getItem('hs.pin');
  if (pin) body.pin = pin;
  try {
    const response = await fetch('/api/cmd', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (response.status === 401) {
      // Ask once, then remember: a PIN prompt in the middle of a show is the last thing an
      // operator needs twice.
      const entered = window.prompt('Mã PIN điều khiển');
      if (entered) {
        localStorage.setItem('hs.pin', entered.trim());
        return send(cmd, extra);
      }
      say('Cần mã PIN để điều khiển.', true);
      return;
    }
    const reply = await response.json().catch(() => ({ ok: response.ok }));
    if (!reply.ok) say(reply.error || 'Lệnh bị từ chối.', true);
  } catch (error) {
    say('Mất kết nối tới máy chủ.', true);
    console.error(error);
  }
}

function applyState(next) {
  state = next;
  if (!state) return;
  if (state.fps) fps = state.fps;
  if (el.project) el.project.textContent = state.projectName || 'HS Control';
  if (el.folder) el.folder.textContent = state.folder?.name || '—';
  renderCues();
}

function renderCues() {
  if (!el.cuelist || !state?.folder) return;
  const cues = [...(state.folder.cues ?? [])].sort((a, b) => Number(a.start) - Number(b.start));
  el.cuelist.replaceChildren(
    ...cues.map((cue) => {
      const li = document.createElement('li');
      const button = document.createElement('button');
      button.className = 'cue';
      if (state.nextCue && state.nextCue.id === cue.id) button.classList.add('next');
      button.dataset.cue = String(cue.id);
      button.setAttribute('aria-label', `Kích cue ${cue.name}`);
      button.innerHTML = `
        <span class="swatch" style="background:${escape(cue.color || '#6fa8ff')}"></span>
        <span class="name">${escape(cue.name || cue.address || 'Cue')}</span>
        <span class="timecode">${formatTimecode(Number(cue.start), fps)}</span>`;
      if (!review) button.addEventListener('click', () => send('trigger_cue', { cue: cue.id }));
      li.append(button);
      return li;
    }),
  );
}

function escape(text) {
  return String(text).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}

/** The once-a-frame paint. Everything visual happens here and nowhere else. */
function paint() {
  // The next frame is scheduled first, unconditionally: an early return below must not stop
  // the loop, or a page that paints once before the first clock message would freeze.
  requestAnimationFrame(paint);
  const at = clock.now();
  const position = clock.position(at);
  const live = clock.isLive(at);

  if (el.link) el.link.classList.toggle('live', live);
  if (!live) {
    if (el.stateBadge) el.stateBadge.textContent = 'mất kết nối';
  } else if (state?.transport) {
    if (el.stateBadge) {
      el.stateBadge.textContent =
        state.transport.state === 'playing'
          ? 'đang chạy'
          : state.transport.state === 'paused'
            ? 'tạm dừng'
            : 'đứng';
    }
  }
  if (el.play) {
    const playing = state?.transport?.state === 'playing';
    el.play.textContent = playing ? '⏸' : '▶';
    el.play.classList.toggle('playing', playing);
  }

  if (position === null) return;
  // The big clock changes at most once per frame; comparing the formatted text avoids
  // touching the DOM thirty times for the same second.
  const text = formatTimecode(position, fps);
  const second = Math.floor(position / 1e9);
  if (second !== lastRenderedSecond) {
    lastRenderedSecond = second;
    if (el.now) el.now.textContent = text;

    const end = Number(state?.folderEnd ?? 0);
    if (el.remaining) el.remaining.textContent = formatRemaining(Math.max(0, end - position));
    const next = state?.nextCue;
    if (next && el.countdown) {
      const to = Number(next.start) - position;
      el.countdown.textContent = to > 0 ? formatCountdown(to, fps) : '—';
      if (el.next) el.next.textContent = next.name;
    } else if (el.countdown) {
      el.countdown.textContent = '—';
      if (el.next) el.next.textContent = '';
    }

    // The ping rides on the render loop: one every four seconds is plenty to track drift on a
    // LAN, and it costs one small message.
    if (socket && socket.readyState === WebSocket.OPEN && at - lastPing > 4e9) {
      // One every four seconds tracks drift on a LAN without adding meaningful traffic.
      lastPing = at;
      socket.send(JSON.stringify({ kind: 'ping', client: clock.ping() }));
    }
  }
}

function connect() {
  const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws';
  window.__hsConnections = (window.__hsConnections ?? 0) + 1;
  socket = new WebSocket(`${scheme}://${window.location.host}/ws`);

  socket.addEventListener('message', (event) => {
    let message;
    try {
      message = JSON.parse(event.data);
    } catch {
      return;
    }
    switch (message.kind) {
      case 'clock':
        clock.onAnchor({
          mono: Number(message.mono),
          show: Number(message.show),
          playing: message.playing,
        });
        break;
      case 'state':
        applyState(message.state);
        break;
      case 'pong':
        clock.onPong(message.client, Number(message.server));
        break;
      default:
        break;
    }
  });

  socket.addEventListener('open', () => {
    reconnectDelay = 500;
    // Ping at once: until the first pong the page has no clock offset and shows no time, and
    // waiting for the next scheduled ping would leave the operator looking at a blank clock.
    lastPing = clock.now();
    socket?.send(JSON.stringify({ kind: 'ping', client: clock.ping() }));
    say('');
  });

  socket.addEventListener('close', () => {
    socket = null;
    say('Đang kết nối lại…', true);
    // Back off, but never give up: a tablet that wakes from sleep must reconnect on its own.
    setTimeout(connect, reconnectDelay);
    reconnectDelay = Math.min(8000, reconnectDelay * 2);
  });

  socket.addEventListener('error', () => socket?.close());
}

// A hook for the browser tests only. The page has no other way to be told "your network just
// went away", and simulating it by reloading would not exercise the reconnect path at all.
// Guarded by a query flag so a production page carries no control surface beyond the UI.
if (new URLSearchParams(window.location.search).has('test')) {
  window.__hsRemote = {
    drop() {
      socket?.close();
    },
    connections() {
      return window.__hsConnections ?? 0;
    },
  };
}

for (const button of document.querySelectorAll('[data-cmd]')) {
  button.addEventListener('click', () => send(button.dataset.cmd));
}

// A page restored from the back/forward cache would otherwise show a frozen clock until the
// next push, which on a stopped show could be minutes.
window.addEventListener('pageshow', (event) => {
  if (event.persisted) connect();
});

// Also fetch the state once: the socket sends it on connect, but a page with a blocked
// WebSocket (some corporate Wi-Fi) can still show the cue list.
fetch('/api/state')
  .then((r) => (r.ok ? r.json() : null))
  .then((value) => value && applyState(value))
  .catch(() => {});

connect();
requestAnimationFrame(paint);
