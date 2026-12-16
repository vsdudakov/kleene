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

## Terms (2026-12-15)

Parakeet writes English terms in Russian speech in Russian letters and takes no list of expected words, so kleene puts
them right afterwards (`voice/terms.rs`, `voices/terms.toml`): by their spelling, and the longer ones by their sounds.
The agent's note about garbled terms stays for the rest.

Measured on 60 Russian phrases said by macOS's voice at two paces and by kleene's (180 recordings, 207 terms), half held out of
the tuning. Terms written right: 5 of 93 before, 58 after, in the half held out (6 and 94 of 114 in the other); word
errors there 41% before, 24% after; phrases with no terms and English ones no worse. Matched against 1831 real typed
messages, an earlier, looser rule turned «делай» into `deploy` and «поэтому» into Python: sounds count from five on, and
one of them may be wrong from seven on.
The 50,000 most frequent Russian words, each alone, then showed «расти» as Rust and «бетон» as Python: a term of four
letters or fewer takes only the endings written out for it, and a voiced consonant is told from its voiceless pair where
it is heard. About twenty of those words are still changed, nearly all of them the terms themselves («питон», «кодекс»).

Not taken: terms favoured inside the decoder. At the strength that gained anything (67 of 93) it spoiled plain words.

A 3D artist's phrases (43, half held out, 129 recordings): terms right 10 of 63 before their terms were added, 33 after;
word errors 45% and 34%. They showed «перепеки» taken for `cherry-pick`: the first sound has to be right since, and a
term too like a plain word is `exact`.

What the terms leave wrong is the agent's to understand: its note says who may be speaking, and that a word out of place
is likely a term that sounds like it. On the 120 held-out recordings with terms (156 terms), asked to say what it
understood: the recognition with the terms put right alone 91; Haiku with the old note 116, with the new one 128; Sonnet
134 and 137 (one run each, so Sonnet's gain is within chance), in the same time. Not taken: a quick model that rewrites
the text before the agent sees it. It got 120 right, added a second (three in the slowest tenth), and at times put in
words that were not said, which the agent could no longer tell.

## Two words around a request (2026-12-16)

Anything said was a request, and two seconds of quiet sent it: the room's talk came through, and a pause to think cut a
request in two. A request now stands between two words, "kleene" and "engage", both of which the person can change.
Each is one word, English in either language.

There is no separate detector of the first word: every piece of speech loud enough is recognised on this computer, as
before, and dropped unless it begins with the word. The last word is a ship captain's order to go: one word that fits
and is seldom said at work. kleene's recognition wrote it right every time it was tried in Russian speech, in Latin or
as «Ингейдж», said by a Russian and an English voice of macOS. (Not taken: "over", said too often; "over and out",
three words; «приём», not English; "execute", "proceed" and "wilco", written as other words; "roger", which macOS's
recognition wrote as «Врача».)

"Kleene" comes out as "Clean", «Клини», «Клине» and the like: those spellings are all taken, so a sentence that begins with "Clean" or «Клин»
begins a request too. macOS's recognition is told both words; in Russian it still wrote «Клини, запусти тесты», said by
macOS's own voice in one breath, as «Линия запусти тесты», and the word alone right. Living speech is not measured.
