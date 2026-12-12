---
title: Voice
description: Talk to kleene instead of typing: recognition and a voice of your own, on your computer.
---

# Voice

`/voice` (or `kleene --voice`) lets you talk instead of typing, on macOS, Linux
and Windows; everything runs on your computer. Say a model's name, «Клод» or «Кодекс», then
what to do: a tone confirms the name, two tones the prompt once you have been
quiet for two seconds. The prompt goes to the main conversation, to Claude
Code or Codex as named, and the result is said aloud. For twenty seconds after
an answer a follow-up needs no name. «Стоп» silences it, «отмена» drops a
dictation or stops the run, «повтори», «подробнее» and «новая сессия» do what
they say after a name. A permission is asked aloud: «да», «да, всегда», «нет»,
or «прочитай целиком» for the whole command; the keyboard answers it as well.

It needs whisper.cpp's `whisper-server` on the path (`brew install whisper-cpp`
on macOS) and the model
[`ggml-large-v3-turbo.bin`](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin)
in `~/.cache/kleene/voice/` (or `KLEENE_WHISPER_MODEL`).

It speaks with a voice of its own: [BlueTTS](https://huggingface.co/notmax123/BlueV3-onnx) (MIT), Russian and
English, run on your computer's processor (its model, 220 MB, is fetched once to `~/.cache/kleene/voice/blue/`).
Two files say how, both written out to `~/.config/kleene/` at the first start and yours from then on:

| File | What it is |
| --- | --- |
| `voice.json` | The voice: a print made from a recording of someone speaking. Put another voice's file there to change it; remove it and the system's voice speaks (the table below). `KLEENE_VOICE` names another file. |
| `speech.toml` | How words are said that would be said wrong: which vowel a word is stressed on («деплОй»), two words written as one («бэкофис»), names written as they are said (`nginx` is "engine X"), numbers in the genitive («до 82 раз»). Read at each start: nothing is built. |

`KLEENE_VOICE_SPEED` (0.5 to 2; 1.1 unless said) is how fast it speaks, `KLEENE_VOICE_LIVE` (0 to 1) how lively.
`kleene voice say "a text" --out a.wav` says a text into a sound file, to hear a voice or a rule without a
microphone; `kleene voice reset` puts both files back as they came. A newer kleene replaces only a file you have
not changed.

| System | The microphone and the speakers | Speech without a voice file |
| --- | --- | --- |
| macOS | A small app of kleene's own, built at the first start (Xcode's command line tools); macOS asks permission for it once. What it plays is taken out of what it hears, so you can speak over the voice | `say` |
| Linux | The default devices (ALSA, or PulseAudio and PipeWire through it) | `espeak-ng` |
| Windows | The default devices (WASAPI) | Windows's own synthesizer |

On Linux and Windows nothing takes the voice out of what the microphone hears,
so the microphone is given silence while the voice speaks: wait for it to
finish, or stop it from the keyboard. Speech
quieter than yours by 10 dB is taken for the room's and ignored;
`KLEENE_VOICE_LEVEL` (dB) fixes that line. Recognition expects Russian with
English terms.

Large pastes appear as `[Pasted text · N lines]`; the model receives the full text.
The footer shows the actual effort of the agent being viewed and returns to the
configured default when its run ends.
