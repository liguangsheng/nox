#!/usr/bin/env sh
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"
. scripts/release-files.sh

tmp=$(mktemp -d "${TMPDIR:-/tmp}/nox-release-files.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
stage="$tmp/stage"
dest="$tmp/output files"
mkdir -p "$stage" "$dest"

stage_asset() (
    cd "$stage"
    printf '%s\n' "$2" > "$1.tar.gz"
    sha256sum "$1.tar.gz" > "$1.sha256"
)

expect_failure() {
    if "$@" 2>/dev/null; then
        printf 'expected rejection: %s\n' "$*" >&2
        exit 1
    fi
}

first=nox-cli-v0.0.5-first
second=nox-cli-v0.0.5-second
printf 'keep\n' > "$dest/operator-note"
stage_asset "$first" 'prior release'
publish_release_assets "$stage" "$dest"
verify_release_asset "$dest" "$first"

rm -f "$stage/$first.tar.gz" "$stage/$first.sha256"
stage_asset "$first" 'candidate release'
stage_asset "$second" 'another target'
expect_failure publish_release_assets "$stage" "$dest"
printf 'keep\n' | cmp -s - "$dest/operator-note"
printf 'prior release\n' | cmp -s - "$dest/$first.tar.gz"
verify_release_asset "$dest" "$first"
[ ! -e "$dest/$second.tar.gz" ]
[ ! -e "$dest/$second.sha256" ]

other="$tmp/new output"
mkdir "$other"
(
    ln() {
        case "$2" in
            *.sha256) return 1 ;;
            *) command ln "$@" ;;
        esac
    }
    expect_failure publish_release_assets "$stage" "$other"
)
[ -z "$(ls -A "$other")" ]

publish_release_assets "$stage" "$other"
verify_release_asset "$other" "$first"
verify_release_asset "$other" "$second"
rm -f "$other/$first.sha256"
expect_failure verify_release_asset "$other" "$first"
cp "$other/$second.sha256" "$other/$first.sha256"
expect_failure verify_release_asset "$other" "$first"
rm -f "$other/$first.sha256"
(cd "$other" && sha256sum "$first.tar.gz" "$second.tar.gz" > "$first.sha256")
expect_failure verify_release_asset "$other" "$first"
(cd "$other" && sha256sum -b "$first.tar.gz" > "$first.sha256")
verify_release_asset "$other" "$first"
rm -f "$other/$first.tar.gz"
printf 'changed content\n' > "$other/$first.tar.gz"
expect_failure verify_release_asset "$other" "$first"

record=nox-build-v0.0.5.json
printf 'build record\n' > "$stage/$record"
record_dest="$tmp/record destination"
mkdir "$record_dest"
(
    ln() {
        case "$2" in
            *.json) return 1 ;;
            *) command ln "$@" ;;
        esac
    }
    expect_failure publish_release_assets "$stage" "$record_dest" "$record"
)
[ -z "$(ls -A "$record_dest")" ]
publish_release_assets "$stage" "$record_dest" "$record"
printf 'build record\n' | cmp -s - "$record_dest/$record"
verify_release_asset "$record_dest" "$first"
verify_release_asset "$record_dest" "$second"

late="$tmp/late conflict"
mkdir "$late"
(
    ln() {
        case "$2" in
            */"$second.sha256") printf 'keep late file\n' > "$late/$second.sha256" ;;
        esac
        command ln "$@"
    }
    expect_failure publish_release_assets "$stage" "$late" "$record"
)
[ "$(ls -A "$late")" = "$second.sha256" ]
printf 'keep late file\n' | cmp -s - "$late/$second.sha256"

bin="$tmp/stub bin"
build_dest="$tmp/build output"
trace="$tmp/build trace"
mkdir "$bin" "$build_dest"
printf '%s\n' '#!/bin/sh' 'printf "%s\n" "host: test-host"' > "$bin/rustc"
printf '%s\n' '#!/bin/sh' '[ "${0##*/}:${1:-}" = git:rev-parse ] && exit 0' \
    'printf "%s\n" "${0##*/} $*" >> "$NOX_BUILD_TEST_TRACE"' 'exit 97' > "$bin/git"
cp "$bin/git" "$bin/cargo"
chmod +x "$bin/rustc" "$bin/git" "$bin/cargo"

run_builder() {
    PATH="$bin:$PATH" TMPDIR="$tmp" NOX_BUILD_TEST_TRACE="$trace" \
        NOX_RELEASE_ASSET_DIR="$build_dest" TARGET_TRIPLES="$1" CLI_ONLY_TARGET_TRIPLES="$2" \
        scripts/build-release-assets.sh v0.0.5
}

expect_build_conflict() {
    if output=$(run_builder test-host test-cross 2>&1); then
        printf 'expected builder to reject %s\n' "$1" >&2
        exit 1
    fi
    case "$output" in
        *"release file already exists; choose a different output directory: $1"*) ;;
        *) printf 'unexpected builder output: %s\n' "$output" >&2; exit 1 ;;
    esac
    [ ! -e "$trace" ]
}

for name in nox-cli-v0.0.5-test-host.tar.gz nox-embed-v0.0.5-test-host.sha256 \
    nox-cli-v0.0.5-test-cross.sha256 "$record"; do
    prior="$build_dest/$name"
    printf 'keep prior file\n' > "$prior"
    expect_build_conflict "$prior"
    printf 'keep prior file\n' | cmp -s - "$prior"
    rm -- "$prior"
done
prior="$build_dest/nox-embed-v0.0.5-test-host.tar.gz"
ln -s "$tmp/missing" "$prior"
expect_build_conflict "$prior"
[ -L "$prior" ]

# The same embed filename is irrelevant when only a CLI target was selected.
expect_failure run_builder '' test-host
grep -q '^git worktree add ' "$trace"

printf 'release files: tests passed\n'
