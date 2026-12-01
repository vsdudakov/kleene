//! Model input stays separate from the executable plan prepared by an adapter.
use crate::process::{ProgramCommand, probe::CheckCommand};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceProbe {
    pub source: String,
    pub code: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Proposal {
    Source(SourceProbe),
    Program(ProgramCommand),
}
pub fn prepare(languages: &super::Registry, root: &Path, proposal: Proposal) -> Result<CheckCommand, String> {
    let command = match proposal {
        Proposal::Program(program) => CheckCommand::Program(program),
        Proposal::Source(probe) => {
            let (path, full) = crate::workspace::paths::contained(root, &probe.source)?;
            if !full.is_file() {
                return Err("Probe source must be an existing project file".into());
            }
            languages.for_path(&path).ok_or_else(|| "No adapter for probe source".to_string())?.probe(
                root,
                &path,
                &probe.code,
            )?
        }
    };
    command.validate()?;
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Interrupt, artifacts::snapshot::Snapshot, process};
    use std::{fs, time::Duration};

    #[test]
    fn a_rust_probe_tests_the_built_project_and_keeps_source_files_unchanged() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        let deps = tmp.path().join("target/debug/deps");
        fs::create_dir_all(&deps).unwrap();
        fs::write(
            tmp.path().join("Cargo.toml"),
            "[package]\nname='probe_fixture_contract'\nversion='0.1.0'\nedition='2021'\n",
        )
        .unwrap();
        let source = tmp.path().join("src/lib.rs");
        let library = deps.join("libprobe_fixture_contract-only.rlib");
        let compile = || {
            let out = process::run(
                process::program(
                    "rustc",
                    &[
                        "--crate-type=rlib",
                        "--crate-name",
                        "probe_fixture_contract",
                        "src/lib.rs",
                        "-o",
                        library.to_str().unwrap(),
                    ],
                    tmp.path(),
                ),
                Duration::from_secs(20),
                &Interrupt::default(),
            )
            .unwrap();
            assert!(out.success(), "{}", out.text);
        };
        fs::write(&source, "pub fn value() -> u32 { 1 }").unwrap();
        compile();
        let proposal = Proposal::Source(SourceProbe {
            source: "src/lib.rs".into(),
            code: "fn main() { assert_eq!(project::value(), 2); }".into(),
        });
        let check = prepare(&super::super::Registry::default(), tmp.path(), proposal).unwrap();
        let before = Snapshot::capture(tmp.path()).unwrap();
        let failed = check.run(tmp.path(), None, Duration::from_secs(20), &Interrupt::default()).unwrap();
        assert!(!failed.success());
        assert!(failed.text.contains("assertion"), "{}", failed.text);
        assert_eq!(Snapshot::capture(tmp.path()).unwrap(), before);
        fs::write(&source, "pub fn value() -> u32 { 2 }").unwrap();
        compile();
        let passed = check.run(tmp.path(), None, Duration::from_secs(20), &Interrupt::default()).unwrap();
        assert!(passed.success(), "{}", passed.text);
    }

    #[test]
    fn a_missing_or_ambiguous_library_is_not_guessed() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::write(tmp.path().join("src/lib.rs"), "").unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname='probe_ambiguous_fixture'\n").unwrap();
        let propose = || {
            prepare(
                &super::super::Registry::default(),
                tmp.path(),
                Proposal::Source(SourceProbe { source: "src/lib.rs".into(), code: "fn main() {}".into() }),
            )
        };
        assert!(propose().is_err());
        let deps = tmp.path().join("target/debug/deps");
        fs::create_dir_all(&deps).unwrap();
        for name in ["libprobe_ambiguous_fixture-a.rlib", "libprobe_ambiguous_fixture-b.rlib"] {
            fs::write(deps.join(name), "").unwrap();
        }
        assert!(propose().is_err());
    }
}
