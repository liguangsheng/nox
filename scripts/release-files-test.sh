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

printf 'release files: tests passed\n'
