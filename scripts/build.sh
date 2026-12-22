#!/bin/sh
# Build a self-contained, locally signed macOS application.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target"
mkdir -p target dist
if ! command -v cmake >/dev/null && ! test -x target/build-tools/bin/cmake; then
    if command -v uv >/dev/null; then
        uv venv target/build-tools
        uv pip install --python target/build-tools/bin/python cmake==3.31.10
    else
        echo 'Для сборки нужен CMake. Установите его через brew install cmake.' >&2
        exit 1
    fi
fi
scripts/models.sh
cargo build --release --locked -j "${CARGO_BUILD_JOBS:-2}"
work="$(mktemp -d "$PWD/target/bundle.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
app="$work/FnType.app"
contents="$app/Contents"
resources="$contents/Resources"
icons="$work/FnType.iconset"
mkdir -p "$contents/MacOS" "$resources/Models" "$icons"
install -m 755 target/release/fntype "$contents/MacOS/FnType"
install -m 644 assets/Info.plist "$contents/Info.plist"
version=$(plutil -extract CFBundleShortVersionString raw "$contents/Info.plist")
if test "$(target/release/fntype --version)" != "FnType $version"; then
    echo 'Версии в Cargo.toml и Info.plist различаются.' >&2
    exit 1
fi
plutil -lint "$contents/Info.plist" assets/entitlements.plist
mkdir -p "$resources/Models/gigaam-v4"
for file in ggml-large-v3-turbo-q5_0.bin ggml-silero-v6.2.0.bin \
            gigaam-v4/frontend.onnx gigaam-v4/step.onnx gigaam-v4/decoder.onnx \
            gigaam-v4/joint.onnx gigaam-v4/pieces.txt; do
    cp -c "models/$file" "$resources/Models/$file" || cp "models/$file" "$resources/Models/$file"
done
cp -R assets/licenses "$resources/Licenses"
target/release/fntype --render-ui target/ui
for n in 16 32 128 256 512; do
    sips --resampleHeightWidth "$n" "$n" target/ui/icon.png --out "$icons/icon_${n}x${n}.png" >/dev/null
    sips --resampleHeightWidth "$((n*2))" "$((n*2))" target/ui/icon.png --out "$icons/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns -o "$resources/FnType.icns" "$icons"
scripts/signing.sh sign "$app"
if test -e dist/FnType.app; then
    test "$(plutil -extract CFBundleIdentifier raw dist/FnType.app/Contents/Info.plist)" = dev.mist.FnType
    mv dist/FnType.app "$work/previous.app"
fi
mv "$app" dist/
echo "Готово — $PWD/dist/FnType.app"
