//! What is left of the Claude or Codex plan, for the footer: asked of the agent beside the UI, and said in words.

use kleene_core::model::cli::plan::{self, Limit};
use kleene_core::model::cli::{self, Cli};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Asked again this often with nothing done here: the plan is spent elsewhere too.
const EVERY: Duration = Duration::from_secs(600);
/// And never sooner than this, however short the turns.
const APART: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Plan {
    cli: Option<Cli>,
    limits: Vec<Limit>,
    asked: Option<Instant>,
    coming: Option<mpsc::Receiver<Option<Vec<Limit>>>>,
    /// A turn was done since it was asked.
    spent: bool,
    /// What the footer says.
    pub text: String,
}

impl Plan {
    /// Marks that a turn was done: the plan's limits are worth asking again.
    pub fn spent(&mut self) {
        self.spent = true;
    }

    /// Takes what came and asks when it is time; `model` is the one at work. True when the words changed.
    pub fn poll(&mut self, model: &str) -> bool {
        let cli = cli::parse(model).map(|(cli, _)| cli);
        if cli != self.cli {
            *self = Plan { cli, text: std::mem::take(&mut self.text), ..Plan::default() };
        }
        match self.coming.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok(limits)) => {
                self.coming = None;
                // (Not told this time: what was known stands until its window ends.)
                if let Some(limits) = limits {
                    self.limits = limits;
                }
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.coming = None,
            _ => {}
        }
        if let Some(cli) = cli
            && self.coming.is_none()
            && self.asked.is_none_or(|at| at.elapsed() >= if self.spent { APART } else { EVERY })
        {
            let (tx, rx) = mpsc::channel();
            (self.coming, self.asked, self.spent) = (Some(rx), Some(Instant::now()), false);
            std::thread::spawn(move || tx.send(plan::limits(cli)));
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let text = words(&self.limits, model, now);
        let changed = text != self.text;
        self.text = text;
        changed
    }
}

/// `5h 60% left, resets in 2h 10m · week 19% left, resets in 2d 0h`. A limit of one model is said when that model is
/// at work; one whose window has ended is not known any more.
fn words(limits: &[Limit], model: &str, now: u64) -> String {
    let said = limits
        .iter()
        .filter(|l| l.model.as_ref().is_none_or(|m| model.to_lowercase().contains(m.as_str())))
        .filter(|l| l.resets_at.is_none_or(|at| at > now))
        .map(|l| {
            let model = l.model.as_ref().map(|m| format!("{m} ")).unwrap_or_default();
            let resets = l.resets_at.map(|at| format!(", resets in {}", time(at - now))).unwrap_or_default();
            format!("{model}{} {}% left{resets}", l.window, l.left)
        });
    said.collect::<Vec<_>>().join(" · ")
}

/// `2d 5h`, `3h 20m`, `5m`: rounded up to the minute.
fn time(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_is_said_with_when_it_begins_again() {
        let limit = |window: &str, model: Option<&str>, left, resets_at| Limit {
            window: window.into(),
            model: model.map(String::from),
            left,
            resets_at,
        };
        let limits = [
            limit("5h", None, 60, Some(1000 + 2 * 3600 + 10 * 60)),
            limit("week", None, 19, Some(1000 + 2 * 86_400)),
            limit("week", Some("fable"), 0, Some(1000 + 30)),
        ];
        let usual = "5h 60% left, resets in 2h 10m · week 19% left, resets in 2d 0h";
        assert_eq!(words(&limits, "claude:auto", 1000), usual);
        assert_eq!(words(&limits, "claude:fable", 1000), format!("{usual} · fable week 0% left, resets in 1m"));
        assert_eq!(words(&limits, "claude", 1000 + 86_400), "week 19% left, resets in 1d 0h", "the 5h are over");
        assert_eq!(words(&[limit("week", None, 5, None)], "codex", 0), "week 5% left");
        assert_eq!(words(&[], "codex", 0), "");
    }

    #[test]
    fn a_model_of_an_api_has_no_plan_and_nobody_is_asked() {
        let mut plan = Plan { cli: Some(Cli::Codex), text: "week 5% left".into(), ..Plan::default() };
        assert!(plan.poll("inkling-2-mini"), "the words of the plan before are taken away");
        assert!(plan.text.is_empty() && plan.coming.is_none());
        assert!(!plan.poll("inkling-2-mini"));
    }
}
