//! The voice's files (about 220 MB): the model's graphs and settings, and the reader's module and data. They are
//! fetched once, from where their makers publish them (Hugging Face at the release the voices were made with, and
//! bluetts.com), into the voice's folder, and each is taken only if it is the file this was written for: by its
//! size and its SHA-256.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MODEL: &str = "https://huggingface.co/notmax123/BlueV3-onnx/resolve/e9fbcd90b01e0f265c176ce00533bb14fc329944/";
/// How many fetches this kleene began: each one's part file is its own.
static FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What a fetch stopped by its caller ends with.
pub const STOPPED: &str = "stopped";
const READER: &str = "https://bluetts.com/js/polyg2p/";

/// A file: the name it is kept by, where it is published (a path under the voice's model or reader, or a URL of
/// its own), its size and its SHA-256.
pub struct File {
    name: &'static str,
    from: &'static str,
    size: u64,
    sha256: &'static str,
}

pub const fn model(name: &'static str, from: &'static str, size: u64, sha256: &'static str) -> File {
    File { name, from, size, sha256 }
}

#[rustfmt::skip]
const FILES: &[File] = &[
    model("duration_predictor_style.onnx", "onnx/duration_predictor_style.onnx", 1_524_267, "46197a2c10f06e151adc6dd109082889e6aaf903c46ce25d798eebaa7b07e313"),
    model("text_encoder.onnx", "onnx/text_encoder.onnx", 27_951_369, "9dd84651a48048dce980d9d54c11fd3c04170602fb4f9e66957c08eeee2e55ba"),
    model("vector_estimator.int8.onnx", "onnx/vector_estimator.int8.onnx", 66_080_072, "0f9ac63e1e501a1b4996d508b2c3b1aeb5d4ff4b4e91aa5e46fdbe9dc967f61e"),
    model("vocoder.onnx", "onnx/vocoder.onnx", 101_428_551, "054a700e9ef17d43de203212dca335fa2cd000cd9ca7701df49fcc544b49ccbe"),
    model("tts.json", "onnx/tts.json", 8_654, "38c65e35451577954dd94eaf7fc619b8231cc37b3328ffb95556fa821983ef48"),
    model("vocab.json", "onnx/vocab.json", 3_382, "9cf96e595f62ea8a36d3be6724b06fb821614c2938d0724852d1a25feff5bad5"),
    model("ru_accents.lex", "frontend/polyg2p_data/ru_accents.lex", 5_529_194, "505e3235f41a61fb54af70fb0a426f6ae68bb75e4d422841f4063a08865c8b07"),
    model("ru_yo.lex", "frontend/polyg2p_data/ru_yo.lex", 2_163_336, "16dbb14ea719a5f8562f64a41873e701c6163737cb03af55efa038c07b112165"),
    model("ru_homographs.lex", "frontend/polyg2p_data/ru_homographs.lex", 82_364, "27a3bb226121130717c7e44fb21a25b826e1e5b77900f0a151bdf560bbaaa9e0"),
    model("ru_suffix.lex", "frontend/polyg2p_data/ru_suffix.lex", 399_562, "139cf5af5174d9408b27c428be5b341aaeeac144f3dd23bed0ab740a2b871ea6"),
    model("ru_yo_homographs.lex", "frontend/polyg2p_data/ru_yo_homographs.lex", 19_043, "057cddf02713732706127274c796a6f418ad7096679ac532f7c31cf7c9266064"),
    model("en.lex", "frontend/polyg2p_data/en.lex", 2_759_393, "713aaed9ce1891e111eab2d213df560f043947b9268c6411b26a8c756ea99d32"),
    model("en.g2p", "frontend/polyg2p_data/en.g2p", 1_780_155, "2f638c5358a2a90075a575024d747931d1d92160e18ce0f9ed7176894a366808"),
    model("en-large.g2p", "frontend/polyg2p_data/en-large.g2p", 4_880_559, "a119ddaabc98ceb2696f2d9af52cfc0733388286d489b175c43129365ea15c4b"),
    model("ru-ctx.g2p", "", 1_745_692, "451238cbeec40a8610396ba5f48f34c7d8553de6f8ce32416a3cbb56ba0beb9b"),
    model("polyg2p_bg.wasm", "", 1_433_952, "8e11849b509a4af045cdf2c0fa89187a87830b55a9a7053bffef5fd5fcce92fa"),
];

