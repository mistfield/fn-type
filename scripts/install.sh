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

running() {
    # A failed process query must never be mistaken for a stopped app.
    processes=$(ps -ax -o comm=) || {
        echo 'Не удалось проверить, запущен ли FnType. Установка остановлена.' >&2
        exit 1
    }
    printf '%s\n' "$processes" | grep -Fxq "$dest/Contents/MacOS/FnType"
}
code_hash() { codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^CandidateCDHashFull sha256=//p'; }
retire_build() {
    # Leave only the installed application visible to Launch Services.
    # A concurrent new build must not be removed.
    installed=$(code_hash "$dest")
    if test -n "$installed" && test "$installed" = "$(code_hash "$source_app")"; then
        mv "$source_app" "$stage/built.app"
    fi
}
if test -e "$dest"; then
    codesign --verify --deep --strict "$dest"
    current=$(code_hash "$dest")
    if test -n "$current" && test "$current" = "$(code_hash "$stage/FnType.app")"; then
        echo 'Уже установлена эта сборка FnType.'
        if ! running; then open "$dest"; fi
        retire_build
        exit 0
    fi
    # A single rollback archive cannot be indexed as a second application.
    mkdir -p dist/backups
    backup="$PWD/dist/backups/FnType-previous.zip"
    ditto -c -k --keepParent --zlibCompressionLevel 0 "$dest" "$stage/previous.zip"
    unzip -tq "$stage/previous.zip"
    mv -f "$stage/previous.zip" "$backup"
    echo "Резервная копия — $backup"
    if running && test "$restart" = yes; then
        target/release/quit-idle "$dest"
        for i in 1 2 3 4 5 6 7 8 9 10; do running || break; sleep 0.5; done
    fi
    if running; then
        echo 'Откройте FnType и нажмите «Выйти».' >&2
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
started() {
    for i in 1 2 3 4 5 6 7 8 9 10; do
        if running; then sleep 1; running && return 0; fi
        sleep 0.5
    done
    return 1
}
if ! launch || ! started; then
    mv "$dest" "$stage/failed.app"
    exit 1
fi
retire_build
echo "Установлено — $dest"
