# Russian speech recognition in FnType

[Русский](recognition.ru.md) · [Back to FnType](../README.md) · [Benchmark archive](#benchmark-archive)

[**GigaAM v4**](https://huggingface.co/ai-sage/GigaAM-v4) made the fewest errors on these 192 Russian recordings. As of version 0.4 it is the only recognizer in FnType.

## Results

The test covered **1,716 reference words** in 15 minutes and 21 seconds of audio. A lower word error rate (WER) means fewer words were substituted, omitted or added.

| Model | Overall WER | Errors | RuDevices | Golos Crowd | LibriSpeech |
| --- | ---: | ---: | ---: | ---: | ---: |
| GigaAM v4 RNN-T INT8 | **5.48%** | 94 | **10.47%** | 6.21% | **2.64%** |
| [Parakeet TDT v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) | 11.25% | 193 | 18.38% | **2.96%** | 10.66% |
| [Nemotron Labs Unified](https://huggingface.co/nvidia/nemotron-labs-unified-asr-0.6b) | 12.41% | 213 | 22.01% | **2.96%** | 10.99% |
| [Whisper Large v3 Turbo](https://huggingface.co/ggerganov/whisper.cpp) | 14.28% | 245 | 23.08% | 14.79% | 9.56% |
| [Nemotron 3.5 Streaming](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b) | 20.40% | 350 | 23.50% | 15.68% | 20.55% |
| [Qwen3-ASR](https://huggingface.co/Qwen/Qwen3-ASR-0.6B) | 23.72% | 407 | 24.36% | 21.01% | 24.40% |

**The winner depends on the recording.** On Golos Crowd, Parakeet and Nemotron Labs Unified tied at 10 errors in 338 words. Audiobooks account for over half of the reference words. Looking only at RuDevices and Golos Crowd, GigaAM still ranked first with 70 errors in 806 words (8.68%). Parakeet came second with 96 (11.91%).

The measurements date from **December 22, 2026** on a Mac with an Apple A18 Pro and 8 GB of memory. The GigaAM result used FnType **0.2.0** and the Whisper result used **0.1.1**. These figures describe the tested builds. Voice, microphone, vocabulary and possible overlap with training data can all affect results. English accuracy, punctuation and number formatting need separate tests.

<details>
<summary>Recordings and scoring</summary>

The benchmark used 64 public recordings each from [SOVA RuDevices](https://huggingface.co/datasets/bond005/sova_rudevices), [Golos Crowd](https://huggingface.co/datasets/bonlime/golos-test) and [Russian LibriSpeech](https://huggingface.co/datasets/istupakov/russian_librispeech). The script sampled the first test file of each dataset with `random.Random(20261222).sample` and wrote temporary 16 kHz mono PCM16 WAVs.

WER is the sum of word substitutions, deletions and insertions across recordings divided by the total number of reference words. Longer recordings with more words therefore carry more weight.

Scoring ignores case and punctuation, treats `ё` as `е` and spells out numbers in Russian. Numbers with a leading zero or at least ten digits are read digit by digit. The conversion does not handle grammatical case, dates or special pronunciations. Keeping numbers as digits gives overall WERs of 8.39%, 11.36%, 12.53%, 16.78%, 20.51% and 23.89% in table order.

</details>

<details>
<summary>Model versions and inference settings</summary>

- **GigaAM v4** used the [ONNX INT8 export](https://huggingface.co/Tdhdcd/gigaam-v4-rnnt-stream-int8-onnx) with Silero speech detection and FnType’s final pass.
- **Whisper Large v3 Turbo** used Q5_0 weights with Russian selected.
- **Parakeet TDT 0.6B v3** used the [offline sherpa-onnx export](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8). **Nemotron 3.5 ASR Streaming 0.6B** used the [160 ms streaming export](https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11) with Russian selected, 320 ms of leading silence and 800 ms of trailing silence. Both INT8 models used two CPU threads. Nemotron’s score comes from the streaming pass alone.
- **[Nemotron Labs Unified ASR 0.6B](https://huggingface.co/mlx-community/nemotron-labs-unified-asr-0.6b-8bit)** and **[Qwen3-ASR 0.6B](https://huggingface.co/mlx-community/Qwen3-ASR-0.6B-8bit)** ran on Apple silicon with 8-bit MLX weights, `mlx-audio 0.6.13` and whole utterances. Unified used `ru`. Qwen used `Russian`, temperature 0 and a 192-token limit per utterance.

[T-one](https://huggingface.co/t-tech/T-one) targets Russian telephone speech and was outside this comparison.

</details>

## Long dictations

A live preview trades some accuracy for speed. In a separate test of the same GigaAM export without speech detection, WER was **9.73%** at a 160 ms step, **8.97%** at 320 ms and **5.42%** on whole utterances.

FnType 0.4 processes audio in chunks without displaying drafts. Once 24 seconds have accumulated, it searches for a quiet spot between seconds 18 and 22 and sends audio up to the midpoint of that spot to the recognizer. The remaining samples start the next chunk.

## Benchmark archive

Commit [`9888caa`](https://github.com/mistfield/fn-type/tree/9888caa5e8f0331864dcd297b5775d253bc6fdf4) preserves the [benchmark script](https://github.com/mistfield/fn-type/blob/9888caa5e8f0331864dcd297b5775d253bc6fdf4/scripts/bench_ru.py) and [run instructions](https://github.com/mistfield/fn-type/blob/9888caa5e8f0331864dcd297b5775d253bc6fdf4/docs/recognition.md#run-the-benchmark). Use that checkout for the experiment. The Whisper result came from a separate build of FnType 0.1.1.

For a quick check of the current recognizer, follow the [local test instructions](../README.md#development). The test uses synthetic speech and requires no benchmark datasets.
