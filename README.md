# FnType

[Русский](README.ru.md) · [Install](#install) · [Dictate](#dictate) · [Settings](#settings) · [Troubleshooting](#troubleshooting) · [Update](#update)

**Press Fn twice, speak, then press Fn twice again.** FnType types the full transcript at your cursor. It recognizes English and Russian offline on your Mac.

<img src="docs/draft.png" alt="FnType showing a voice meter, the two latest words and a timer" width="365">

[Watch the 7-second demo with sound](docs/panel.mp4) · [Compare six speech models](docs/recognition.md)

## Install

FnType builds from source. You’ll need **macOS 14 or later**, Xcode Command Line Tools, Rust 1.92 or later with `rustfmt` and Clippy, and either CMake or `uv`. Tested on Apple silicon with macOS 27.2.

```sh
git clone https://github.com/mistfield/fntype.git ~/Projects/fntype
cd ~/Projects/fntype
./scripts/fntype setup
```

Setup downloads about **787 MiB** of model files on the first build, verifies them, runs the tests and opens `~/Applications/FnType.app`. It also creates a local signing certificate in your login keychain for future updates. macOS may ask you to allow `codesign` to use the key.

<details>
<summary>Already cloned the repository or missing a build tool?</summary>

In an existing checkout, run `./scripts/fntype setup` from the project root. If you have `uv`, the build can install CMake locally. To add the test tools to a Rust installation managed by rustup, run `rustup component add rustfmt clippy`.

The tests use the macOS voices **Milena** and **Samantha**. List installed voices with `say -v '?'`. If a voice is missing, download it in macOS speech settings before running setup again.

</details>

## Dictate

1. Click **Разрешить** (Allow) next to **Микрофон** (Microphone) and **Универсальный доступ** (Accessibility). If macOS also requests **Input Monitoring**, allow it for the global shortcut. Wait for two green checkmarks.
2. Click the test field and double-tap **Fn** (🌐). The timer shows `–:––` while the microphone starts. Start speaking at `0:00`.
3. Double-tap **Fn** again to insert the text. FnType never presses Enter. Press **Esc** during recording or recognition to cancel.
4. Click **Готово** (Done) and try the same shortcut in your editor.

Five dots in the menu bar mean FnType is idle. During recording the bars follow your voice. The panel stays at the bottom as you switch desktops. With live text on, the last two words appear in one line. Older words slide away unless Reduce Motion is enabled.

**Keep the cursor in the original field.** If FnType detects a focus change, it skips insertion. Choose **Скопировать последний текст** (Copy last text) from the menu for up to five minutes. Some editors provide limited focus information.

## Settings

Click the menu bar icon to change settings. The interface is in Russian.

| Menu item | What it does |
| --- | --- |
| **Модель** | GigaAM v4 (default) recognizes English and Russian. With Whisper, choose Russian, English or automatic language detection per recording. |
| **Показывать текст во время диктовки** | GigaAM shows the last two words by default. Turn this off for a compact meter and timer. Whisper returns text after you stop. |
| **Остановить после 2 с тишины** | Stop after two seconds of silence. Off by default. Each recording can last up to five minutes. |
| **Вставлять через буфер (⌘V)** | Try this if your editor rejects direct input. It replaces the clipboard contents with your transcript. |

<details>
<summary>What stays on my Mac?</summary>

FnType uses the default audio input only during dictation. It processes audio in memory and works offline after installation. It saves preferences, keeps no audio files or dictation history and does not log keystrokes. The last result clears after about five minutes, on display sleep, session switch or quit. Text you copy remains on the system clipboard.

By default, FnType uses Accessibility or sends Unicode directly to the target app. It refuses to start in detected password fields or while secure input is active.

The app bundles [GigaAM v4](https://huggingface.co/ai-sage/GigaAM-v4) in [ONNX INT8](https://huggingface.co/Tdhdcd/gigaam-v4-rnnt-stream-int8-onnx) (239 MiB), [Whisper Large v3 Turbo Q5_0](https://huggingface.co/ggerganov/whisper.cpp) (547 MiB) and [Silero VAD](https://huggingface.co/ggml-org/whisper-vad) for speech detection. The selected recognizer unloads after two idle minutes.

</details>

## Troubleshooting

<details>
<summary>Fn changes the keyboard layout, opens emoji or starts Apple Dictation</summary>

In **System Settings → Keyboard**, set **Press 🌐 key to** to **Do Nothing**. Check the [Apple Dictation shortcut](https://support.apple.com/en-gb/guide/mac-help/mh40584/27/mac/27) too. FnType leaves these settings unchanged.

</details>

<details>
<summary>Double-tapping Fn does nothing</summary>

Open FnType again or choose **Настройка и проверка…** (Setup and test). Check both green marks. Click the test field and tap Fn twice, leaving less than half a second between taps. Holding Fn or combining it with another key won’t start dictation.

To try dictation without the shortcut, choose **Начать диктовку** (Start dictation) in the menu, speak, then choose **Завершить и вставить** (Finish and insert).

If permissions look enabled after an update but FnType still reports missing access, reopen the app. If Accessibility is still missing, remove only the FnType entry in the settings pane opened by the app. Click **+**, press **⌘⇧G**, enter `~/Applications/FnType.app` and enable it again.

</details>

<details>
<summary>The first words appear late or the panel only shows a timer</summary>

The model can take a moment to load on first use or after a break. You can speak as soon as the timer shows `0:00`. For live text, select **GigaAM v4** and enable **Показывать текст во время диктовки**.

</details>

## Update

`git pull` fetches the latest source. `upgrade` builds and tests your local checkout, verifies the signature and saves the previous app in `dist/backups/` before replacing it. Finish any active dictation first.

```sh
cd ~/Projects/fntype
git pull --ff-only
./scripts/fntype upgrade
./scripts/fntype status
```

<details>
<summary>Use fntype status and fntype upgrade from any folder</summary>

If `~/.local/bin` is on your `PATH`, create this shortcut once. Keep the checkout in place while using the shortcut.

```sh
mkdir -p ~/.local/bin
ln -s "$HOME/Projects/fntype/scripts/fntype" ~/.local/bin/fntype
```

</details>

To uninstall, quit FnType from its menu and move `~/Applications/FnType.app` to the Trash. The source folder and signing identity stay on your Mac.

## Development

<details>
<summary>Test recognition and text insertion without a microphone</summary>

After installation, use the macOS voice Samantha to create a temporary WAV. `--stream` displays timed drafts followed by `final`. The last line checks the transcript in an isolated AppKit field.

```sh
bin="$HOME/Applications/FnType.app/Contents/MacOS/FnType"
wav="$(mktemp -d)/example.wav"
say -v Samantha -o "$wav" --file-format=WAVE --data-format=LEI16@16000 "Please make a note about the meeting tomorrow morning at ten."
"$bin" --stream "$wav"
"$bin" --transcribe gigaam "$wav" | "$bin" --test-field
```

`--transcribe` accepts WAV files up to five minutes long. For Whisper, replace `gigaam` with `ru`, `en` or `auto`. The test field leaves your clipboard and other apps alone.

</details>

<details>
<summary>Build, test and install manually</summary>

Quit the running app before a manual replacement. To build and test only, skip the last line.

```sh
cd ~/Projects/fntype
./scripts/build.sh
./scripts/test.sh
./scripts/install.sh --built
```

The build checks `models/` and the Whisper cache at `~/.cache/whisper.cpp/`, downloads missing files from Hugging Face and verifies SHA-256 hashes. The resulting `dist/FnType.app` includes its models and runs without Python or developer tools.

</details>

<details>
<summary>Local signing and upgrades</summary>

`setup` creates a ten-year certificate and imports a non-exportable private key into the login keychain. Only the certificate fingerprint goes into `~/Library/Application Support/FnType/signing.sha1`. Keep both on this Mac. System trust settings stay unchanged.

Before setup, manual builds use an ad hoc signature. The first switch to the persistent signature may trigger another permission prompt. Later updates verify that both builds meet each other’s [macOS signing requirements](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/). A missing key or incompatible signature stops installation before the app restarts. `FNTYPE_SIGN_ID` selects a different identity for one build. The installer still checks it.

This workflow is for personal builds. Distributing the app to other Macs requires separate preparation.

</details>
