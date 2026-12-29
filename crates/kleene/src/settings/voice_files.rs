//! The voice's files in the person's folder: `voice.json` (the voice) and `speech.toml` (how words are said).
//! The program carries a template of each; a file there that the person changed is theirs and is used instead.

use super::config_dir;
use std::path::{Path, PathBuf};

/// The voice this program carries, and its rules of how words are said, are templates: written out once to
/// `~/.config/kleene/voice.json` and `~/.config/kleene/speech.toml`, which are the voice and the rules from then
/// on. A newer program's template replaces a file its person has not changed; one they changed, put there
/// themselves or removed is left as it is (`kleene voice reset` puts both templates back).
const VOICE_TEMPLATES: &[(&str, &str)] = &[
    ("voice.json", include_str!("../../voices/default.json")),
    ("speech.toml", include_str!("../../voices/speech.toml")),
];

/// Their rules of how words are said: `~/.config/kleene/speech.toml`.
pub(super) fn speech_file() -> PathBuf {
    config_dir().join("speech.toml")
}

/// Writes the voice's templates out as this program has them (`kleene voice reset`), and records what it wrote:
/// a file left as written stays this program's own (each version speaks with its own), one the person changes is
/// theirs. Nothing writes there otherwise: kleene running does not. What to say of it.
pub fn install_voice() -> Result<Vec<String>, String> {
    install_voice_in(&config_dir())
}

/// [`install_voice`] into `dir`.
///
/// # Errors
///
/// When the folder or a file in it cannot be written.
fn install_voice_in(dir: &Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut written = std::collections::BTreeMap::new();
    for (name, text) in VOICE_TEMPLATES {
        let file = dir.join(name);
        std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
        written.insert((*name).to_string(), sum(text.as_bytes()));
    }
    let marks = dir.join(VOICE_MARKS);
    let json = serde_json::to_string_pretty(&written).map_err(|e| e.to_string())?;
    std::fs::write(&marks, json).map_err(|e| format!("{}: {e}", marks.display()))?;
    Ok(vec![format!("The voice and its rules are in {}, as they came: yours to change.", dir.display())])
}

/// What was written out, and from which template.
const VOICE_MARKS: &str = ".voice-templates.json";

/// The SHA-256 of `bytes` in hex: what a template left as written is known by.
fn sum(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().fold(String::new(), |hex, b| format!("{hex}{b:02x}"))
}

/// The template this program carries for `name`.
pub(super) fn template(name: &str) -> &'static str {
    VOICE_TEMPLATES.iter().find(|(n, _)| *n == name).map_or("", |(_, t)| t)
}

/// A file of `dir` that is the person's own: there, and not a template left as it was written out.
pub(super) fn persons(dir: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(name)).ok()?;
    (marks(dir).get(name) != Some(&sum(text.as_bytes()))).then_some(text)
}

/// What `kleene voice reset` wrote, file by file.
fn marks(dir: &Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(dir.join(VOICE_MARKS)).ok().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voices_templates_written_out_are_this_programs_own_until_the_person_changes_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("kleene");
        assert_eq!(persons(&dir, "voice.json"), None, "nothing there: this program's own");
        install_voice_in(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("voice.json")).unwrap(), template("voice.json"));
        assert_eq!(persons(&dir, "voice.json"), None, "left as written: still this program's own");
        // Another version's template, recorded as it wrote it: not the person's either.
        let mut marks: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(dir.join(VOICE_MARKS)).unwrap()).unwrap();
        std::fs::write(dir.join("voice.json"), "{\"older\": 1}").unwrap();
        marks.insert("voice.json".into(), sum(b"{\"older\": 1}"));
        std::fs::write(dir.join(VOICE_MARKS), serde_json::to_string(&marks).unwrap()).unwrap();
        assert_eq!(persons(&dir, "voice.json"), None);
        std::fs::write(dir.join("speech.toml"), "# mine\n").unwrap();
        assert_eq!(persons(&dir, "speech.toml").as_deref(), Some("# mine\n"));
        std::fs::remove_file(dir.join("voice.json")).unwrap();
        assert_eq!(persons(&dir, "voice.json"), None);
        install_voice_in(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("speech.toml")).unwrap(), template("speech.toml"));
        assert!(dir.join("voice.json").is_file());
    }
}
