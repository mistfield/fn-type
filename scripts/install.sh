#!/bin/sh
# Install a verified local build without administrator rights or login items.
set -eu
cd "$(dirname "$0")/.."
built=no
restart=no
migration=
for arg do
    case "$arg" in
        --built) built=yes ;;
        --restart) restart=yes ;;
        --migrate) migration=--migrate ;;
        *) echo "Неизвестный аргумент $arg" >&2; exit 2 ;;
    esac
done
if test "$built" != yes; then scripts/build.sh; fi
source_app="$PWD/dist/FnType.app"
dest="$HOME/Applications/FnType.app"
mkdir -p "$HOME/Applications"
if test -L "$dest"; then echo "Установка отменена. $dest — символическая ссылка." >&2; exit 1; fi
if test -e "$dest"; then
    test "$(plutil -extract CFBundleIdentifier raw "$dest/Contents/Info.plist")" = dev.mist.FnType || {
        echo 'В папке Applications уже есть другая программа FnType.' >&2
        exit 1
    }
fi
stage="$(mktemp -d "$HOME/Applications/.FnType.XXXXXXXX")"
cleanup() {
    if test -e "$stage/old.app" && ! test -e "$dest"; then
        mv "$stage/old.app" "$dest" || return 1
        open "$dest"
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
cp -cR "$source_app" "$stage/FnType.app" || ditto "$source_app" "$stage/FnType.app"
scripts/signing.sh check "$stage/FnType.app" "$dest" "$migration"

running() { ps -ax -o comm= | grep -Fxq "$dest/Contents/MacOS/FnType"; }
code_hash() { codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^CandidateCDHashFull sha256=//p'; }
if test -e "$dest"; then
    codesign --verify --deep --strict "$dest"
    current=$(code_hash "$dest")
    if test -n "$current" && test "$current" = "$(code_hash "$stage/FnType.app")"; then
        echo 'Уже установлена эта сборка FnType.'
        if ! running; then open "$dest"; fi
        exit 0
    fi
    # Save the last working copy before requesting a graceful termination.
    mkdir -p dist/backups
    backup=$(mktemp -d "$PWD/dist/backups/update.XXXXXXXX")
    cp -cR "$dest" "$backup/FnType.app" || ditto "$dest" "$backup/FnType.app"
    codesign --verify --deep --strict "$backup/FnType.app"
    echo "Резервная копия — $backup/FnType.app"
    if running && test "$restart" = yes; then
        osascript -l JavaScript scripts/quit-idle.js "$dest"
        for i in 1 2 3 4 5 6 7 8 9 10; do running || break; sleep 0.5; done
    fi
    if running; then
        echo 'Сначала закройте FnType через значок в строке меню.' >&2
        exit 1
    fi
    mv "$dest" "$stage/old.app"
fi
mv "$stage/FnType.app" "$dest"
launch() {
    if test -n "${FNTYPE_DIAGNOSTICS_LOG:-}"; then
        open --env FNTYPE_DIAGNOSTICS=1 --stderr "$FNTYPE_DIAGNOSTICS_LOG" "$dest"
    else
        open "$dest"
    fi
}
if ! launch; then
    mv "$dest" "$stage/failed.app"
    exit 1
fi
echo "Установлено — $dest"
