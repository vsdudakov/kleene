//! Prepared checks: literal commands or a compiled probe in a private temporary
//! directory. Language adapters prepare the plan; execution always uses the
//! common sandbox, interrupt and process runner.
use super::{Output, ProgramCommand};
use crate::{Interrupt, sandbox::Sandbox};
use serde::{Deserialize, Serialize};
use std::{io, path::Path, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeArg {
    Literal(String),
    Source,
    Executable,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompiledProbe {
    pub compiler: String,
    pub arguments: Vec<ProbeArg>,
    pub code: String,
    pub extension: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum CheckCommand {
    Program(ProgramCommand),
    Compiled(CompiledProbe),
}
impl CheckCommand {
    pub fn validate(&self) -> Result<(), String> {
        let valid = |value: &str| !value.contains('\0');
        match self {
            Self::Program(p)
                if !p.program.trim().is_empty() && valid(&p.program) && p.args.iter().all(|a| valid(a)) =>
            {
                Ok(())
            }
            Self::Compiled(p)
                if !p.compiler.trim().is_empty()
                    && valid(&p.compiler)
                    && valid(&p.code)
                    && !p.extension.is_empty()
                    && p.extension.chars().all(|c| c.is_ascii_alphanumeric())
                    && p.arguments.iter().all(|a| match a {
                        ProbeArg::Literal(v) => valid(v),
                        _ => true,
                    }) =>
            {
                Ok(())
            }
            _ => Err("Invalid prepared check: empty executable, invalid extension or NUL byte".into()),
        }
    }
    pub fn display(&self) -> String {
        match self {
            Self::Program(p) => p.display(),
            Self::Compiled(p) => format!(
                "{}; run compiled probe; source: {}",
                p.command("<temporary source>", "<temporary executable>").display(),
                p.code
            ),
        }
    }
    pub fn run(
        &self,
        root: &Path,
        sandbox: Option<&Sandbox>,
        timeout: Duration,
        interrupt: &Interrupt,
    ) -> io::Result<Output> {
        self.validate().map_err(io::Error::other)?;
        match self {
            Self::Program(p) => super::run(p.build(root, sandbox), timeout, interrupt),
            Self::Compiled(p) => {
                let bounded = interrupt.with_timeout(timeout);
                let temp = tempfile::Builder::new().prefix("kleene-probe-").tempdir()?;
                let source = temp.path().join(format!("probe.{}", p.extension));
                let executable = temp.path().join("probe");
                std::fs::write(&source, &p.code)?;
                let command = p.command(&source.to_string_lossy(), &executable.to_string_lossy());
                let compiled = super::run(command.build(root, sandbox), timeout, &bounded)?;
                if !compiled.success() {
                    return Ok(compiled);
                }
                let program = ProgramCommand { program: executable.to_string_lossy().into_owned(), args: vec![] };
                super::run(program.build(root, sandbox), timeout, &bounded)
            }
        }
    }
}
impl CompiledProbe {
    fn command(&self, source: &str, executable: &str) -> ProgramCommand {
        ProgramCommand {
            program: self.compiler.clone(),
            args: self
                .arguments
                .iter()
                .map(|a| match a {
                    ProbeArg::Literal(value) => value.clone(),
                    ProbeArg::Source => source.into(),
                    ProbeArg::Executable => executable.into(),
                })
                .collect(),
        }
    }
}