/// The data each language's reading takes, by the names the reader knows them by, in its order.
pub const RUSSIAN: &[&str] = &[
    "ru_accents.lex",
    "ru_yo.lex",
    "ru_homographs.lex",
    "ru_suffix.lex",
    "ru_yo_homographs.lex",
    "ru-ctx.g2p",
    "en.lex",
    "en.g2p",
];
pub const ENGLISH: &[&str] = &["en.lex", "en-large.g2p"];

impl File {
    fn url(&self) -> String {
        if self.from.starts_with("https://") || self.from.starts_with("http://") {
            self.from.to_string()
        } else if self.from.is_empty() {
            format!("{READER}{}", self.name)
        } else {
            format!("{MODEL}{}", self.from)
        }
    }

    fn sum(path: &Path) -> Option<String> {
        let mut file = std::fs::File::open(path).ok()?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).ok()?;
        Some(hex(&hash.finalize()))
    }

    /// Whether the file in `dir` is this one. Its checksum is taken once: a mark beside it says it was right.
    pub fn kept(&self, dir: &Path) -> bool {
        let path = dir.join(self.name);
        if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(self.size) {
            return false;
        }
        let mark = dir.join(format!(".{}.ok", self.name));
        if std::fs::read_to_string(&mark).is_ok_and(|m| m.trim() == self.sha256) {
            return true;
        }
        let right = Self::sum(&path).as_deref() == Some(self.sha256);
        if right {
            let _ = std::fs::write(mark, self.sha256);
        }
        right
    }

    /// Fetches it into `dir`; `got` is told each part that came, and fetching stops (the file not kept) when it
    /// answers false.
    fn fetch(&self, dir: &Path, got: &mut dyn FnMut(u64) -> bool) -> Result<(), String> {
        // (A transfer that stalls ends in half a minute: nothing waits on it for ever, and the voice turned off
        // is not kept fetching.)
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(30))
            .build();
        let answer = agent.get(&self.url()).call().map_err(|e| format!("{}: {e}", self.url()))?;
        // (Its own: another kleene, or another start of the voice in this one, may be fetching the same file.)
        let nth = FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let part = dir.join(format!("{}.{}-{nth}.part", self.name, std::process::id()));
        let mut out = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        let mut hash = Sha256::new();
        // (No more than the file is: an answer that goes on is not it.)
        let mut body = answer.into_reader().take(self.size + 1);
        let mut buffer = vec![0u8; 1 << 16];
        let mut size = 0u64;
        loop {
            let n = match body.read(&mut buffer) {
                Ok(n) => n,
                Err(e) => {
                    drop(out);
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{}: {e}", self.url()));
                }
            };
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            out.write_all(&buffer[..n]).map_err(|e| format!("{}: {e}", part.display()))?;
            size += n as u64;
            if !got(n as u64) {
                drop(out);
                let _ = std::fs::remove_file(&part);
                return Err(STOPPED.into());
            }
        }
        let sum: String = hex(&hash.finalize());
        if size != self.size || sum != self.sha256 {
            let _ = std::fs::remove_file(&part);
            return Err(format!("{} is not the file the voice was made with (another size or checksum)", self.url()));
        }
        std::fs::rename(&part, dir.join(self.name)).map_err(|e| format!("{}: {e}", part.display()))?;
        let _ = std::fs::write(dir.join(format!(".{}.ok", self.name)), self.sha256);
        Ok(())
    }
}

