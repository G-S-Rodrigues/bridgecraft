#!/usr/bin/env bash
# Runs cargo for this checkout in a container. See README.md.
set -euo pipefail

usage() { echo "usage: docker/run.sh image | gate | cargo <args> | windows | web" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
top=$(git -C "$here" rev-parse --show-toplevel)
# A worktree's .git file holds an absolute path, and build.rs runs git: the main checkout is
# mounted at the same path inside as outside.
main=$(dirname "$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)")
image=bridgecraft-build:$(sha256sum "$here/Dockerfile" | cut -c1-12)
# A target folder for each checkout. Cargo knows our crates by their place in the checkout, so in a
# shared folder one checkout could run what was built from another.
target_dir=/target/$(printf %s "$top" | sha256sum | cut -c1-12)

if [ -z "${CARGO_BUILD_JOBS:-}" ]; then
  available_kb=$(awk '/^MemAvailable:/ { print $2 }' /proc/meminfo)
  if [ "$available_kb" -lt $((6 * 1024 * 1024)) ]; then CARGO_BUILD_JOBS=4; else CARGO_BUILD_JOBS=8; fi
fi

build_image() {
  docker image inspect "$image" > /dev/null 2>&1 && return
  local log=${TMPDIR:-/tmp}/bridgecraft-image.log
  echo "building $image, log in $log"
  docker build -t "$image" "$here" > "$log" 2>&1 || { tail -n 30 "$log" >&2; return 1; }
}

in_box() {
  local mounts=(-v bridgecraft-registry:/cargo -v bridgecraft-target:/target -v "$main:$main")
  case $top/ in "$main"/*) ;; *) mounts+=(-v "$top:$top") ;; esac
  docker run --rm --init --name "bridgecraft-$$-$BASHPID-$RANDOM" --user "$(id -u):$(id -g)" \
    -e HOME=/home/dev -e CARGO_BUILD_JOBS="$CARGO_BUILD_JOBS" -e CARGO_TARGET_DIR="$target_dir" "${mounts[@]}" -w "$top" "$image" "$@"
}

# Clippy and the tests share one target folder, which cargo locks, so they take turns.
# cargo deny needs none and runs beside them. All four always report.
gate() {
  local clippy=0 windows_clippy=0 tests=0 deny=0 deny_log deny_run tested
  # What is tested is the files as they are, which need not be what was committed.
  tested=$(git -C "$top" rev-parse --short HEAD)
  [ -z "$(git -C "$top" status --porcelain)" ] || tested+=" with uncommitted changes"
  deny_log=$(mktemp)
  in_box cargo deny --locked --all-features check > "$deny_log" 2>&1 & deny_run=$!
  in_box cargo clippy --locked --all-targets -- -D warnings || clippy=$?
  # Some findings show only for Windows, where CI runs Clippy too.
  in_box cargo clippy --locked --all-targets --target x86_64-pc-windows-gnu -- -D warnings || windows_clippy=$?
  in_box cargo test --locked || tests=$?
  wait "$deny_run" || deny=$?
  cat "$deny_log"; rm -f "$deny_log"
  echo "gate: clippy exit $clippy, windows clippy exit $windows_clippy, tests exit $tests, deny exit $deny, on $tested"
  [ "$clippy" = 0 ] && [ "$windows_clippy" = 0 ] && [ "$tests" = 0 ] && [ "$deny" = 0 ]
}

windows() {
  local target=x86_64-pc-windows-gnu out=$top/target/windows programs app core
  in_box cargo build --release --locked --target $target -p bridgecraft
  in_box cargo build --locked --target $target -p bridgecraft
  # The names of test programs hold a hash, so cargo is asked for them.
  programs=$(in_box cargo test --release --no-run --locked --target $target -p bridgecraft -p bridgecraft-core --message-format=json | python3 -I -c '
import json, sys
for line in sys.stdin:
    said = json.loads(line) if line.startswith("{") else {}
    if said.get("executable") and said["profile"]["test"]: print(said["target"]["name"], said["executable"], sep="\t")')
  app=$(awk -F'\t' '$1 == "bridgecraft" { print $2 }' <<< "$programs")
  core=$(awk -F'\t' '$1 == "bridgecraft_core" { print $2 }' <<< "$programs")
  [ -n "$app" ] && [ -n "$core" ] || { echo "no test programs were built" >&2; return 1; }
  mkdir -p "$out"
  in_box sh -euc 'cp "$CARGO_TARGET_DIR/$1/release/bridgecraft.exe" "$2/bridgecraft.exe"
    cp "$CARGO_TARGET_DIR/$1/debug/bridgecraft.exe" "$2/bridgecraft-debug.exe"
    cp "$3" "$2/app-tests.exe"
    cp "$4" "$2/core-tests.exe"' sh $target "$out" "$app" "$core"
  # app/build.rs gives it these. Its table of resources has kinds: 3 and 14 are the icon, 16 the name and version.
  python3 -I -c '
import struct, sys
b = open(sys.argv[1], "rb").read()
pe, = struct.unpack_from("<I", b, 60)
count, size = struct.unpack_from("<H12xH", b, pe + 6)
heads = [struct.unpack_from("<8s4I", b, pe + 24 + size + 40 * n) for n in range(count)]
kinds = set()
for at in (h[4] for h in heads if h[0].rstrip(b"\0") == b".rsrc"):
    named, ids = struct.unpack_from("<2H", b, at + 12)
    kinds = {struct.unpack_from("<I", b, at + 16 + 8 * (named + n))[0] for n in range(ids)}
says = "FileDescription\0\0BridgeCraft\0".encode("utf-16-le") in b
sys.exit(None if {3, 14, 16} <= kinds and says else "bridgecraft.exe has no icon, name or version")' "$out/bridgecraft.exe"
  echo "in $out: bridgecraft.exe, bridgecraft-debug.exe, app-tests.exe, core-tests.exe"
}

# The browser version has its own Clippy settings, as CI's `web` job does. Not part of the gate.
web() {
  in_box env CLIPPY_CONF_DIR=web cargo clippy --locked --profile web --target wasm32-unknown-unknown -p bridgecraft -- -D warnings
}

case ${1:-} in
  image) build_image; echo "$image" ;;
  gate) build_image; gate ;;
  cargo) build_image; in_box "$@" ;;
  windows) build_image; windows ;;
  web) build_image; web ;;
  *) usage ;;
esac
