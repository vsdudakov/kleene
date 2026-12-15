# 0019: Speech is recognized in kleene itself, or by macOS

Status: accepted
Date: 2026-12-15

## Context

The voice heard with whisper.cpp: a server to install by hand and a model of 1.6 GB. The person asked for the system's
own means instead, and for a choice of who speaks: kleene's voice, the system's, or none.

## Decision

- `/voice` is `human`, `system` or `off`, kept as `"voice"` in the settings.
- Human: kleene's voice, and Parakeet TDT 0.6B v3 for the words, run by the ONNX Runtime the voice already uses
  ([`voice/hear.rs`](../../crates/kleene/src/voice/hear.rs)).
- System: the system's voice, and on macOS 26 and later macOS's own recognition through a small Swift program. Linux
  has no recognition of its own and Windows's is not tried: Parakeet hears there.
- whisper.cpp is gone, with `KLEENE_WHISPER_MODEL`.

## Consequences

Word errors on 28 phrases (16 Russian with English terms, 12 English), each said by macOS's voice and by kleene's:

| | Russian | English | a phrase | to download |
| --- | --- | --- | --- | --- |
| Whisper large-v3-turbo | 16% | 3% | 1.7 to 2 s, on a busy computer | 1.6 GB and a server |
| Parakeet v3, in kleene | 30% | 1% | 0.1 s | 670 MB |
| macOS's dictation | 26% to 28% | 6% to 7% | 0.2 s | nothing |
| GigaAM v3 (CTC) | 29% | 68% | 0.04 s | 225 MB |

- Whisper is the most exact on Russian with English terms. Many of Parakeet's errors there are the terms in Russian
  letters ("пул реквест"), which the agent can read; macOS more often puts another word in their place ("коммент
  замуж" for "коммит и запушь").
- The phrases were said by synthetic voices. Living speech, a room and a microphone are not measured.
- Parakeet is told neither the language nor the words to expect: it tells languages apart itself.
