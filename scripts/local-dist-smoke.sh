#!/usr/bin/env sh
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
PARENT=${NOX_LOCAL_DIST_DIR:-${TMPDIR:-/tmp}}

mkdir -p -- "$PARENT"
PARENT=$(CDPATH= cd -- "$PARENT" && pwd -P)
DIST=$(mktemp -d "$PARENT/nox-local-dist.XXXXXX")
trap 'rm -rf -- "$DIST"' EXIT
trap 'exit 1' HUP INT TERM

cd "$ROOT"
. scripts/release-files.sh

BUILD="$ROOT/target/release"
VERSION=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys
for package in json.load(sys.stdin)["packages"]:
    if package["name"] == "nox":
        print(package["version"])
        break
else:
    raise SystemExit("missing nox package metadata")')

printf 'local dist smoke: build release artifacts\n'
cargo build --release -p nox -p nox_core >/dev/null

printf 'local dist smoke: stage %s\n' "$DIST"
mkdir -p "$DIST/bin" "$DIST/examples/projects"
cp "$BUILD/nox" "$DIST/bin/nox"
cp "$ROOT/examples/hello.nox" "$DIST/examples/hello.nox"
cp "$ROOT/examples/math.nox" "$DIST/examples/math.nox"
cp "$ROOT/examples/maps.nox" "$DIST/examples/maps.nox"
cp -R "$ROOT/examples/projects/scoreboard" "$DIST/examples/projects/scoreboard"

if [ -f "$BUILD/libnox_core.so" ]; then
    library="$BUILD/libnox_core.so"
elif [ -f "$BUILD/libnox_core.dylib" ]; then
    library="$BUILD/libnox_core.dylib"
else
    printf 'local dist smoke: missing release dynamic library for nox_core\n' >&2
    exit 1
fi
stage_embed_sdk "$ROOT" "$library" "$DIST"

printf 'local dist smoke: version\n'
"$DIST/bin/nox" --version | grep -x "nox $VERSION" >/dev/null

printf 'local dist smoke: run example\n'
output=$("$DIST/bin/nox" run "$DIST/examples/hello.nox")
if [ "$output" != "84" ]; then
    printf 'local dist smoke: expected hello output 84, got %s\n' "$output" >&2
    exit 1
fi

printf 'local dist smoke: run map_get example\n'
output=$("$DIST/bin/nox" run "$DIST/examples/maps.nox")
if [ "$output" != "42" ]; then
    printf 'local dist smoke: expected maps output 42, got %s\n' "$output" >&2
    exit 1
fi

printf 'local dist smoke: project check json\n'
(cd "$DIST/examples/projects/scoreboard" && "$DIST/bin/nox" project check --json) \
    | grep -q '"schema":"nox.project-check.v1"'

printf 'local dist smoke: packaged C example\n'
smoke_embed_example "$DIST" "$DIST/c_embedding_smoke" >/dev/null

trap - EXIT HUP INT TERM
printf 'local dist smoke: ok (%s)\n' "$DIST"
