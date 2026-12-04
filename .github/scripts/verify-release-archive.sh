#!/usr/bin/env bash
# Verify a release archive the way a user runs it: on a stock Debian bookworm
# (`debian:bookworm-slim`) with only the runtime packages docs/releases.md lists.
#
#   verify-release-archive.sh <dir holding the archive + SHA256SUMS> <version>
#
# Checks, failing on the first miss:
#   1. the checksums (SHA256SUMS and the per-asset .sha256) match;
#   2. the archive unpacks to the documented layout;
#   3. `ferropress-server --version` runs (the binary's glibc and shared
#      libraries resolve here) and names <version>;
#   4. `serve`, pointed at the archive's dirs, loads every bundled plugin and
#      serves the islands and admin bundles.
#
# The release workflow runs this in a debian:bookworm-slim container; to run it
# locally, mount the assets dir and this script into one (see docs/releases.md).
set -euo pipefail

assets=$(cd "$1" && pwd)
version=$2
name="ferropress-${version}-x86_64-linux"
archive="${name}.tar.gz"

if [ "$(id -u)" = 0 ] && command -v apt-get >/dev/null; then
  # The runtime packages docs/releases.md tells users to install, and curl for
  # the HTTP checks below.
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends libssl3 ca-certificates curl >/dev/null
fi

echo "== checksums"
(cd "$assets" && sha256sum -c SHA256SUMS && sha256sum -c "${archive}.sha256")

echo "== layout"
work=$(mktemp -d)
trap 'kill "${server_pid:-}" 2>/dev/null || true; rm -rf "$work"' EXIT
tar -xzf "$assets/$archive" -C "$work"
root="$work/$name"
if [ "$(ls "$work")" != "$name" ]; then
  echo "the archive must hold exactly one top-level dir, $name; it holds: $(ls "$work")" >&2
  exit 1
fi
for f in ferropress-server README.md LICENSE-MIT LICENSE-APACHE toolchain.txt \
  islands/ferropress_islands.js islands/ferropress_islands_bg.wasm \
  admin/ferropress_admin.js admin/ferropress_admin_bg.wasm; do
  [ -f "$root/$f" ] || { echo "missing from the archive: $f" >&2; exit 1; }
done
[ -x "$root/ferropress-server" ] || { echo "ferropress-server is not executable" >&2; exit 1; }
plugins=$(find "$root/plugins" -mindepth 2 -maxdepth 2 -name plugin.toml | wc -l)
[ "$plugins" -gt 0 ] || { echo "no plugins in the archive" >&2; exit 1; }
(cd "$work" && find "$name" | sort)

echo "== --version"
got=$("$root/ferropress-server" --version)
if [ "$got" != "ferropress-server $version" ]; then
  echo "--version printed '$got', expected 'ferropress-server $version'" >&2
  exit 1
fi
echo "$got"

echo "== serve"
log="$work/serve.log"
addr=127.0.0.1:18080
(
  cd "$work"
  RUST_LOG=info \
    FERROPRESS_ISLANDS_DIR="$root/islands" \
    FERROPRESS_ADMIN_DIR="$root/admin" \
    FERROPRESS_PLUGINS_DIR="$root/plugins" \
    FERROPRESS_DATA_DIR="$work/data/db" \
    FERROPRESS_BLOB_DIR="$work/data/blobs" \
    FERROPRESS_BIND="$addr" \
    FERROPRESS_ADMIN_SECRET=00112233445566778899aabbccddeeff \
    exec "$root/ferropress-server" serve
) >"$log" 2>&1 &
server_pid=$!

for _ in $(seq 1 120); do
  if grep -q "ferropress-http listening" "$log"; then break; fi
  if ! kill -0 "$server_pid" 2>/dev/null; then
    echo "serve exited during startup:" >&2
    cat "$log" >&2
    exit 1
  fi
  sleep 0.5
done
grep -q "ferropress-http listening" "$log" || { echo "serve never started listening:" >&2; cat "$log" >&2; exit 1; }

loaded=$(grep -c "loaded plugin" "$log" || true)
if [ "$loaded" != "$plugins" ] || grep -q "skipping plugin" "$log"; then
  echo "serve loaded $loaded of the archive's $plugins plugins:" >&2
  cat "$log" >&2
  exit 1
fi
# Each bundle file must come back byte for byte from the archive's dir.
for file in islands/ferropress_islands.js islands/ferropress_islands_bg.wasm \
  admin/ferropress_admin.js admin/ferropress_admin_bg.wasm; do
  code=$(curl -s -o "$work/got" -w '%{http_code}' "http://$addr/_fp/$file")
  if [ "$code" != 200 ] || ! cmp -s "$work/got" "$root/$file"; then
    echo "GET /_fp/$file returned $code or other bytes than the archive's $file" >&2
    cat "$log" >&2
    exit 1
  fi
  echo "GET /_fp/$file -> 200, matches the archive"
done
code=$(curl -s -o /dev/null -w '%{http_code}' "http://$addr/admin")
[ "$code" = 200 ] || { echo "GET /admin returned $code, expected 200" >&2; exit 1; }
echo "GET /admin -> 200"

echo "verify-release-archive: OK ($archive)"
