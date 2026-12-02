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

publish_release_assets() (
    stage=$1
    destination=$2
    set -- "$stage"/nox-*.tar.gz "$stage"/nox-*.sha256
    for source do
        if [ ! -f "$source" ]; then
            printf 'missing staged release file: %s\n' "$source" >&2
            return 1
        fi
        name=${source##*/}
        case "$name" in
            *.tar.gz) partner=${name%.tar.gz}.sha256 ;;
            *.sha256) partner=${name%.sha256}.tar.gz ;;
        esac
        if [ ! -f "$stage/$partner" ]; then
            printf 'missing staged release file: %s/%s\n' "$stage" "$partner" >&2
            return 1
        fi
        target="$destination/$name"
        if [ -e "$target" ] || [ -L "$target" ]; then
            printf 'release file already exists; choose a different output directory: %s\n' "$target" >&2
            return 1
        fi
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
