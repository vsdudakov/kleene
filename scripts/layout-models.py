#!/usr/bin/env python3
"""Writes the letter models kleene's input tells a word typed in the wrong keyboard layout by
(crates/kleene/src/ui/layout/{en,ru}.bin): for each three letters (the word's start and end marked), how likely
the third is after the first two, as -ln(p) * 16 in a byte. Only these counts are kept, not the texts.

    python3 scripts/layout-models.py --en <text files...> --ru <text files...>

Any texts of each language: words are taken as they come (HTML tags dropped), and each distinct word counts once
more, so a word list helps as much as prose does.
"""
import math
import re
import sys

ALPHABETS = {"en": "abcdefghijklmnopqrstuvwxyz", "ru": "абвгдеёжзийклмнопрстуфхцчшщъыьэюя"}


def model(lang, files):
    alphabet = ALPHABETS[lang]
    n = len(alphabet) + 1  # 0: the word's start or end
    index = {c: i + 1 for i, c in enumerate(alphabet)}
    counts = [1.0] * (n * n * n)  # (one of each, so nothing is impossible)
    words = {}
    for path in files:
        text = re.sub(r"<[^>]+>", " ", open(path, encoding="utf-8", errors="ignore").read()).lower()
        for word in re.findall("[" + alphabet + "]+", text):
            words[word] = words.get(word, 0) + 1
    for word, seen in words.items():
        weight = 1 + math.log(seen)
        marks = [0, 0] + [index[c] for c in word] + [0]
        for a, b, c in zip(marks, marks[1:], marks[2:]):
            counts[(a * n + b) * n + c] += weight
    out = bytearray(n * n * n)
    for a in range(n):
        for b in range(n):
            row = counts[(a * n + b) * n:(a * n + b + 1) * n]
            total = sum(row)
            for c in range(n):
                out[(a * n + b) * n + c] = min(255, round(-math.log(row[c] / total) * 16))
    return bytes(out), len(words)


def main():
    args = sys.argv[1:]
    groups, lang = {"en": [], "ru": []}, None
    for a in args:
        if a in ("--en", "--ru"):
            lang = a[2:]
        else:
            groups[lang].append(a)
    for lang, files in groups.items():
        data, words = model(lang, files)
        open(f"crates/kleene/src/ui/layout/{lang}.bin", "wb").write(data)
        print(f"{lang}: {words} distinct words, {len(data)} bytes")


if __name__ == "__main__":
    main()
