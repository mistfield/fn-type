#!/bin/sh
# Purely local integration fixtures. No physical keys, live input or pasteboard access.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
bin="${1:-dist/FnType.app/Contents/MacOS/FnType}"
if ! test -x "$bin"; then
    scripts/build.sh
fi
scripts/models.sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
temp="$(mktemp -d "$PWD/target/verification.XXXXXXXX")"
trap 'rm -rf "$temp"' EXIT
say -v Milena -r 175 -o "$temp/ru.aiff" 'Привет! Это проверка голосового ввода. Мне нужно напечатать этот текст в открытом окне.'
say -v Samantha -o "$temp/en.aiff" 'Please make a note about the meeting tomorrow morning at ten.'
afconvert -f WAVE -d LEI16@48000 -c 2 "$temp/ru.aiff" "$temp/ru.wav"
afconvert -f WAVE -d LEI16@16000 -c 1 "$temp/en.aiff" "$temp/en.wav"
export FNTYPE_TEST_WAV="$temp/ru.wav"
cargo test --locked -- --include-ignored
"$bin" --stream "$temp/ru.wav" >"$temp/live"
awk -F '\t' '
    $1 == "final" { finals++; next }
    $1 + 0 > last && NF == 2 && length($2) && !finals { last=$1; drafts++; next }
    { bad=1 }
    END { exit (bad || drafts < 3 || finals != 1) }
' "$temp/live"
sed '$d' "$temp/live" | grep -qi 'голосового ввода'
tail -n 1 "$temp/live" | cut -f2- >"$temp/final"
grep -qi 'открытом окне' "$temp/final"
"$bin" --test-field <"$temp/final"
"$bin" --transcribe gigaam "$temp/en.wav" "$temp/ru.wav" >"$temp/bilingual"
head -n 1 "$temp/bilingual" | grep -qi 'make a note'
tail -n 1 "$temp/bilingual" | cmp - "$temp/final"
"$bin" --transcribe ru "$temp/ru.wav" >"$temp/transcript"
grep -qi 'голосового ввода' "$temp/transcript"
grep -qi 'открытом окне' "$temp/transcript"
"$bin" --test-field <"$temp/transcript"
printf '%s\n' 'На клавиатуре Fn 🌐. Проверка строки и эмодзи 🗣️.' | "$bin" --test-field
"$bin" --transcribe auto "$temp/en.wav" "$temp/ru.wav" >"$temp/multilingual"
head -n 1 "$temp/multilingual" | grep -qi 'make a note'
tail -n 1 "$temp/multilingual" | grep -qi 'голосового ввода'
cat "$temp/multilingual"
echo 'Проверки FnType пройдены.'
