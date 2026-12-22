#!/bin/sh
# Run on a build signed with the configured FnType certificate. No installation.
set -eu
cd "$(dirname "$0")/.."
app=dist/FnType.app
test -f "$HOME/Library/Application Support/FnType/signing.sha1"
scripts/signing.sh check "$app" "$app"
work=$(mktemp -d "$PWD/target/check-signature.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
other="$work/FnType.app"
cp -cR "$app" "$other" || ditto "$app" "$other"
codesign -f -s - --timestamp=none -o runtime --entitlements assets/entitlements.plist "$other"
codesign --verify --deep --strict "$other"
expect_rejection() {
    if scripts/signing.sh check "$@" >"$work/rejected" 2>&1; then
        echo 'Проверка ошибочно приняла несовместимую подпись.' >&2
        exit 1
    fi
}
# Explicit first migration is one-way. Routine updates cannot change identity.
expect_rejection "$app" "$other"
scripts/signing.sh check "$app" "$other" --migrate
expect_rejection "$other" "$app" --migrate
expect_rejection "$other"
# An intact signature must still match the pinned certificate.
export HOME="$work"
mkdir -p "$HOME/Library/Application Support/FnType"
printf '%040d\n' 0 >"$HOME/Library/Application Support/FnType/signing.sha1"
expect_rejection "$app"
echo 'Проверки смены подписи пройдены.'
