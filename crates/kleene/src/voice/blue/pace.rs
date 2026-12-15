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

const PART_PAUSE: f64 = 0.14;
const PAUSE_MIN: f64 = 0.08;
const PAUSE_MAX: f64 = 0.24;
const BREATH_MIN: f64 = 0.15;
const NO_PAUSE: f64 = 0.06;

/// The pause after a sentence's last word, by its last mark: the same at every speed.
fn end_pause(mark: Option<char>) -> f64 {
    match mark {
        Some('.') => 0.32,
        Some('…') => 0.4,
        Some('?') => 0.38,
        Some('!') => 0.36,
        _ => PART_PAUSE,
    }
}

/// A sentence's sound, paced: the words at the speed asked, the pauses the voice made at its commas as long as
/// it made them (sped up with the words they were too short to be heard as commas): as many of its pauses as it
/// has commas, the longest ones. Any other pause is no longer than a consonant's closing. After its last word,
/// the pause of its last mark.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, clippy::cast_sign_loss)]
pub fn paced(x: &[f32], rate: f64, sr: u32, mark: Option<char>, commas: usize) -> Vec<f32> {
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
    from = from.saturating_sub(2);
    to = n.min(to + 4);
    // The pauses inside it, and which of them are its commas'.
    let (need, most) = (round(PAUSE_MIN / 0.01), round(PAUSE_MAX / 0.01));
    let mut found = Vec::new();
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
    let mut longest: Vec<usize> =
        (0..found.len()).filter(|&k| (found[k].1 - found[k].0) as f64 * 0.01 >= BREATH_MIN).collect();
    longest.sort_by_key(|&k| std::cmp::Reverse(found[k].1 - found[k].0));
    longest.truncate(commas);
    // The words and the pauses between them, in turn.
    let mut out = Vec::with_capacity(x.len());
    let mut at = from;
    for (k, &(i, j)) in found.iter().enumerate() {
        let keep = if longest.contains(&k) { most } else { round(NO_PAUSE / 0.01) };
        // (A hop of the quiet stays with the words on each side: they fade into it.)
        out.extend(faster(&x[at * hop..(i + 1) * hop], rate, sr));
        let (start, end) = ((i + 1) * hop, (j - 1).min(i + 1 + keep) * hop);
        if end > start {
            out.extend_from_slice(&x[start..end]);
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
