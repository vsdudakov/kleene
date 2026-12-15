//! `present_plan`: the plan of plan mode, shown to the person to approve. The gate asks them
//! ([`crate::gate::TurnGate`]); a yes changes the mode, and the same turn carries the plan out. It is offered only
//! in a turn that began in plan mode.

use super::{Effect, Outcome, Place, Spec, Tool, View, object};
use crate::events::Mode;
use crate::frontend::Frontend;
use serde_json::{Value, json};

pub const NAME: &str = "present_plan";

pub struct PresentPlan;

impl Tool for PresentPlan {
    fn spec(&self) -> Spec {
        Spec {
            name: NAME.into(),
            label: "Plan".into(),
            description: "Show the person your plan and ask whether to carry it out. `plan`: the whole plan in \
                Markdown, short and concrete: what changes in which files, in what order, and how it is checked."
                .into(),
            parameters: object(json!({"plan": {"type": "string"}}), &["plan"]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, _: &Value, _: &Place, frontend: &dyn Frontend) -> Outcome {
        if frontend.mode() == Mode::Plan {
            return Outcome::failed("The plan is approved, but plan mode is still on: answer with the plan, and stop.");
        }
        Outcome::done(
            "The person approved the plan, and plan mode is off: carry the plan out now.",
            View::Summary("Approved".into()),
        )
    }
}

/// What a message sent in plan mode says with it; `presents`: the agent has [`PresentPlan`].
pub fn note(presents: bool) -> String {
    let end = if presents {
        "When you know what is to be done, call `present_plan` with the plan: the person approves it there, and you \
         then carry it out. A question that asks for no change is simply answered."
    } else {
        "Your answer is what you found and the plan."
    };
    format!("(Plan mode is on for this message: read and explore, and change nothing. {end})")
}
