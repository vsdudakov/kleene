---
title: Voice
description: "Talk to kleene instead of typing: recognition and a voice of your own, on your computer."
---

# Voice

`/voice` (or `kleene --voice`) lets you talk instead of typing, on macOS, Linux and Windows; everything
runs on your computer. It is made for work where the hands are busy: an artist keeps the pen and the mouse
in Blender, says what is needed, and hears the answer.

**A request has three words.** Say “**kleene**” («клини») and kleene listens: a tone says so, and the status line
shows it. Then say what you want, with any pauses: nothing is sent while you think. Say “**start**” («старт») and the
request is sent, with two tones; “**cancel**” («отмена») clears what you said and ends the listening. The two count
where they are a sentence of their own: after a pause, or at the end of what you say ("…and fix the footer. Start.");
"press the start button" inside a request is the request's own. Before the first word and after the sending nothing is
listened to.

> Kleene, run the tests and fix what fails… and update the changelog. Start.

("Kleene, send" and "kleene, don't send" do the same, as before.)

**The three words are learnt in your voice.** The recognition writes a short word as it likes: «старт» may come as
«стар», "kleene" as "clean". Each time one of the words is written right and was said alone, kleene keeps how it
sounded; from the third time on, a word said alone that sounds as those do is that word, whatever was written (the
log says "by its sound"). How near is near is taken from your own sayings. It needs kleene's own recognition
(`/voice human`), and knows a word said alone, after a pause: inside a sentence the words are read as written. What
is kept lies in `~/.cache/kleene/voice/words-<language>.bin`; delete it to begin anew. Measured on recordings of
twenty English voices, each word learnt from four other voices: of 60 words said alone the writing gave 23 and the
sound 50, and of 360 other pieces of speech none was taken for a word.

Then kleene says in a sentence or two what it is going to do, at the end what came of it, and in between only what you
would want to know at once: the plan has changed, or something failed. It asks when it cannot decide without you.

**Or a key, in place of the words.** While the voice is on, **Ctrl+Alt+Space** (Control+Option+Space on macOS) begins
a request and, pressed again, sends it; **Ctrl+Alt+Esc** (Control+Option+Esc) drops it. They work whichever program is
in front, on macOS, Windows and Linux under X11, and need no permission. Other keys are written in
`~/.config/kleene/settings.json`:

```json
{ "voice_key_send": "ctrl+alt+k", "voice_key_drop": "ctrl+alt+shift+k" }
```

A key is its name (a letter, a digit, `space`, `esc`, `enter`, `tab`, `f1` to `f12`) with what is held with it (`ctrl`,
`alt` or `option`, `shift`, `cmd`, `win` or `super`); one that types needs Ctrl, Alt or Cmd. A key another program
holds is said when the voice starts. Under Wayland only the desktop's own shortcuts are global: bind
`kleene voice key` (and `kleene voice key cancel`) to one of them.

The short commands go right after the word and need no "send":

| Say | What happens |
| --- | --- |
| "kleene, stop" | It falls silent, or the run is stopped |
| "kleene, cancel" | The run is stopped |
| "kleene, repeat" | The last answer again |
| "kleene, more" | The whole answer, not its short form |
| "kleene, new session" | The conversation starts afresh |
| "kleene, how is it going?" while it works | What it is doing now |
| "stop", alone, while it speaks | It falls silent |

A request dictated while kleene works goes to the run at work, as a typed one does. The first word with nothing after
it is forgotten in half a minute. Where macOS does the hearing (`/voice system`), wait for the tone after the first word:
said in one breath with the rest, a Russian «клини» is often written as another word.

A permission is asked aloud and answered aloud: "yes", "yes, always", "no", or "read it all" for the whole
command, with no first word; the keyboard answers it as well. The commands are understood in English and in Russian.

## Your own word

The word is set in `~/.config/kleene/settings.json`, where it may be a few words, and may have several spellings, parted by commas, for what the recognition makes of it:

```json
{ "voice_start": "джарвис, jarvis" }
```

(`KLEENE_VOICE_START` sets it for one start.) Choose a long word that you do not say at work: a longer one is known
even with a sound heard wrong, a short one only as it is spelled. What was heard is shown on the screen while you
dictate, so you can see how your word is written down. Say a word of several words in one breath.

## Its language

