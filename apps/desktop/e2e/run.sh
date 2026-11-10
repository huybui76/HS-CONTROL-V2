#!/bin/sh
# Run the remote's browser tests.
#
# Starts the Rust fixture (a fake core serving the real hs-remote page), waits for it, runs
# Playwright against the system Edge, and always stops the fixture afterwards.
#
# The fixture needs a build first: `cargo build -p remote-fixture`. This script does that so a
# fresh checkout works without a manual step, and reuses the cached build afterwards.

set -eu

# `cargo` is often installed outside a non-interactive shell's PATH (rustup writes to
# ~/.cargo/env), so look in the usual places before giving up.
if ! command -v cargo >/dev/null 2>&1; then
  for candidate in "$HOME/.cargo/bin" "$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin"; do
    if [ -x "$candidate/cargo" ]; then
      PATH="$candidate:$PATH"
      break
    fi
  done
fi

cd "$(dirname "$0")/.."
ROOT="$(cd ../.. && pwd)"
PORT="${HS_REMOTE_PORT:-18080}"
URL="http://127.0.0.1:${PORT}"

echo "building the fixture…"
(cd "$ROOT" && cargo build -p remote-fixture --quiet)

"$ROOT/target/debug/remote-fixture" "$PORT" >/tmp/hs-remote-fixture.log 2>&1 &
FIXTURE=$!
trap 'kill "$FIXTURE" 2>/dev/null || true' EXIT INT TERM

echo "waiting for $URL…"
i=0
while [ "$i" -lt 100 ]; do
  if curl -fsS "$URL/health" >/dev/null 2>&1; then
    break
  fi
  i=$((i + 1))
  sleep 0.1
done
if ! curl -fsS "$URL/health" >/dev/null 2>&1; then
  echo "the fixture did not start; see /tmp/hs-remote-fixture.log"
  exit 1
fi

HS_REMOTE_URL="$URL" HS_REMOTE_CONTROL="http://127.0.0.1:$((PORT + 1))" \
  npx playwright test --config playwright.config.ts "$@"
