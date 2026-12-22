#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p models
fetch_model() {
    file=$1
    checksum=$2
    path=$3
    dest="models/$file"
    if test ! -f "$dest"; then
        tmp="$(mktemp "models/.$file.XXXXXXXX")"
        trap 'rm -f "$tmp"' EXIT
        if test -r "$HOME/.cache/whisper.cpp/$file"; then
            cp -c "$HOME/.cache/whisper.cpp/$file" "$tmp" || cp "$HOME/.cache/whisper.cpp/$file" "$tmp"
        else
            echo "Загружаю $file"
            curl -fL --retry 3 --connect-timeout 15 --max-time 1200 \
                "https://huggingface.co/$path/$file" -o "$tmp"
        fi
        printf '%s  %s\n' "$checksum" "$tmp" | shasum -a 256 -c -
        mv "$tmp" "$dest"
        trap - EXIT
    else
        printf '%s  %s\n' "$checksum" "$dest" | shasum -a 256 -c -
    fi
}
fetch_model ggml-large-v3-turbo-q5_0.bin \
    394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2 \
    ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1
fetch_model ggml-silero-v6.2.0.bin \
    2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987 \
    ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b

# Dynamic-context RNN-T export. The same INT8 weights serve both passes.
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
