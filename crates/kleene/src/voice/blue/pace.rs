//! What is done to a sentence's sound once the model has made it: said faster with its pitch kept, its pauses
//! paced, and how its voice ends measured (a statement comes down, a question that is asked goes up). The
//! arithmetic is the site's, number for number: sums in f64, kept as f32.

/// JavaScript's `Math.round` of a number that is not negative.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn round(v: f64) -> usize {
    (v + 0.5).floor().max(0.0) as usize
}

/// Faster than the voice's own pace: the speech is made at its own pace and then played faster with its pitch
/// kept (WSOLA: pieces of 30 ms laid over one another closer than they were, each taken where it goes on best
/// from the one before). Asked to fit the same words into less time, the model swallows them.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub fn faster(x: &[f32], rate: f64, sr: u32) -> Vec<f32> {
    let sr = f64::from(sr);
    if !(rate > 1.01) || (x.len() as f64) < sr * 0.1 {
        return x.to_vec();
    }
    let n = round(sr * 0.03) & !1;
    let (hop, tol) = (n >> 1, round(sr * 0.008) as isize);
    // (Two of them, half apart, make 1.)
    let win: Vec<f32> =
        (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32).collect();
    let mut src = vec![0f32; x.len() + 2 * n + tol as usize];
    src[..x.len()].copy_from_slice(x);
    let mut out = vec![0f32; (x.len() as f64 / rate).ceil() as usize + 2 * n];
    let mut prev = 0usize;
    for k in 0.. {
        let ideal = round((k * hop) as f64 * rate);
        if ideal >= x.len() {
            break;
        }
        let mut at = ideal;
        if k > 0 {
            // (Where the piece before would have gone on: the place near `ideal` most like that.)
            let reference = prev + hop;
            let mut best = f64::NEG_INFINITY;
            let mut d = -tol;
            while d <= tol {
                let from = ideal as isize + d;
                d += 2;
                if from < 0 {
                    continue;
                }
                let from = from as usize;
                let (mut c, mut e) = (0f64, 1e-9f64);
                for i in (0..n).step_by(3) {
                    let v = f64::from(src[from + i]);
                    c += f64::from(src[reference + i]) * v;
                    e += v * v;
                }
                c /= e.sqrt();
                if c > best {
                    best = c;
                    at = from;
                }
            }
        }
        for i in 0..n {
            let to = k * hop + i;
            out[to] = (f64::from(out[to]) + f64::from(src[at + i]) * f64::from(win[i])) as f32;
        }
        prev = at;
    }
    out.truncate(round(x.len() as f64 / rate));
    out
}

/// How a sentence's voice ends, in semitones against its pitch through the whole of it.
#[derive(Debug, Clone, Copy)]
pub struct End {
    /// Its pitch over its last sounds (-3.6 is a statement's usual).
    pub fall: f64,
    /// The highest its last two fifths go.
    pub rise: f64,
}

/// The pitch every 10 ms is the lag, between 70 and 320 Hz, the sound repeats itself best at. `None`: too
/// little of it is voiced to say.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, clippy::cast_sign_loss)]
pub fn voice_end(wav: &[f32], sr: u32) -> Option<End> {
    let d = round(f64::from(sr) / 11025.0).max(1);
    let n = wav.len() / d;
    let x: Vec<f64> = (0..n).map(|i| f64::from(wav[i * d])).collect();
    let r = f64::from(sr) / d as f64;
    let (win, hop) = (round(r * 0.04), round(r * 0.01));
    let (lo, hi) = ((r / 320.0).floor() as usize, (r / 70.0).ceil() as usize);
    let mut voiced = Vec::new();
    let mut at = 0;
    while at + win + hi < n {
        let e: f64 = x[at..at + win].iter().map(|v| v * v).sum();
        if e / (win as f64) >= 1e-5 {
            let (mut best, mut lag) = (0f64, 0usize);
            for l in lo..=hi {
                let (mut c, mut e2) = (0f64, 0f64);
                for i in 0..win {
                    let v = x[at + i + l];
                    c += x[at + i] * v;
                    e2 += v * v;
                }
                c /= (e * e2).sqrt() + 1e-9;
                if c > best {
                    best = c;
                    lag = l;
                }
            }
            if best > 0.5 {
                voiced.push(r / lag as f64);
            }
        }
        at += hop;
    }
    if voiced.len() < 20 {
        return None;
    }
    let part = |a: &[f64], at: f64| {
        let mut sorted = a.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted[(sorted.len() - 1).min((sorted.len() as f64 * at).floor() as usize)]
    };
    let middle = part(&voiced, 0.5);
    // (Far from the voice's middle it is no pitch but half of one, or twice: a hoarse end, a consonant.)
    voiced.retain(|hz| (12.0 * (hz / middle).log2()).abs() < 10.0);
    if voiced.len() < 20 {
        return None;
    }
    let last = &voiced[voiced.len() - 8..];
    // (rise: a question that is asked goes up in its last two fifths.)
    let late = &voiced[(voiced.len() as f64 * 0.6).floor() as usize..];
    Some(End { fall: 12.0 * (part(last, 0.5) / middle).log2(), rise: 12.0 * (part(late, 0.9) / middle).log2() })
}