The voice hears and speaks one language, English unless the settings say Russian: `"voice_language": "ru"` in
`~/.config/kleene/settings.json` (`KLEENE_VOICE_LANGUAGE` sets it for one start), or your profile
(`~/.config/kleene/memory/human.md`) names Russian. The language is never guessed: the recognition is told it, so your speech is written down in it, the
agent is asked to answer aloud in it, and the voice reads its own words (“Done.”, “Allow it?”) and the answer
in it. English terms in Russian speech are written as the project has them: «обнови ридми и запушь в мейн» reaches
the agent as «обнови README и запушь в main» ([your own terms](#your-own-terms)).

## Whose speech it is

A microphone hears the room too. Four things keep the room out:

- **The first word.** Nothing said before it is listened to, shown or sent.
- **Speech alone.** A knock, a cough or a keyboard is told from speech by a small model inside kleene
  ([Silero VAD](https://github.com/snakers4/silero-vad), MIT), and no words are made of it.
- **Loudness.** The one at the microphone is louder than the room: speech quieter than yours by 10 dB is not
  listened to. kleene learns your loudness from your requests; `KLEENE_VOICE_LEVEL` (dB) fixes the line.
- **Sense.** Speech that came through all the same and asks for nothing (talk in the room, a phrase to
  someone else) is told apart by the agent itself: a dictated request is sent with a note that it was spoken,
  and the agent answers what is no request to it with an aside alone. It is marked *not a request: left
  alone*, and nothing is done with it.

## What it needs

`/voice` asks who should speak, and keeps the answer for the next start; `/voice human`, `/voice system` and
`/voice off` say it at once.

| | Who speaks | Who hears | To download, once |
| --- | --- | --- | --- |
| **Human** | kleene's own voice | Parakeet | 890 MB |
| **System** | The system's voice | macOS 26 and later: macOS itself. Elsewhere Parakeet | Nothing on macOS 26 and later, else 670 MB |
| **Off** | Nobody | Nobody | |

What is not on your computer yet is asked about first, with its size, and comes to `~/.cache/kleene/voice/` while the
status line shows how much is there. Besides that, macOS needs Xcode's command line tools, and the system's voice on
Linux `espeak-ng`.

[Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) (NVIDIA, CC BY 4.0, in its
[ONNX form](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx)) hears English best. In Russian speech it
writes English terms in Russian letters (“пул реквест”): kleene puts back those it knows, and the agent is told to
expect the rest. macOS's own recognition
guesses at such terms, and at the names Claude and Codex said in Russian, more often: with many of them in your speech,
choose Human.

Kleene's own voice is [BlueTTS](https://huggingface.co/notmax123/BlueV3-onnx) (MIT), Russian and English, run on your
computer's processor.
Two files say how. kleene carries both; `kleene voice reset` writes them out to `~/.config/kleene/`, where a
file you change is yours and one you leave as written stays kleene's own (each version speaks with its own):

| File | What it is |
| --- | --- |
| `voice.json` | The voice: a print made from a recording of someone speaking. Put another voice's file there to change it; remove it and the system's voice speaks (the table below). `KLEENE_VOICE` names another file. |
| `speech.toml` | How words are said that would be said wrong: which vowel a Russian word is stressed on, two words written as one, names written as they are said (`nginx` is "engine X"), numbers in their grammatical case. Read at each start: nothing is built. |

`KLEENE_VOICE_SPEED` (0.5 to 2; 1.1 unless said) is how fast it speaks, `KLEENE_VOICE_LIVE` (0 to 1) how lively.
`kleene voice say "a text" --out a.wav` says a text into a sound file, to hear a voice or a rule without a
microphone; `kleene voice reset` writes both files out again as this kleene has them.

### Your own terms

kleene knows about 130 terms, of a developer and of a 3D artist, by how they are said in Russian. Names of your own
(a project, a service) go to `~/.config/kleene/terms.toml`, read when the voice starts; they come before kleene's:

```toml
[[term]]
write = "Grafana Loki"
said = ["графана локи", "локи"]
```

`said` is how it sounds, in Russian letters. Endings («в локи», «из Графаны») are allowed for, and in a longer word one
sound heard wrong. A name of four letters or fewer takes only the endings you write, and `exact = true` allows no wrong sound: `said = ["локи", "локах"]`.

## On each system

| System | The microphone and the speakers | The system's voice |
| --- | --- | --- |
| macOS | A small app of kleene's own, built at the first start (Xcode's command line tools); macOS asks permission for it once. What it plays is taken out of what it hears, so you can speak over the voice | `say` |
| Linux | The default devices (ALSA, or PulseAudio and PipeWire through it) | `espeak-ng` |
| Windows | The default devices (WASAPI) | Windows's own synthesizer |

On Linux and Windows nothing takes the voice out of what the microphone hears,
so the microphone is given silence while the voice speaks: wait for it to
finish, or stop it from the keyboard.
