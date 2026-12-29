//! Who is signed in to Cursor's agent, kept by kleene between the agent's runs: each run stands in a new empty
//! folder, where it would ask its server first.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Where kleene keeps what Cursor's agent knows of the sign-in, between its runs: in the person's own folder of
/// kleene (`~/.config/kleene`, or the one `KLEENE_CONFIG_DIR` names).
fn known() -> Option<PathBuf> {
    let folder = match std::env::var_os("KLEENE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(crate::home()?).join(".config/kleene"),
    };
    Some(folder.join("cursor-agent.json"))
}

/// Gives Cursor's agent, in its empty folder `dir`, who is signed in as it wrote it in a run before: with nothing
/// there it asks its server first, 2.5s of every turn. That alone: its other settings (the model it chose last) are
/// not carried from one run to the next.
pub(super) fn seed(dir: &Path) {
    if let Some(known) = known() {
        seed_from(dir, &known);
    }
}

/// Copies the kept sign-in into a call's own config folder, when there is one.
fn seed_from(dir: &Path, known: &Path) {
    if let Ok(known) = std::fs::read(known) {
        let _ = std::fs::write(dir.join("cli-config.json"), known);
    }
}

/// Keeps, of what Cursor's agent wrote in `dir`, who is signed in, for [`seed`]. (Written whole and moved
/// into place: another kleene reads the one before or this one.)
pub(super) fn keep(dir: &Path) {
    if let Some(known) = known() {
        keep_in(dir, &known);
    }
}

/// Keeps the sign-in a call's config folder holds, when it changed: only who is signed in, written whole.
fn keep_in(dir: &Path, known: &Path) {
    let written = std::fs::read(dir.join("cli-config.json")).ok();
    let Some(config) = written.and_then(|text| serde_json::from_slice::<Value>(&text).ok()) else { return };
    let Some(who) = config.get("authInfo").filter(|who| who.is_object()) else { return };
    let text = json!({ "authInfo": who }).to_string();
    if std::fs::read(known).is_ok_and(|kept| kept == text.as_bytes()) {
        return;
    }
    let Some(folder) = known.parent() else { return };
    let moved =
        std::fs::create_dir_all(folder).and_then(|()| tempfile::NamedTempFile::new_in(folder)).and_then(|file| {
            std::fs::write(file.path(), &text)?;
            file.persist(known).map(drop).map_err(|e| e.error)
        });
    let _ = moved;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_s_agent_is_given_who_is_signed_in_from_its_run_before_and_nothing_else_of_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second, known) =
            (tmp.path().join("first"), tmp.path().join("second"), tmp.path().join("kept/who.json"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        super::seed_from(&second, &known);
        assert!(!second.join("cli-config.json").exists(), "nothing kept yet: its folder stays empty");
        let wrote = json!({"authInfo": {"userId": 7}, "model": {"modelId": "the one chosen last"}});
        std::fs::write(first.join("cli-config.json"), wrote.to_string()).unwrap();
        super::keep_in(&first, &known);
        super::seed_from(&second, &known);
        let given: Value = serde_json::from_slice(&std::fs::read(second.join("cli-config.json")).unwrap()).unwrap();
        assert_eq!(given, json!({"authInfo": {"userId": 7}}), "the model of one run is not the next one's");
        // (What is not its settings, or names no one, leaves what is kept as it was.)
        std::fs::write(first.join("cli-config.json"), "{ not json").unwrap();
        super::keep_in(&first, &known);
        std::fs::write(first.join("cli-config.json"), "{}").unwrap();
        super::keep_in(&first, &known);
        assert_eq!(std::fs::read_to_string(&known).unwrap(), json!({"authInfo": {"userId": 7}}).to_string());
    }
}
