#!/bin/bash
# Local identity for development on this Mac. No trust-store or TCC changes.
set -euo pipefail
PATH=/usr/bin:/bin:/usr/sbin:/sbin
config="$HOME/Library/Application Support/FnType"
pin="$config/signing.sha1"
identifier=dev.mist.FnType

fail() { echo "$*" >&2; exit 1; }

fingerprint() {
    local fp
    fp=$(cat "$pin")
    [[ $fp =~ ^[0-9A-F]{40}$ ]] || fail "Повреждён отпечаток сертификата в $pin"
    echo "$fp"
}

setup() {
    set +x
    if [[ -e $pin ]]; then
        local existing
        existing=$(fingerprint)
        echo "Сертификат FnType уже выбран. $existing"
        return
    fi
    umask 077
    mkdir -p "$config"
    local keychain="${1:-$HOME/Library/Keychains/login.keychain-db}" fp
    [[ -f $keychain ]] || fail "Связка ключей не найдена. $keychain"
    work=$(mktemp -d "$config/.setup.XXXXXXXX")
    trap 'rm -rf "$work"' EXIT
    # Only the public certificate goes on disk. Import the private key over
    # a pipe, mark it non-exportable and restrict its use to codesign.
    local key
    key=$(openssl req -x509 -newkey rsa:3072 -sha256 -nodes -batch -days 3650 \
            -subj "/CN=FnType Local Signing $(uuidgen)" \
            -addext 'basicConstraints=critical,CA:FALSE' \
            -addext 'keyUsage=critical,digitalSignature' \
            -addext 'extendedKeyUsage=critical,codeSigning' \
            -keyout /dev/stdout -out "$work/public.pem")
    printf '%s\n%s\n' "$(cat "$work/public.pem")" "$key" | \
        security import /dev/stdin -f pemseq -k "$keychain" -x -T /usr/bin/codesign
    unset key
    fp=$(openssl x509 -in "$work/public.pem" -noout -fingerprint -sha1 | cut -d= -f2 | tr -d :)
    [[ $fp =~ ^[0-9A-F]{40}$ ]] || fail "Не удалось прочитать сертификат"
    security find-identity -p codesigning "$keychain" | grep -F " $fp " >/dev/null ||
        fail "Не удалось найти созданный ключ FnType"
    echo "$fp" >"$work/signing.sha1"
    ln "$work/signing.sha1" "$pin"
    echo "Выбран локальный сертификат FnType. $fp"
}

requirement() {
    codesign -d -r- "$1" 2>&1 | sed -n 's/^\(# \)\{0,1\}designated => //p'
}

verify() {
    local file=$1
    [[ $(plutil -extract CFBundleIdentifier raw "$file/Contents/Info.plist") == "$identifier" ]] ||
        fail "Вместо FnType обнаружено другое приложение"
    codesign --verify --deep --strict -R="identifier \"$identifier\"" "$file"
    if [[ -e $pin ]]; then
        local fp
        fp=$(fingerprint)
        codesign --verify -R="certificate leaf = H\"$fp\"" "$file" ||
            fail "Подпись не совпадает с выбранным сертификатом FnType"
    fi
}

case "${1:-}" in
    setup) setup "${2:-}" ;;
    sign)
        app=$2
        if [[ -e $pin && -z ${FNTYPE_SIGN_ID:-} ]]; then
            identity=$(fingerprint)
            set -- --keychain "${3:-$HOME/Library/Keychains/login.keychain-db}"
        else
            identity=${FNTYPE_SIGN_ID:--}
            set --
        fi
        codesign "$@" --force --sign "$identity" --timestamp=none --options runtime \
            --entitlements assets/entitlements.plist "$app"
        codesign --verify --deep --strict --verbose=2 "$app"
        ;;
    check)
        verify "$2"
        [[ -e ${3:-} ]] || exit 0
        old=$(requirement "$3")
        new=$(requirement "$2")
        [[ -n $old && -n $new ]] || fail "Не удалось проверить подпись FnType"
        if [[ $old == cdhash\ * && ${4:-} == --migrate && -e $pin ]]; then
            echo 'Первый переход с временной подписи. macOS может ещё раз запросить разрешения.'
        elif [[ $old == cdhash\ * && $new == cdhash\ * && ! -e $pin ]]; then
            echo 'Временная подпись. Для постоянной подписи запустите scripts/fntype setup.' >&2
        else
            [[ $old == "$new" ]] || fail "Подпись FnType изменилась. Установленная копия сохранена."
            codesign --verify -R="$old" "$2"
            codesign --verify -R="$new" "$3"
        fi
        ;;
    *) fail "Использование: scripts/signing.sh setup | sign APP | check APP [OLD_APP]" ;;
esac
