//! The voice's files (about 220 MB): the model's graphs and settings, and the reader's module and data. They are
//! fetched only from superseva.pro and checked against pinned sizes and SHA-256 hashes.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MEDIA: &str = "https://superseva.pro/media/kleene/voice/";
// Shared client identifier. Anyone with the binary can read it.
const VOICE_KEY: &str = "bc88b89aa80470391c6d1212fc4961ba1feb227d7b69d56a";
/// What a fetch stopped by its caller ends with.
pub const STOPPED: &str = "stopped";

/// A file in the local cache and its relative path on the mirror.
pub struct File {
    name: &'static str,
    from: &'static str,
    size: u64,
    sha256: &'static str,
}

/// A file of a model to fetch: its name here, where it comes from, its size and sum.
pub const fn model(name: &'static str, from: &'static str, size: u64, sha256: &'static str) -> File {
    File { name, from, size, sha256 }
}

#[rustfmt::skip]
const FILES: &[File] = &[
    model("duration_predictor_style.onnx", "blue/duration_predictor_style.onnx", 1_524_267, "46197a2c10f06e151adc6dd109082889e6aaf903c46ce25d798eebaa7b07e313"),
    model("text_encoder.onnx", "blue/text_encoder.onnx", 27_951_369, "9dd84651a48048dce980d9d54c11fd3c04170602fb4f9e66957c08eeee2e55ba"),
    model("vector_estimator.int8.onnx", "blue/vector_estimator.int8.onnx", 66_080_072, "0f9ac63e1e501a1b4996d508b2c3b1aeb5d4ff4b4e91aa5e46fdbe9dc967f61e"),
    model("vocoder.onnx", "blue/vocoder.onnx", 101_428_551, "054a700e9ef17d43de203212dca335fa2cd000cd9ca7701df49fcc544b49ccbe"),
    model("tts.json", "blue/tts.json", 8_654, "38c65e35451577954dd94eaf7fc619b8231cc37b3328ffb95556fa821983ef48"),
    model("vocab.json", "blue/vocab.json", 3_382, "9cf96e595f62ea8a36d3be6724b06fb821614c2938d0724852d1a25feff5bad5"),
    model("ru_accents.lex", "blue/ru_accents.lex", 5_529_194, "505e3235f41a61fb54af70fb0a426f6ae68bb75e4d422841f4063a08865c8b07"),
    model("ru_yo.lex", "blue/ru_yo.lex", 2_163_336, "16dbb14ea719a5f8562f64a41873e701c6163737cb03af55efa038c07b112165"),
    model("ru_homographs.lex", "blue/ru_homographs.lex", 82_364, "27a3bb226121130717c7e44fb21a25b826e1e5b77900f0a151bdf560bbaaa9e0"),
    model("ru_suffix.lex", "blue/ru_suffix.lex", 399_562, "139cf5af5174d9408b27c428be5b341aaeeac144f3dd23bed0ab740a2b871ea6"),
    model("ru_yo_homographs.lex", "blue/ru_yo_homographs.lex", 19_043, "057cddf02713732706127274c796a6f418ad7096679ac532f7c31cf7c9266064"),
    model("en.lex", "blue/en.lex", 2_759_393, "713aaed9ce1891e111eab2d213df560f043947b9268c6411b26a8c756ea99d32"),
    model("en.g2p", "blue/en.g2p", 1_780_155, "2f638c5358a2a90075a575024d747931d1d92160e18ce0f9ed7176894a366808"),
    model("en-large.g2p", "blue/en-large.g2p", 4_880_559, "a119ddaabc98ceb2696f2d9af52cfc0733388286d489b175c43129365ea15c4b"),
    model("ru-ctx.g2p", "blue/ru-ctx.g2p", 1_745_692, "451238cbeec40a8610396ba5f48f34c7d8553de6f8ce32416a3cbb56ba0beb9b"),
    model("polyg2p_bg.wasm", "blue/polyg2p_bg.wasm", 1_433_952, "8e11849b509a4af045cdf2c0fa89187a87830b55a9a7053bffef5fd5fcce92fa"),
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
    /// Where the file is fetched from: under `MEDIA`, or a test's local server as it is.
    pub(crate) fn url(&self) -> String {
        #[cfg(test)]
        if self.from.starts_with("http://127.0.0.1:") {
            return self.from.to_string();
        }
        format!("{MEDIA}{}", self.from)
    }

    /// The SHA-256 of a file in hex; none when it cannot be read.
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
            .redirects(0)
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(30))
            .build();
        let answer = agent
            .get(&self.url())
            .set("X-Kleene-Voice", VOICE_KEY)
            .call()
            .map_err(|e| format!("{}: {e}", self.url()))?;
        if answer.status() != 200 {
            return Err(format!("{}: unexpected HTTP {}", self.url(), answer.status()));
        }
        let mut out = tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut hash = Sha256::new();
        // (No more than the file is: an answer that goes on is not it.)
        let mut body = answer.into_reader().take(self.size + 1);
        let mut buffer = vec![0u8; 1 << 16];
        let mut size = 0u64;
        loop {
            let n = body.read(&mut buffer).map_err(|e| format!("{}: {e}", self.url()))?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            out.write_all(&buffer[..n]).map_err(|e| format!("{}: {e}", self.name))?;
            size += n as u64;
            if !got(n as u64) {
                return Err(STOPPED.into());
            }
        }
        let sum: String = hex(&hash.finalize());
        if size != self.size || sum != self.sha256 {
            return Err(format!("{} is not the file the voice was made with (another size or checksum)", self.url()));
        }
        out.persist(dir.join(self.name)).map_err(|e| format!("{}: {e}", self.name))?;
        let _ = std::fs::write(dir.join(format!(".{}.ok", self.name)), self.sha256);
        Ok(())
    }
}

