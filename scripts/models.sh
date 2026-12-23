#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p models
file=models/silero.onnx
hash=1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3
if ! test -f "$file"; then
    tmp=$(mktemp models/.silero.XXXXXXXX)
    trap 'rm -f "$tmp"' EXIT
    curl -fL --retry 3 --connect-timeout 15 --max-time 120 \
        https://raw.githubusercontent.com/snakers4/silero-vad/v6.2/src/silero_vad/data/silero_vad.onnx -o "$tmp"
    printf '%s  %s\n' "$hash" "$tmp" | shasum -a 256 -c -
    mv "$tmp" "$file"
    trap - EXIT
else
    printf '%s  %s\n' "$hash" "$file" | shasum -a 256 -c -
fi

# Dynamic-context RNN-T export.
verify_gigaam() (
    cd "$1"
    shasum -a 256 -c - <<'HASHES'
5fd2b06f0a83b1206d88b2a32c5785bcdf261005cc176aa65b74c4d94ca3ac84  frontend.onnx
edbf6dea84cdf5fc769026db8ea2ed9cdb095c30b06d9543576d8e7b28596d30  step.onnx
087ea392f825547ecc707e37f091d31ab211ec3ca2ee23dd86298d07621d4545  decoder.onnx
4964b0a350f35c78da1d100705b83fe05dfdf95e8535b970192985385f366ed7  joint.onnx
73b3f2e0d0eca5d15cf153d5611108ac8f3552926c2c58df16679ec6829a2c3d  pieces.txt
HASHES
)
if test -d models/gigaam-v4; then
    verify_gigaam models/gigaam-v4
else
    tmp="$(mktemp -d models/.gigaam.XXXXXXXX)"
    trap 'rm -rf "$tmp"' EXIT
    echo "Загружаю GigaAM v4"
    curl -fL --retry 3 --connect-timeout 15 --max-time 1200 \
        'https://huggingface.co/Tdhdcd/gigaam-v4-rnnt-stream-int8-onnx/resolve/8bfa195d60dac36259ad86d1a5ac0e2d9e1a0bad/gigaam-v4-rnnt-stream-int8.tar' \
        -o "$tmp/v4.tar"
    printf '%s  %s\n' 819f8f3bf414c6316543119b3658c8d30d5eac038205f961d08c19518ade13a5 "$tmp/v4.tar" | shasum -a 256 -c -
    mkdir "$tmp/model"
    tar -xf "$tmp/v4.tar" -C "$tmp/model" frontend.onnx step.onnx decoder.onnx joint.onnx pieces.txt
    verify_gigaam "$tmp/model"
    mv "$tmp/model" models/gigaam-v4
fi