const PART_PAUSE: f64 = 0.22;
const PAUSE_MIN: f64 = 0.08;
const COMMA_PAUSE: f64 = 0.22;
/// How far, in seconds, a mark's pause may be from where the mark is due.
const NEAR: f64 = 0.5;
const NO_PAUSE: f64 = 0.06;
/// English is written with few commas, and the voice parts its phrases by itself («…a little robot | who lived at the
/// edge of a quiet forest | and every morning…»: 0.28, 0.42 and 0.67 s where no mark stands). Cut to [`NO_PAUSE`] as
/// a Russian one, a phrase ran into the next with its end already said as an end: the pauses were 7% of the speech,
/// of 19% as made (read speech: 11%), and it sounded put together. So an English pause is kept as long as the voice
/// made it, this long at most, and a comma's is no shorter than [`COMMA_PAUSE`].
const PHRASE_PAUSE: f64 = 0.35;

/// The pause after a sentence's last word, by its last mark: the same at every speed.
fn end_pause(mark: Option<char>) -> f64 {
    match mark {
        Some('.' | '?') => 0.55,
        Some('…') => 0.6,
        Some('!') => 0.5,
        _ => PART_PAUSE,
    }
}

/// Where the marks inside a phrase stand, each as the part of its sounds said before it (0 to 1).
#[allow(clippy::cast_precision_loss)]
pub fn marks_at(phonemes: &str) -> Vec<f64> {
    let is_mark = |c: char| matches!(c, ',' | ';' | ':' | '.' | '!' | '?' | '…');
    let (mut sounds, mut at) = (0usize, Vec::new());
    let mut chars = phonemes.chars().peekable();
    while let Some(c) = chars.next() {
        if is_mark(c) {
            if chars.peek().is_some_and(|c| c.is_whitespace()) {
                at.push(sounds);
            }
        } else if c.is_alphabetic() {
            sounds += 1;
        }
    }
    at.into_iter().map(|before| before as f64 / sounds.max(1) as f64).collect()
}

/// How much of a sound, 10 ms each (is it heard?), is a click before its first word and the quiet after it; 0: no such.
fn alone(sounds: impl Iterator<Item = bool>) -> usize {
    let (mut quiet, mut click, mut gap) = (0, 0, 0);
    for heard in sounds {
        match (heard, click, gap) {
            (false, 0, _) => quiet += 1,
            (true, _, 0) => click += 1,
            (false, ..) => gap += 1,
            (true, ..) => return if click <= 8 && gap >= 15 { quiet + click + gap } else { 0 },
        }
    }
    0
}

