# /// script
# requires-python = ">=3.12,<3.14"
# dependencies = ["numpy==2.5.5", "pyarrow==27.0.0", "soundfile==0.14.0", "rapidfuzz==4.0.1", "num2words==0.5.14", "sherpa-onnx==2.0.4"]
# ///
"""Optional developer benchmark. Fetches public test data only, never uses the microphone."""

import argparse
import hashlib
import io
import random
import re
import subprocess
import tempfile
from pathlib import Path

import pyarrow.parquet as pq
import soundfile as sf
from num2words import num2words
from rapidfuzz.distance import Levenshtein

ROOT = Path(__file__).resolve().parents[1]
SETS = {
    "ru": (
        "datasets/bond005/sova_rudevices/resolve/d9197eacfb0afff29d90a2d4e7d0d98a5dfb54bc/data/test-00000-of-00002-e3baf0fee2116c5f.parquet",
        "800b6096353f6c584910c518ab0f6e7ae8149cc3c2dcb184aefd20061a8e5f2f",
    ),
    "crowd": (
        "datasets/bonlime/golos-test/resolve/ce3c06f0b17979a1d8295a1cbc73396b8e9b0040/crowd/test-00000-of-00003.parquet",
        "c96d5accdc60a7b245ec4c786fa0cb4699d39e5639a89f733764d28ccf973fe7",
    ),
    "ruls": (
        "datasets/istupakov/russian_librispeech/resolve/a519c986bb3342cc8136d3d14e5ad8a4f1e1a2bd/data/test-00000-of-00001.parquet",
        "1b35ad3cf42481a81ac5f9b69ea8533923ae79b12dc5f005173401b5c08445d1",
    ),
}
NVIDIA = {
    "para": (
        "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/47ae16ffe8296c615b38407145d645adf5f9e8c0",
        "269c3819b33395c9a85b68afa6378d76cb52ccb2f38cb9e657285c23e0a1ebe8",
        "0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5",
        "cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98",
        "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    ),
    "nemo": (
        "csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11/resolve/b3a4dbde84fba1a13cb4270e6730b525ac6a2db6",
        "e1b39e5e16bef578a54ed2fba5f031438e000cc36c3ea2ca49d55699d5baebd4",
        "19f9c98fc6d0a2c33a65a43b36fdb2e914c26c0aa9764be3aebc502a1e982fb0",
        "4101c7c679a0bc30483794b27a059e34e79232aa2068d78d51231a22c8b0d7ce",
        "729cc103155bafa785f9cd45746cd41cabe97eab7182fc04d594129587958f8a",
    ),
}


MLX = {
    "unified": (
        "nemotron-labs-unified-asr-0.6b-8bit",
        "b7108f135cd732fbdf86af5fa7bc8a30f38cb069",
        {
            "config.json": "80390af72c328fcfa17d650ed40ddab8e5d3fe54e41e87c6ebc17a7abae24f1e",
            "model.safetensors": "cdf9255ea3cb10e9940195a41776624f31a430cad25d433d5c7c00bbd84d9d21",
            "tokenizer.model": "f910aa78502daf04410654c3211180e6f83aafd6ef23a38739f25b6568421ba7",
            "vocab.txt": "332f1de681e281f857ee125392d536a1b8a1bfcada93d7e3f68e2a006ca84dc1",
        },
    ),
    "qwen": (
        "Qwen3-ASR-0.6B-8bit",
        "89e96d92ba34aca20b3e29fb10cc284097d1219f",
        {
            "chat_template.json": "75a8cfca24f00de72d796fbfed6858fc9614ef3dabd8696684cc3bc03a9c58ff",
            "config.json": "5d104a945fed08728ab010f12bf3ce5ab4d0794bba276d81bff5bd83ae9d2be0",
            "generation_config.json": "1da527824d81e07118facff437e03f2e24a23311e3bdeb2368973fe77e5f275c",
            "merges.txt": "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
            "model.safetensors": "b5bfe4abc1b4c6e58b633096682ec2b6297298add1527119936107d211adf0e8",
            "model.safetensors.index.json": "caa32ece76c395ba241533eb4aceb0efbc72488ef3d8d2fd3c677ce068dad57d",
            "preprocessor_config.json": "45e120a4eda2c20c5d7f2ea9354e63536bf35e27aa573fb7cdf78017b378770d",
            "tokenizer_config.json": "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
            "vocab.json": "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
        },
    ),
}


def fetch(folder, source, sha):
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / source.rsplit("/", 1)[1]
    if not path.exists():
        with tempfile.TemporaryDirectory(dir=folder) as temp:
            tmp = Path(temp) / path.name
            subprocess.run(
                [
                    "curl",
                    "-fsSL",
                    "--retry",
                    "3",
                    "--max-time",
                    "1200",
                    f"https://huggingface.co/{source}",
                    "-o",
                    tmp,
                ],
                check=True,
            )
            verify(tmp, sha)
            tmp.replace(path)
    else:
        verify(path, sha)
    return path


def verify(file, expected):
    with file.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError(f"SHA-256 не совпал для {file}")


def samples(cache, tmp):
    for key, spec in SETS.items():
        table = pq.ParquetFile(fetch(cache / key, *spec))
        indices = set(
            random.Random(20261222).sample(range(table.metadata.num_rows), 64)
        )
        start = 0
        for batch in table.iter_batches(batch_size=64):
            for i in range(start, start + len(batch)):
                if i not in indices:
                    continue
                row = batch.slice(i - start, 1).to_pylist()[0]
                pcm, rate = sf.read(io.BytesIO(row["audio"]["bytes"]), dtype="float32")
                if rate != 16000 or pcm.ndim != 1:
                    raise ValueError("Нужна запись 16 кГц, моно")
                file = tmp / f"{key}-{i:04d}.wav"
                sf.write(file, pcm, rate, subtype="PCM_16")
                yield file, row["transcription" if key == "ru" else "text"]
            start += len(batch)


def nvidia(cache, key, files):
    import numpy as np
    import sherpa_onnx as so

    base, *hashes = NVIDIA[key]
    names = ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"]
    settings = {
        name.split(".")[0]: str(fetch(cache / key, f"{base}/{name}", sha))
        for name, sha in zip(names, hashes, strict=True)
    }
    settings.update(num_threads=2, feature_dim=128)
    if key == "para":
        model = so.OfflineRecognizer.from_transducer(
            **settings, model_type="nemo_transducer"
        )
    else:
        model = so.OnlineRecognizer.from_transducer(**settings)
    for file in files:
        waveform, rate = sf.read(file, dtype="float32")
        stream = model.create_stream()
        if key == "para":
            stream.accept_waveform(rate, waveform)
            model.decode_stream(stream)
            yield stream.result.text
        else:
            stream.set_option("language", "ru")
            stream.accept_waveform(rate, np.zeros(5120, np.float32))
            stream.accept_waveform(rate, waveform)
            stream.accept_waveform(rate, np.zeros(12800, np.float32))
            stream.input_finished()
            while model.is_ready(stream):
                model.decode_stream(stream)
            yield model.get_result(stream)


def apple_silicon(cache, key, files):
    try:
        import mlx.core as mx
        from mlx_audio.stt import load
    except ImportError as exc:
        raise RuntimeError("Добавьте --with mlx-audio==0.6.13 после uv run") from exc

    name, revision, hashes = MLX[key]
    folder = cache / name
    for filename, sha in hashes.items():
        fetch(folder, f"mlx-community/{name}/resolve/{revision}/{filename}", sha)
    mx.set_cache_limit(300 * 1024**2)
    model = load(str(folder.resolve()))
    options = (
        {"language": "ru"}
        if key == "unified"
        else {"language": "Russian", "temperature": 0.0, "max_tokens": 192}
    )
    for file in files:
        yield model.generate(str(file), verbose=False, **options).text


def words(text, expand):
    def spell(match):
        digits = match[0]
        if digits[0] == "0" or len(digits) >= 10:
            return " ".join(num2words(int(d), lang="ru") for d in digits)
        return num2words(int(digits), lang="ru")

    text = text.lower().replace("ё", "е")
    if expand:
        text = re.sub("[0-9]+", lambda m: " " + spell(m) + " ", text)
    return re.findall("[a-zа-я0-9]+", text)


def score(refs, hypotheses, expand):
    errors = count = 0
    for ref, hyp in zip(refs, hypotheses, strict=True):
        tokens = words(ref, expand)
        errors += Levenshtein.distance(tokens, words(hyp, expand))
        count += len(tokens)
    return f"{errors}/{count} ({100 * errors / count:.2f}%)"


def main():
    parser = argparse.ArgumentParser(
        description="Сравнение на 192 публичных русских записях"
    )
    parser.add_argument(
        "--bin", type=Path, default=ROOT / "dist/FnType.app/Contents/MacOS/FnType"
    )
    parser.add_argument("--cache", type=Path, default=ROOT / "target/bench-ru")
    parser.add_argument(
        "--models",
        nargs="+",
        choices=["gigaam", "ru", *NVIDIA, *MLX],
        default=["gigaam", "ru"],
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        files, refs = zip(*samples(args.cache, Path(tmp)), strict=True)
        for model in args.models:
            if model in NVIDIA:
                texts = list(nvidia(args.cache, model, files))
            elif model in MLX:
                texts = list(apple_silicon(args.cache, model, files))
            else:
                process = subprocess.run(
                    [args.bin, "--transcribe", model, *files],
                    check=False,
                    capture_output=True,
                    text=True,
                )
                if process.returncode:
                    raise RuntimeError(process.stderr)
                texts = process.stdout.splitlines()
            if len(texts) != len(files):
                raise ValueError("Число расшифровок не совпало")
            print(f"{model}: WER после раскрытия чисел, затем WER с цифрами")
            for name, section in zip(
                [*SETS, "all"],
                [slice(i, i + 64) for i in (0, 64, 128)] + [slice(None)],
                strict=True,
            ):
                print(
                    name,
                    *(score(refs[section], texts[section], n) for n in (True, False)),
                    flush=True,
                )


if __name__ == "__main__":
    main()
