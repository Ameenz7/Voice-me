# Voice Me

A Linux desktop studio for text to speech and voice cloning. Everything runs on your computer, on the
processor, with [NeuTTS Mini 1](https://github.com/neuphonic/neutts). The network is used only to
download the model once.

**[Website, with voice samples](https://ameenz7.github.io/Voice-me/)**

![The Studio, playing a script with the spoken word highlighted](docs/screenshots/studio.png)

- **Speech as it is made:** playback starts while the rest is still being generated.
- **Your own voices:** clone a voice from 5 to 8 seconds of speech, recorded or imported.
- **20 built-in voices** in nine languages. Japanese needs an extra download, in Settings.
- **Word highlighting, waveform, seeking, WAV export and history.**
- **No GPU needed.**

| Voices | New voice |
| --- | --- |
| ![Voices](docs/screenshots/voices.png) | ![New voice](docs/screenshots/new-voice.png) |
| **History** | **Light appearance** |
| ![History](docs/screenshots/history.png) | ![Light appearance](docs/screenshots/studio-light.png) |

## Install

Download the `.deb` from [Releases](https://github.com/Ameenz7/Voice-me/releases), then:

```sh
sudo apt install ./voice-me_0.1.0-1_amd64.deb
```

It is made on Debian 13 and needs a similarly recent system (glibc 2.39 or newer) and a 64-bit Intel or
AMD processor with AVX2.

| Shortcut | |
| --- | --- |
| `Ctrl+Enter` | Generate |
| `Space`, or `Ctrl+P` while writing | Play or pause |
| `Esc` | Stop |
| `Ctrl+N` | New script |
| `Ctrl+1` to `Ctrl+4` | Studio, Voices, History, Settings |

## Build

Needs Rust, CMake 3.20+, GCC 11+ or clang 16+, and the development packages
`libasound2-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libwayland-dev`.
The first build downloads the ICU sources that the engine uses.

```sh
git submodule update --init --recursive
cargo run --release
scripts/package.sh     # target/debian/*.deb, needs cargo-deb
```

The processor needs AVX2. On the first run the app asks for a Hugging Face token to download the model
(122 MB), after you accept its terms.

## Layout

| Path | What it does |
| --- | --- |
| `src/neutts.rs`, `src/ffi.rs` | The engine, behind the `SpeechBackend` trait |
| `src/engine.rs` | The inference thread: jobs in, events out |
| `src/audio/` | Playback, recording, clean-up, import and export |
| `src/store.rs` | Settings, voices and history, as files |
| `src/models.rs` | Model download |
| `src/ui/` | The window, one file per page |

Data is in `~/.local/share/voice-me`, settings in `~/.config/voice-me`.

`cargo run --release --example core_check` and `--example stress` test the engine and playback without
the window. `cargo run --features driver` lets a script control it.

## Licences

Voice Me's own code is under the [MIT License](LICENSE).

The engine and model are under the NeuTTS Open License 1.1: commercial use is limited to organisations
with under $1M in yearly revenue. The built-in voices are credited in `VOICES.md`. Only clone a voice
with the speaker's permission.

The colours are GPUI Kit's Hybrid theme, by Andrew Wong.
