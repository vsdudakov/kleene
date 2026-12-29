//! What is left of the person's plan, as Claude Code and Codex tell it themselves: no call of a model, and no token
//! of it spent. Both say a share of each limit and when it begins again, never a number of tokens.
//! Checked with Claude Code 2.1.348 (`get_usage`) and codex-cli 0.176.0 (`account/rateLimits/read`).

use super::Cli;
use super::agent::Agent;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the agent has to start and to ask its provider.
const PATIENCE: Duration = Duration::from_secs(30);

/// One limit of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limit {
    /// The time it is counted over: `5h`, `week`.
    pub window: String,
    /// The one model it is for (`fable`); none when it is for all of them.
    pub model: Option<String>,
    /// How much of it is left, in percent.
    pub left: u8,
    /// When it begins again, in seconds since 1970.
    pub resets_at: Option<u64>,
}

/// The limits of the plan `cli` is signed in with; none when it does not tell (not installed, signed out, paid by an
/// API key, an older version).
pub fn limits(cli: Cli) -> Option<Vec<Limit>> {
    ask(cli.agent(), Path::new(cli.program()))
}

/// Asks the CLI itself for the plan's limits; none when it does not say or does not answer in time.
fn ask(agent: &dyn Agent, program: &Path) -> Option<Vec<Limit>> {
    let mut cmd = Command::new(program);
    let asked = agent.limits_asked(&mut cmd)?;
    if let Some(dir) = crate::process::scratch() {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    crate::process::own_group(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let group = child.id();
    // (Kept open until the answer: both end when their input does.)
    let mut stdin = child.stdin.take();
    if let Some(stdin) = &mut stdin {
        for message in asked {
            let _ = writeln!(stdin, "{message}");
        }
    }
    let (tx, lines) = mpsc::channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let until = Instant::now() + PATIENCE;
    let answer = loop {
        let Ok(line) = lines.recv_timeout(until.saturating_duration_since(Instant::now())) else { break None };
        let Ok(said) = serde_json::from_str::<Value>(&line) else { continue };
        if agent.tells_limits(&said) {
            break agent.limits(&said);
        }
    };
    crate::process::kill_group(group, &mut child);
    answer
}

/// What is left where `used` percent is spent: never more than there is (99.6% spent is 0% left).
pub(super) fn left(used: f64) -> u8 {
    (100.0 - used).clamp(0.0, 100.0).floor() as u8
}

/// `2026-12-18T06:00:00.266056+00:00` in seconds since 1970; none for a time not given in UTC.
pub(super) fn seconds(time: &str) -> Option<u64> {
    let (date, clock) = time.split_once('T')?;
    if !(clock.ends_with('Z') || clock.ends_with("+00:00")) {
        return None;
    }
    let numbers = |text: &str, by: char| text.split(by).map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    let (date, clock) = (numbers(date, '-')?, numbers(clock.get(..8)?, ':')?);
    let (&[year, month, day], &[hour, minute, second]) = (date.as_slice(), clock.as_slice()) else { return None };
    if !(1970..10_000).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // (The year is counted from March, so that a leap day is its last.)
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(window: &str, model: Option<&str>, left: u8, resets_at: u64) -> Limit {
        Limit { window: window.into(), model: model.map(String::from), left, resets_at: Some(resets_at) }
    }

    #[test]
    fn a_time_is_read_in_seconds() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2024-02-29T12:00:01Z"), Some(1_709_208_001));
        assert_eq!(seconds("2026-12-18T06:00:00.266056+00:00"), Some(1_797_573_600));
        assert_eq!(seconds("2026-12-18T06:00:00+03:00"), None);
        assert_eq!(seconds("soon"), None);
    }

    #[cfg(unix)]
    #[test]
    fn each_agent_tells_what_is_left_of_its_plan() {
        let dir = tempfile::tempdir().unwrap();
        // (As recorded, without what is not read; then it waits for more, as the agents do.)
        let agent = |line: &str| {
            let said = dir.path().join("said");
            std::fs::write(&said, format!("not json\n{{\"id\":1,\"result\":{{}}}}\n{line}\n")).unwrap();
            let program = dir.path().join("agent");
            let script = format!("#!/bin/sh\ncat '{}'\ncat > /dev/null\n", said.display());
            crate::process::write_script(&program, &script);
            program
        };
        let claude = agent(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"2","response":{"rate_limits":{
            "five_hour":{"utilization":12.5,"resets_at":"2026-12-16T10:00:00Z"},
            "seven_day":{"utilization":81,"resets_at":"2026-12-18T06:00:00.266056+00:00"},
            "model_scoped":[{"display_name":"Fable","utilization":100,"resets_at":"2026-12-18T06:00:00Z"}]}}}}"#
                .replace('\n', "")
                .as_str(),
        );
        assert_eq!(
            ask(Cli::Claude.agent(), &claude).unwrap(),
            [
                limit("5h", None, 87, 1_797_415_200),
                limit("week", None, 19, 1_797_573_600),
                limit("week", Some("fable"), 0, 1_797_573_600)
            ]
        );
        let codex = agent(
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":80,"windowDurationMins":10080,"resetsAt":1797837543},"secondary":null}}}"#,
        );
        assert_eq!(ask(Cli::Codex.agent(), &codex).unwrap(), [limit("week", None, 20, 1_797_837_543)]);
        let signed_out = agent(r#"{"id":2,"error":{"code":-32600,"message":"authentication required"}}"#);
        assert_eq!(ask(Cli::Codex.agent(), &signed_out), None);
        assert_eq!(ask(Cli::Codex.agent(), &dir.path().join("absent")), None);
    }
}