/// A sentence's sound, paced: the words at the speed asked, the pauses the voice made at its `marks` ([`marks_at`])
/// all of one length (sped up with the words they were too short to be heard as commas). Any other pause is no
/// longer than a consonant's closing; `own` (English) keeps each as the voice made it ([`PHRASE_PAUSE`]). After its
/// last word, the pause of its last mark.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, clippy::cast_sign_loss)]
pub fn paced(x: &[f32], rate: f64, sr: u32, mark: Option<char>, marks: &[f64], own: bool) -> Vec<f32> {
    let hop = round(f64::from(sr) * 0.01);
    let n = x.len() / hop;
    let mut top = 0f64;
    let level: Vec<f32> = (0..n)
        .map(|i| {
            let e: f64 = x[i * hop..(i + 1) * hop].iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            let l = (e / hop as f64).sqrt() as f32;
            top = top.max(f64::from(l));
            l
        })
        .collect();
    let quiet = |i: usize| f64::from(level[i]) < (top * 0.03).max(1e-4);
    let (mut from, mut to) = (0, n);
    while from < n && quiet(from) {
        from += 1;
    }
    while to > from && quiet(to - 1) {
        to -= 1;
    }
    let tail = vec![0f32; round(f64::from(sr) * end_pause(mark))];
    if to <= from {
        return tail;
    }
    // (A click or a breath of its own after the last word, or before the first, which the model adds now and then: 80 ms
    // at most, with 150 ms and more of quiet between. A word is longer.)
    let sounds: Vec<bool> = level[from..to].iter().map(|&l| f64::from(l) >= top * 0.056).collect();
    let (before, after) = (alone(sounds.iter().copied()), alone(sounds.iter().rev().copied()));
    if before + after < to - from {
        (from, to) = (from + before, to - after);
    }
    from = from.saturating_sub(2);
    to = n.min(to + 4);
    // The pauses inside it, and which of them are its commas'.
    let (need, most) = (round(PAUSE_MIN / 0.01), round(COMMA_PAUSE / 0.01));
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut i = from;
    while i < to {
        if !quiet(i) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < to && quiet(j) {
            j += 1;
        }
        if j - i >= need && i > from && j < to {
            found.push((i, j));
        }
        i = j;
    }
    // Each mark's is the longest one near where the mark stands (the longest of all was often at another word). A
    // shorter one is made as long as the others.
    let long = (to - from) as f64;
    let near = NEAR / 0.01 + long * 0.04;
    let mut breaths: Vec<usize> = Vec::new();
    for part in marks {
        let due = from as f64 + part * long;
        let off = |k: usize| ((found[k].0 + found[k].1) as f64 / 2.0 - due).abs();
        let worth = |k: usize| (found[k].1 - found[k].0) as f64 - off(k) * 0.5;
        let free = (0..found.len()).filter(|k| !breaths.contains(k) && off(*k) <= near);
        // (Of two alike, the first.)
        if let Some(best) = free.rev().max_by(|&a, &b| worth(a).total_cmp(&worth(b))) {
            breaths.push(best);
        }
    }
    // The words and the pauses between them, in turn.
    let mut out = Vec::with_capacity(x.len());
    let mut at = from;
    for (k, &(i, j)) in found.iter().enumerate() {
        let (breath, made) = (breaths.contains(&k), j - i - 2);
        let keep = match (own, breath) {
            (true, true) => made.max(most).min(round(PHRASE_PAUSE / 0.01)),
            (true, false) => made.min(round(PHRASE_PAUSE / 0.01)),
            (false, true) => most,
            (false, false) => round(NO_PAUSE / 0.01),
        };
        // (A hop of the quiet stays with the words on each side: they fade into it.)
        out.extend(faster(&x[at * hop..(i + 1) * hop], rate, sr));
        let (start, end) = ((i + 1) * hop, (j - 1).min(i + 1 + keep) * hop);
        if end > start {
            out.extend_from_slice(&x[start..end]);
        }
        if breath {
            out.extend(std::iter::repeat_n(0f32, keep.saturating_sub(made) * hop));
        }
        at = j - 1;
    }
    out.extend(faster(&x[at * hop..to * hop], rate, sr));
    // (Cut where it was quiet, yet not silent: the ends fade over 5 ms.)
    let (fade, last) = (round(f64::from(sr) * 0.005), out.len());
    for i in 0..fade.min(last) {
        let by = i as f64 / fade as f64;
        out[i] = (f64::from(out[i]) * by) as f32;
        out[last - 1 - i] = (f64::from(out[last - 1 - i]) * by) as f32;
    }
    out.extend(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::{alone, marks_at, paced};

    #[test]
    fn a_click_apart_from_the_words_is_cut_and_a_short_word_is_not() {
        let of = |runs: &[(bool, usize)]| alone(runs.iter().flat_map(|&(on, n)| std::iter::repeat_n(on, n)));
        assert_eq!(of(&[(false, 2), (true, 6), (false, 20), (true, 50)]), 28);
        assert_eq!(of(&[(true, 12), (false, 20), (true, 50)]), 0);
        assert_eq!(of(&[(true, 6), (false, 9), (true, 50)]), 0);
        assert_eq!(of(&[(true, 6), (false, 20)]), 0);
    }

    /// The pause is where the comma stands, not where the voice was quiet the longest.
    #[test]
    fn a_comma_has_its_own_pause() {
        let sound = |on: bool, hops: usize| (0..hops * 441).map(move |i| if on && i % 2 == 0 { 0.5f32 } else { 0.0 });
        let x: Vec<f32> = sound(true, 100)
            .chain(sound(false, 10))
            .chain(sound(true, 100))
            .chain(sound(false, 40))
            .chain(sound(true, 100))
            .collect();
        let out = paced(&x, 1.0, 44100, None, &marks_at("aaaaa, aaaaaaaaaa"), false);
        let hops = |out: &[f32], from: usize| {
            (from..out.len() / 441).take_while(|h| out[h * 441..(h + 1) * 441].iter().all(|v| *v == 0.0)).count()
        };
        assert!((20..=24).contains(&hops(&out, 101)), "{}", hops(&out, 101));
        assert!(out.len() / 441 < 100 * 3 + 22 + 10 + 24, "{}", out.len() / 441);
        // English: the pause no mark stands at stays as the voice made it, a long one no longer than a phrase's.
        let own = paced(&x, 1.0, 44100, None, &marks_at("aaaaa, aaaaaaaaaa"), true);
        assert!((20..=24).contains(&hops(&own, 101)), "{}", hops(&own, 101));
        let second = 101 + hops(&own, 101) + 100;
        let second = (second - 5..second + 5).map(|h| hops(&own, h)).max().unwrap_or(0);
        assert!((33..=38).contains(&second), "{second}");
        assert!(hops(&out, 101 + hops(&out, 101) + 100) <= 8);
    }
}