/// The voice's files in `dir`, each fetched if it is not there; `progress` is told how much of what was missing
/// has come (0 to 1). The path of one is `dir` and its name.
///
/// # Errors
/// A file that could not be fetched, or that is not the one expected.
pub fn ensure(dir: &Path, progress: &mut dyn FnMut(f32)) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let missing: Vec<&File> = FILES.iter().filter(|f| !f.kept(dir)).collect();
    let all: u64 = missing.iter().map(|f| f.size).sum();
    let mut got = 0u64;
    for file in missing {
        #[allow(clippy::cast_precision_loss)]
        file.fetch(dir, &mut |n| {
            got += n;
            progress(got as f32 / all as f32);
            true
        })?;
    }
    Ok(dir.to_path_buf())
}

impl File {
    /// This file in `dir`, fetched if it is not there; `progress` is told how much of it has come (0 to 1), and
    /// fetching stops ([`STOPPED`]) when it answers false.
    ///
    /// # Errors
    /// It could not be fetched, or it is not the one expected.
    pub fn ensure(&self, dir: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
        if self.kept(dir) {
            return Ok(());
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut got = 0u64;
        #[allow(clippy::cast_precision_loss)]
        self.fetch(dir, &mut |n| {
            got += n;
            progress(got as f32 / self.size as f32)
        })
    }

    /// Whether a file of its size is in `dir`: no checksum taken, so it is quick; [`File::kept`] says it is right.
    pub fn present(&self, dir: &Path) -> bool {
        std::fs::metadata(dir.join(self.name)).is_ok_and(|m| m.len() == self.size)
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// What is surely still to be fetched into `dir`, in bytes, by the files' sizes alone (quick: their checksums are
/// taken when the voice starts, and a file found wrong then is fetched again).
pub fn absent(dir: &Path) -> u64 {
    FILES.iter().filter(|f| !f.present(dir)).map(|f| f.size).sum()
}

/// What is still to be fetched into `dir`, in bytes.
pub fn missing(dir: &Path) -> u64 {
    FILES.iter().filter(|f| !f.kept(dir)).map(|f| f.size).sum()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_stops_when_told_and_leaves_nothing() {
        use std::io::{BufRead, BufReader};
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut asked, _) = server.accept().unwrap();
            let mut request = BufReader::new(asked.try_clone().unwrap());
            let mut line = String::new();
            while request.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let _ = asked.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n0123456789");
            // (The rest never comes: a fetch that does not stop would wait here.)
            std::thread::sleep(Duration::from_secs(30));
        });
        let tmp = tempfile::tempdir().unwrap();
        let url: &'static str = Box::leak(format!("http://127.0.0.1:{port}/big.bin").into_boxed_str());
        let file = model("big.bin", url, 1000, "0000000000000000000000000000000000000000000000000000000000000000");
        assert_eq!(file.ensure(tmp.path(), &mut |_| false), Err(STOPPED.into()));
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0, "no part file left");
        assert!(!file.present(tmp.path()) && absent(tmp.path()) > 0);
    }

    #[test]
    fn a_file_is_kept_only_if_it_is_the_one_expected() {
        let tmp = tempfile::tempdir().unwrap();
        let file = model("a.bin", "x/a.bin", 3, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(!file.kept(tmp.path()), "not there");
        std::fs::write(tmp.path().join("a.bin"), "abd").unwrap();
        assert!(!file.kept(tmp.path()), "the size, not the content");
        std::fs::write(tmp.path().join("a.bin"), "abc").unwrap();
        assert!(file.kept(tmp.path()));
        assert!(tmp.path().join(".a.bin.ok").exists(), "its checksum is not taken again");
        assert!(file.url().ends_with("/x/a.bin") && file.url().starts_with("https://huggingface.co/"));
        let own = model("b.bin", "https://example.org/b.bin", 3, file.sha256);
        assert_eq!(own.url(), "https://example.org/b.bin", "a URL of its own is taken as it is");
        assert!(FILES.iter().all(|f| f.sha256.len() == 64 && f.size > 0));
        for name in RUSSIAN.iter().chain(ENGLISH) {
            assert!(FILES.iter().any(|f| f.name == *name), "{name}");
        }
    }
}
