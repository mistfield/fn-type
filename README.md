# FnType

[Install](#install) · [Dictate](#dictate) · [Settings](#settings) · [Troubleshooting](#troubleshooting) · [Update](#update)

**Press Fn twice, speak, then press Fn twice again.** FnType copies the transcript and pastes it into the original field. It recognizes English and Russian offline on your Mac.

![Pearl in light mode and Dusk in dark mode. Bars show recording and a wave of dots shows processing.](docs/panels.png)

[Compare the panels with sound](docs/panel.mp4) · [Compare six speech models](docs/recognition.md)

## Install

FnType builds from source. You’ll need **macOS 14 or later**, Xcode Command Line Tools, Rust 1.92 or later with `rustfmt` and Clippy. Tested on Apple silicon with macOS 27.2.

```sh
git clone https://github.com/mistfield/fn-type.git ~/Projects/fntype
cd ~/Projects/fntype
./scripts/fntype setup
```

The first build needs internet access for Rust dependencies, ONNX Runtime and about **241 MiB** of model files. Setup verifies the models, runs the tests and opens `~/Applications/FnType.app`. Dictation works offline.

Setup creates a local signing certificate in your login keychain for future updates. macOS may ask you to allow `codesign` to use the key.

<details>
<summary>Already cloned the repository or missing a build tool?</summary>

In an existing checkout, run `./scripts/fntype setup` from the project root. To add the test tools to a Rust installation managed by rustup, run `rustup component add rustfmt clippy`.

The tests use the macOS voices **Milena** and **Samantha**. List installed voices with `say -v '?'`. If a voice is missing, download it in macOS speech settings before running setup again.

</details>

## Dictate

FnType’s setup window is in Russian.

1. Click the buttons on the right to grant **Microphone** access (first row) and **Accessibility** access (second row). If macOS also requests **Input Monitoring**, allow it for the global shortcut. Wait for two green checkmarks.
2. Click the test field and double-tap **Fn**. Start speaking after the chime. Dim dots indicate startup. The bars respond to your voice while recording. A wave of dots indicates processing.
3. Double-tap **Fn** again. FnType adds one trailing space, copies the finished text and sends one ⌘V to the original field if focus is unchanged. Otherwise paste manually. **Esc** cancels recording or processing.
4. Click the bottom-right button to close setup and try dictating in your editor.

There is no duration limit or automatic stop on silence. FnType prevents idle display sleep during dictation. If the microphone disconnects, it sounds an alert and tries to copy the available text without pasting it. Explicit sleep, a session change or cancellation discards the current recording.

## Settings

Reopen **FnType** from Spotlight or `~/Applications` for settings and history. It runs in the background without a menu bar icon.

- The panel follows macOS appearance, even during dictation. Light mode uses **Pearl** and dark mode uses **Dusk** with a solid black background. The panel unfolds from a droplet. After processing, the dots converge and the panel folds back into a droplet. With Reduce Motion enabled, these transitions only change opacity.
- Stopping without speech or pressing **Esc** closes the panel without a message and preserves the clipboard, selection and history. A warning icon indicates an error. Open **FnType** to see the details.
- **Ready chime.** Use the button just below the test field to turn the chime on or off. Interruption warnings stay enabled.
- **History.** FnType keeps up to 10 transcripts in memory. Use **‹** for older text and **›** for newer text. The button to the right of the arrows clears the history. The button below the arrows copies the selected transcript. Display sleep, a session change or quitting also clears the history. The clipboard keeps the last copied text.

GigaAM v4 recognizes speech and Silero VAD locates speech segments. Audio is processed locally in chunks. FnType does not save recordings or history to disk. Secure input and detected password fields block dictation.

## Troubleshooting

<details>
<summary>Fn changes the keyboard layout, opens emoji or starts Apple Dictation</summary>

In **System Settings → Keyboard**, set **Press 🌐 key to** to **Do Nothing**. Check the [Apple Dictation shortcut](https://support.apple.com/en-gb/guide/mac-help/mh40584/27/mac/27) too. FnType leaves these settings unchanged.

</details>

<details>
<summary>Double-tapping Fn does nothing</summary>

Open FnType again. Check both green marks. Click the test field and tap Fn twice, leaving less than half a second between taps. Holding Fn or combining it with another key won’t start dictation.

If permissions look enabled after an update but FnType still reports missing access, reopen the app. If Accessibility is still missing, remove only the FnType entry in the settings pane opened by the app. Click **+**, press **⌘⇧G**, enter `~/Applications/FnType.app` and enable it again.

</details>

## Update

`git pull` fetches the latest source. `upgrade` builds and tests your local checkout, verifies the signature and saves the previous app in `dist/backups/FnType-previous.zip` before replacing it. If the dictation panel is visible, the installer stops. Finish dictating and run `upgrade` again.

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

To uninstall, reopen FnType, click the bottom-left button to quit and move `~/Applications/FnType.app` to the Trash. The source folder and signing identity stay on your Mac.

## Development

The app and the installer’s `quit-idle` helper are written in Rust. The helper stays in `target/release/` and checks for an active dictation panel before requesting a restart. Shell scripts download the models, build and sign the app, and run the tests.

<details>
<summary>Test recognition and text insertion without a microphone</summary>

Create a WAV with the macOS voice Samantha and check the result in an isolated AppKit field.

```sh
bin="$HOME/Applications/FnType.app/Contents/MacOS/FnType"
wav="$(mktemp -d)/example.wav"
say -v Samantha -o "$wav" --file-format=WAVE --data-format=LEI16@16000 "Please make a note about the meeting tomorrow morning at ten."
"$bin" --transcribe gigaam "$wav" | "$bin" --test-field
```

This test uses a private pasteboard and sends no events to other apps.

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

The build verifies SHA-256 hashes in `models/` and downloads missing models from Hugging Face and GitHub. Installation removes the temporary copy in `dist/`.

</details>

<details>
<summary>Local signing and upgrades</summary>

`setup` creates a ten-year certificate and imports a non-exportable private key into the login keychain. Only the certificate fingerprint goes into `~/Library/Application Support/FnType/signing.sha1`. Keep both on this Mac. System trust settings stay unchanged.

Before setup, manual builds use an ad hoc signature. The first switch to the persistent signature may trigger another permission prompt. Later updates verify that both builds meet each other’s [macOS signing requirements](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/). A missing key or incompatible signature stops installation before the app restarts. `FNTYPE_SIGN_ID` selects a different identity for one build. The installer still checks it.

This workflow is for personal builds. Distributing the app to other Macs requires separate preparation.

</details>
