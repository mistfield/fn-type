# Распознавание русской речи в FnType

[English](recognition.md) · [К описанию FnType](../README.ru.md) · [Повторить проверку](#повторить-проверку)

[**GigaAM v4**](https://huggingface.co/ai-sage/GigaAM-v4) допустила меньше всего ошибок на 192 записях русской речи. С версии 0.4 это единственная модель распознавания в FnType.

## Результаты

В эталонных расшифровках **1716 слов**. Общая длительность аудио — 15 минут 21 секунда. Чем ниже доля ошибок по словам (WER), тем меньше слов модель заменила, пропустила или добавила.

| Модель | Общий WER | Ошибки | RuDevices | Golos Crowd | LibriSpeech |
| --- | ---: | ---: | ---: | ---: | ---: |
| GigaAM v4 RNN-T INT8 | **5,48 %** | 94 | **10,47 %** | 6,21 % | **2,64 %** |
| [Parakeet TDT v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) | 11,25 % | 193 | 18,38 % | **2,96 %** | 10,66 % |
| [Nemotron Labs Unified](https://huggingface.co/nvidia/nemotron-labs-unified-asr-0.6b) | 12,41 % | 213 | 22,01 % | **2,96 %** | 10,99 % |
| [Whisper Large v3 Turbo](https://huggingface.co/ggerganov/whisper.cpp) | 14,28 % | 245 | 23,08 % | 14,79 % | 9,56 % |
| [Nemotron 3.5 Streaming](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b) | 20,40 % | 350 | 23,50 % | 15,68 % | 20,55 % |
| [Qwen3-ASR](https://huggingface.co/Qwen/Qwen3-ASR-0.6B) | 23,72 % | 407 | 24,36 % | 21,01 % | 24,40 % |

**Лидер зависит от типа записи.** На Golos Crowd лучший результат у Parakeet и Nemotron Labs Unified. Обе модели допустили по 10 ошибок на 338 слов. Больше половины всех эталонных слов приходится на чтение книг. Если взять только RuDevices и Golos Crowd, GigaAM по-прежнему лидирует с 70 ошибками на 806 слов (8,68 %). Ближайший результат у Parakeet — 96 ошибок (11,91 %).

Замеры провели **22 декабря 2026 года** на Mac с Apple A18 Pro и 8 ГБ памяти. Для GigaAM использовали FnType **0.2.0**, для Whisper — **0.1.1**. Результаты относятся к этим сборкам. На точность влияют голос, микрофон, терминология и возможное пересечение открытых данных с обучающей выборкой. Качество английской речи, пунктуацию и оформление чисел нужно проверять отдельно.

<details>
<summary>Откуда записи и как считали ошибки</summary>

В выборке по 64 общедоступные записи из [SOVA RuDevices](https://huggingface.co/datasets/bond005/sova_rudevices), [Golos Crowd](https://huggingface.co/datasets/bonlime/golos-test) и [Russian LibriSpeech](https://huggingface.co/datasets/istupakov/russian_librispeech). Личные диктовки не использовали. [Скрипт](../scripts/bench_ru.py) выбирает строки из первого тестового файла каждого набора через `random.Random(20261222).sample` и записывает временные WAV в формате моно PCM16, 16 кГц.

Для расчёта WER скрипт складывает все замены, пропуски и лишние слова, затем делит сумму на общее количество эталонных слов. Поэтому записи с большим числом слов сильнее влияют на результат.

Сравнение игнорирует регистр и пунктуацию, приравнивает «ё» к «е» и раскрывает числа русскими словами. Числа с ведущим нулём или длиной от десяти цифр читаются по одной цифре. Преобразование не учитывает падежи, даты и особые способы произнесения чисел. Если оставить цифры как есть, общий WER в порядке таблицы составит 8,39 %, 11,36 %, 12,53 %, 16,78 %, 20,51 % и 23,89 %.

</details>

<details>
<summary>Версии и настройки моделей</summary>

- **GigaAM v4** работала в [формате ONNX INT8](https://huggingface.co/Tdhdcd/gigaam-v4-rnnt-stream-int8-onnx) с детектором речи Silero и итоговой обработкой FnType.
- **Whisper Large v3 Turbo** использовала веса Q5_0 с выбранным русским языком.
- Для **Parakeet TDT 0.6B v3** взяли [офлайн-экспорт sherpa-onnx](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8). Для **Nemotron 3.5 ASR Streaming 0.6B** — [потоковый экспорт с шагом 160 мс](https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11). Выбрали русский язык, добавили 320 мс тишины в начале и 800 мс в конце. Обе модели в формате INT8 работали на CPU в два потока. Для Nemotron оценили результат потока без второго прохода.
- **[Nemotron Labs Unified ASR 0.6B](https://huggingface.co/mlx-community/nemotron-labs-unified-asr-0.6b-8bit)** и **[Qwen3-ASR 0.6B](https://huggingface.co/mlx-community/Qwen3-ASR-0.6B-8bit)** обрабатывали целые фразы на Apple Silicon с весами MLX 8 бит через `mlx-audio 0.6.13`. Для Unified задали язык `ru`. Для Qwen — `Russian`, температуру 0 и лимит 192 токена на фразу.

[T-one](https://huggingface.co/t-tech/T-one) ориентирована на русскую телефонную речь. В этом сравнении её не измеряли.

</details>

## Как обрабатывается длинная речь

Быстрый черновик уступает в точности обработке целой фразы. В отдельном тесте того же экспорта GigaAM без детектора речи WER составил **9,73 %** при шаге 160 мс, **8,97 %** при шаге 320 мс и **5,42 %** при обработке целых фраз.

FnType 0.4 обрабатывает запись по частям без показа черновика. При накоплении 24 секунд звука приложение ищет тихий участок между 18-й и 22-й секундами и передаёт распознавателю звук до середины этого участка. Остаток переходит в следующую часть.

## Повторить проверку

Сначала соберите FnType. Затем из корня проекта выполните команду с помощью [uv](https://docs.astral.sh/uv/).

```sh
uv run --python 3.12 scripts/bench_ru.py --models gigaam para nemo
```

Без параметра `--models` скрипт проверяет только GigaAM. Для загрузки наборов данных и дополнительных моделей нужен интернет.

На Apple Silicon можно проверить ещё две модели MLX. Дополнительные веса займут примерно 1,6 ГиБ.

```sh
uv run --python 3.12 --with mlx-audio==0.6.13 scripts/bench_ru.py --models qwen unified
```

Для проверки установленной версии укажите `--bin ~/Applications/FnType.app/Contents/MacOS/FnType`.
