# Resolume OSC addresses used by HS Control

Source of truth in code: `crates/hs-osc/src/resolume.rs`.

Status meaning:

- **Seen**: the address appears in a capture from a real Resolume or in a Resolume document I could check.
- **UNVERIFIED**: written from memory of the Resolume OSC scheme. Confirm on a real Resolume Arena before relying on it. Every UNVERIFIED address is a template the user can edit in settings, so a wrong guess is a settings change, not a code change.

Nothing in this file has been tested against a live Resolume yet. The only counterpart used in automated tests is `tools/resolume-sim`, which accepts any address. "Seen" below therefore means "reported by the app owner from Resolume's own output in the product screenshots", not "verified by an HS Control test".

## Triggering

| Purpose | Address | Argument | Status |
|---|---|---|---|
| Play a clip | `/composition/layers/{layer}/clips/{clip}/connect` | `i` 1 | Seen |
| Play a column | `/composition/columns/{column}/connect` | `i` 1 | Seen |
| Play a column of a group | `/composition/groups/{group}/columns/{column}/connect` | `i` 1 | UNVERIFIED |

Indexes start at 1. `hs_osc::resolume::parse_connect` rejects 0, negative and non-numeric indexes.

## Continuous values (Float cues)

| Purpose | Address | Argument | Status |
|---|---|---|---|
| Layer opacity | `/composition/layers/{layer}/video/opacity` | `f` 0..1 | Seen |

Any other fader or knob works the same way: use **learn** (`OscListener::start_learn`) while moving the control in Resolume and pick the address that changed.

## SMPTE chase (clip position)

| Purpose | Address template | Argument | Status |
|---|---|---|---|
| Normalised clip position | `/composition/layers/{layer}/clips/{clip}/transport/position` | `f` 0..1 | **UNVERIFIED** |

This is the address I am least sure about. Before P4 relies on it:

1. In Resolume: Preferences, OSC, enable **OSC Output** to this machine and **Output all OSC messages**.
2. Start `cargo run -p resolume-sim -- --bind 0.0.0.0:7001 --jsonl capture.jsonl` and drag a clip's transport bar.
3. Read `capture.jsonl`, find the address that changes with the bar, and put it in settings as the template (keep `{layer}` and `{clip}`).

If the template lacks `{layer}` or `{clip}`, or builds an invalid address, `position_address` returns `None` and the cue does not send, instead of sending to a wrong address.

## Feedback (Resolume to HS Control)

Resolume only reports a change if **OSC Output** is enabled and pointed at the HS Control input port (default 7000) with **Output all OSC messages** on. MIDI REC (P8) depends on this to discover addresses. Without feedback the app cannot know which address a MIDI key triggers.

## Timing

Resolume is believed to act on an OSC bundle when it arrives and to ignore a future timetag. This has not been measured. HS Control therefore gets its timing by sending at the right moment, with an optional per-output latency offset (P4), and sends bundles with the "immediately" timetag by default. Measure it with `hs-bench` (P4) before assuming either way.

## Our own namespace (HS Control remote control)

| Address | Arguments | Meaning |
|---|---|---|
| `/hs/play` | none | play |
| `/hs/pause` | none | pause |
| `/hs/stop` | none | stop and return to the start |
| `/hs/jump` | `s` folder id, `i` frame number | jump to a frame of a folder |

Anything else under `/hs/`, extra arguments, a negative frame or an empty folder id is ignored.
