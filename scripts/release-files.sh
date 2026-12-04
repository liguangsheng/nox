# Shared by the release builder and the four asset readers.

release_filename() {
    case "$1" in
        ''|.*|-*|*[!A-Za-z0-9._-]*) return 1 ;;
    esac
}

verify_release_asset() (
    release_filename "$2" || return 1
    cd -- "$1" || return 1
    archive="$2.tar.gz"
    sidecar="$2.sha256"
    [ -f "$archive" ] && [ -f "$sidecar" ] || return 1
    actual=$(sha256sum -- "$archive") || return 1
    digest=${actual%% *}
    printf '%s  %s\n' "$digest" "$archive" | cmp -s - "$sidecar" ||
        printf '%s *%s\n' "$digest" "$archive" | cmp -s - "$sidecar"
)

stage_embed_sdk() (
    source=$1
    library=$2
    sdk=$3
    mkdir -p "$sdk/lib" "$sdk/include" "$sdk/examples/embed"
    cp "$library" "$sdk/lib/"
    cp "$source/crates/nox_core/include/nox_core.h" "$sdk/include/"
    cp "$source/examples/embed/c_embedding.c" "$sdk/examples/embed/"
    for doc in LICENSE README.md README_zh_CN.md CHANGELOG.md; do
        cp "$source/$doc" "$sdk/"
    done
)

smoke_embed_example() (
    cd -- "$1" || exit 1
    "${CC:-cc}" -Iinclude examples/embed/c_embedding.c \
        -Llib -lnox_core -Wl,-rpath,"$PWD/lib" -o "$2" || exit 1
    "$2" </dev/null
)

require_absent_release_file() {
    if [ -e "$1" ] || [ -L "$1" ]; then
        printf 'release file already exists; choose a different output directory: %s\n' "$1" >&2
        return 1
    fi
}

publish_release_assets() (
    stage=$1
    destination=$2
    record=${3:-}
    set -- "$stage"/nox-*.tar.gz "$stage"/nox-*.sha256
    if [ -n "$record" ]; then
        release_filename "$record" || return 1
        case "$record" in nox-build-*.json) ;; *) return 1 ;; esac
        set -- "$@" "$stage/$record"
    fi
    for source do
        if [ ! -f "$source" ]; then
            printf 'missing staged release file: %s\n' "$source" >&2
            return 1
        fi
        name=${source##*/}
        case "$name" in
            *.tar.gz) partner=${name%.tar.gz}.sha256 ;;
            *.sha256) partner=${name%.sha256}.tar.gz ;;
            *) partner= ;;
        esac
        if [ -n "$partner" ] && [ ! -f "$stage/$partner" ]; then
            printf 'missing staged release file: %s/%s\n' "$stage" "$partner" >&2
            return 1
        fi
        require_absent_release_file "$destination/$name" || return 1
    done

    rollback() {
        for source do
            target="$destination/${source##*/}"
            if [ "$source" -ef "$target" ]; then
                rm -f -- "$target"
            fi
        done
    }
    trap 'rollback "$@"' EXIT
    trap 'exit 1' HUP INT TERM
    for source do
        ln -- "$source" "$destination/" || return 1
    done
    trap - EXIT HUP INT TERM
)