/// `files` in `dir`, each fetched if it is not there; `progress` is told how much of what was missing has come
/// (0 to 1), and fetching stops ([`STOPPED`]) when it answers false. The path of one is `dir` and its name.
///
/// # Errors
/// A file that could not be fetched, or that is not the one expected.
pub fn ensure_all(files: &[File], dir: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let missing: Vec<&File> = files.iter().filter(|f| !f.kept(dir)).collect();
    let all: u64 = missing.iter().map(|f| f.size).sum();
    let mut got = 0u64;
    for file in missing {
        #[allow(clippy::cast_precision_loss)]
        file.fetch(dir, &mut |n| {
            got += n;
            progress(got as f32 / all as f32)
        })?;
    }
    Ok(())
}

/// The voice's files in `dir`, each fetched if it is not there, as [`ensure_all`] does.
///
/// # Errors
/// A file that could not be fetched, or that is not the one expected.
pub fn ensure(dir: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<PathBuf, String> {
    ensure_all(FILES, dir, progress)?;
    Ok(dir.to_path_buf())
}

impl File {
    /// Whether a file of its size is in `dir`: no checksum taken, so it is quick; [`File::kept`] says it is right.
    pub fn present(&self, dir: &Path) -> bool {
        std::fs::metadata(dir.join(self.name)).is_ok_and(|m| m.len() == self.size)
    }
}

/// What of `files` is surely still to be fetched into `dir`, in bytes, by their sizes alone (quick: their checksums
/// are taken when the voice starts, and a file found wrong then is fetched again).
pub fn absent_of(files: &[File], dir: &Path) -> u64 {
    files.iter().filter(|f| !f.present(dir)).map(|f| f.size).sum()
}

/// What of `files` is still to be fetched into `dir`, in bytes.
pub fn missing_of(files: &[File], dir: &Path) -> u64 {
    files.iter().filter(|f| !f.kept(dir)).map(|f| f.size).sum()
}

/// [`absent_of`] the voice's own files.
pub fn absent(dir: &Path) -> u64 {
    absent_of(FILES, dir)
}

/// [`missing_of`] the voice's own files.
pub fn missing(dir: &Path) -> u64 {
    missing_of(FILES, dir)
}

/// Bytes as lowercase hex.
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
        let file = [model("big.bin", url, 1000, "0000000000000000000000000000000000000000000000000000000000000000")];
        assert_eq!(ensure_all(&file, tmp.path(), &mut |_| false), Err(STOPPED.into()));
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0, "no part file left");
        assert_eq!(absent_of(&file, tmp.path()), 1000);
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
        assert_eq!(file.url(), "https://superseva.pro/media/kleene/voice/x/a.bin");
        assert!(FILES.iter().all(|f| f.url().starts_with(MEDIA) && f.url().ends_with(f.name)));
        assert!(FILES.iter().all(|f| f.sha256.len() == 64 && f.size > 0));
        for name in RUSSIAN.iter().chain(ENGLISH) {
            assert!(FILES.iter().any(|f| f.name == *name), "{name}");
        }
    }
}
