use super::*;

const FIX: &str = r#"
description = "Fix a bug"
start = "find"

[states.find]
agent = "bug-hunter"
task = "Find the cause of: {input}"
next = "fix"

[states.fix]
task = "Fix {find} (last: {last})"
next = "review"

[states.review]
task = "Review"
on = { approved = "done", changes = "fix" }
"#;

#[test]
fn a_flow_is_read_checked_and_moves_by_its_reports() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("fix.toml"), FIX).unwrap();
    fs::write(tmp.path().join("broken.toml"), "start = \"a\"\n[states.a]\ntask = \"x\"\nnext = \"b\"\n").unwrap();
    fs::write(tmp.path().join("garbled.toml"), "start = ").unwrap();
    let (flows, wrong) = load(&[tmp.path().to_path_buf()]);
    assert_eq!(flows.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["broken", "fix"]);
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(flows[0].check(&[]).unwrap_err().contains("`b`, a state it does not have"));
    let fix = &flows[1];
    assert!(fix.check(&[]).unwrap_err().contains("the agent `bug-hunter`"));
    assert_eq!(fix.check(&["bug-hunter".into()]), Ok(()));

    let reports = BTreeMap::from([("find".to_string(), "an off-by-one".to_string())]);
    let task = task_of(&fix.states["fix"], "x", &reports, Some("find"));
    let quoted = "\n<report of the step `find`, by another agent>\nan off-by-one\n</report>\n";
    assert!(task.starts_with(&format!("Fix {quoted} (last: {quoted})")), "{task}");
    assert!(task.contains("is of that agent, not of you"));
    let review = &fix.states["review"];
    assert!(task_of(review, "", &reports, None).ends_with("one of: approved, changes."));
    let odd = State { task: "{input} {nope} {".into(), next: Some("done".into()), ..State::default() };
    assert!(task_of(&odd, "has {find}", &reports, None).starts_with("has {find} {nope} {"));
    let upper = State { on: BTreeMap::from([("Approved".into(), "done".into())]), ..State::default() };
    assert_eq!(next_of(&upper, "NEXT: Approved"), Ok("done".into()));
    assert_eq!(next_of(review, "Looks fine.\n**NEXT: Approved.**"), Ok("done".into()));
    assert_eq!(next_of(review, "NEXT: changes\n"), Ok("fix".into()));
    assert!(next_of(review, "no word").unwrap_err().contains("named nothing"));
    assert_eq!(next_of(&fix.states["find"], "anything"), Ok("fix".into()));
    let listed = listing(&flows, &wrong, &[]);
    assert!(listed.starts_with("- `/flow broken`: \n- `/flow fix`: Fix a bug\n- Not a flow: `"), "{listed}");
    assert!(listed.ends_with("`/flow <name> <input>` runs one; only you run a flow."));
    assert!(listing(&[], &[], &[]).starts_with("No flows"));
}

const ASKS: &str = r#"
start = "fix"
on = { closed = "done" }

[states.fix]
task = "Fix {input}"
next = "ask"

[states.ask]
on = { approved = "review", again = "back" }

[states.review]
task = "Review {ask}"
next = "done"
"#;

/// A frontend that keeps the flow's events.
#[derive(Default)]
struct Seen(std::sync::Mutex<Vec<Event>>);
impl Frontend for Seen {
    fn emit(&self, event: Event) {
        if matches!(
            event,
            Event::FlowStarted { .. } | Event::FlowStep { .. } | Event::FlowWaits { .. } | Event::FlowEnded { .. }
        ) {
            self.0.lock().unwrap().push(event);
        }
    }
    fn ask(&self, _: crate::frontend::Question) -> crate::events::Answer {
        crate::events::Answer::Nobody
    }
    fn mode(&self) -> crate::events::Mode {
        crate::events::Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn a_flow_waits_for_a_word_kept_and_goes_on_with_it_from_its_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mut flow: Flow = toml::from_str(ASKS).unwrap();
    flow.name = "asks".into();
    let agents = crate::agents::tests::agents_with(
        std::sync::Arc::new(crate::agents::tests::Echo),
        std::sync::Arc::new(crate::frontend::Nobody),
    );
    let hooks = Hooks {
        step_start: vec!["echo the checks are red".into()],
        flow_end: vec!["echo \"$KLEENE_RUN $KLEENE_WORD\" > ended".into()],
        ..Hooks::default()
    };
    let (seen, stop, runs) = (Seen::default(), Interrupt::default(), Runs::new(tmp.path().join("runs")));
    let around =
        Around { agents: &agents, stop: &stop, frontend: &seen, hooks: &hooks, root: tmp.path(), runs: Some(&runs) };

    let said = run(&flow, "the login", &around).unwrap();
    let kept = runs.waiting();
    assert_eq!(kept.len(), 1);
    let id = kept[0].id.clone();
    assert!(said.starts_with("The flow `asks` waits at `ask` for `again`, `approved`, `closed`."), "{said}");
    assert!(said.contains(&format!("`/flow resume {id} <word> [what to add]`")), "{said}");
    assert!(kept[0].reports["fix"].contains("the checks are red"), "a step_start hook adds to the task");
    assert_eq!((kept[0].at.as_str(), kept[0].steps), ("ask", 1));
    let words = vec!["again".to_string(), "approved".into(), "closed".into()];
    assert_eq!(
        seen.0.lock().unwrap().split_off(0),
        [
            Event::FlowStarted { run: id.clone(), flow: "asks".into(), word: None },
            Event::FlowStep { run: id.clone(), flow: "asks".into(), state: "fix".into(), agent: 1 },
            Event::FlowWaits {
                run: id.clone(),
                revision: 0,
                input: "the login".into(),
                flow: "asks".into(),
                state: "ask".into(),
                words
            },
        ]
    );

    let wrong = resume(std::slice::from_ref(&flow), &format!("{id} nope"), &around).unwrap_err();
    assert!(wrong.ends_with("does not go on with `nope`: it takes `again`, `approved`, `closed`."), "{wrong}");
    assert_eq!(runs.waiting().len(), 1, "a wrong word leaves the run waiting");

    resume(std::slice::from_ref(&flow), &format!("{id} Again"), &around).unwrap();
    assert_eq!((runs.waiting()[0].at.as_str(), runs.waiting()[0].steps), ("ask", 2), "back to `fix`, and again");

    let stale = resume(std::slice::from_ref(&flow), &format!("{id}@0 approved"), &around).unwrap_err();
    assert!(stale.contains("Another session"));
    assert_eq!(runs.waiting()[0].revision, 1);
    let done = resume(std::slice::from_ref(&flow), &format!("{id} approved ship it on Monday"), &around).unwrap();
    assert!(done.starts_with("The flow `asks` is done.") && done.contains("ship it on Monday"), "{done}");
    assert!(runs.waiting().is_empty());
    assert_eq!(fs::read_to_string(tmp.path().join("ended")).unwrap().trim(), format!("{id} done"));
    let last = seen.0.lock().unwrap().last().cloned();
    assert_eq!(last, Some(Event::FlowEnded { run: id.clone(), flow: "asks".into(), state: "done".into(), ok: true }));
    let gone = resume(std::slice::from_ref(&flow), &format!("{id} approved"), &around).unwrap_err();
    assert_eq!(gone, format!("No run `{id}` waits."));

    let nowhere = Around { runs: None, ..around };
    assert!(run(&flow, "x", &nowhere).unwrap_err().starts_with("The flow `asks` cannot wait at `ask`"));
    let mut odd = flow.clone();
    odd.states.get_mut("ask").unwrap().agent = Some("reviewer".into());
    assert!(odd.check(&["reviewer".into()]).unwrap_err().contains("has no task, so it waits"));
    odd.states.get_mut("fix").unwrap().next = Some("back".into());
    odd.states.get_mut("ask").unwrap().agent = None;
    assert!(odd.check(&[]).unwrap_err().contains("goes to `back`"), "only a waiting state goes back");

    assert_eq!(kind_of(&flow, &flow.states["fix"], &agents), None, "the general agent as it is");
    let mut chosen = flow.clone();
    chosen.fallback = vec!["cursor:auto".into()];
    chosen.states.get_mut("fix").unwrap().model = Some("codex:gpt-5".into());
    let kind = kind_of(&chosen, &chosen.states["fix"], &agents).unwrap();
    assert_eq!(
        (kind.name.as_str(), kind.model.as_deref(), kind.fallback.as_slice()),
        ("", Some("codex:gpt-5"), ["cursor:auto".to_string()].as_slice())
    );
}
const CHECKS: &str = r#"
start = "checks"
most_steps = 5
on = { closed = "done" }

[states.checks]
run = "echo \"from=$KLEENE_FROM\" >> seen; cat state 2>/dev/null"
on = { green = "ship", red = "fix" }

[states.fix]
task = "Fix {checks}"
next = "checks"
most = 2
past = "ask"

[states.ask]
on = { approved = "ship" }

[states.ship]
run = "echo \"shipped after: $KLEENE_REPORT\" | tee shipped"
next = "done"
"#;

/// A model that refuses every call.
struct Down;
impl crate::model::Model for Down {
    fn name(&self) -> &'static str {
        "down"
    }
    fn complete(
        &self,
        _: &crate::model::Request<'_>,
        _: &Interrupt,
        _: &mut dyn FnMut(&crate::model::Delta),
    ) -> Result<crate::model::Reply, crate::model::ModelError> {
        Err(crate::model::ModelError::Refused { status: 400, body: "no".into() })
    }
}

const TRIED: &str = r#"
start = "ready"

[states.ready]
run = "echo \"word=$KLEENE_WORD\" >> words; cat go 2>/dev/null"
on = { go = "work" }

[states.work]
task = "Do {input}"
next = "done"
tries = 2
failed = "ask"

[states.ask]
on = { approved = "work" }
"#;

#[test]
fn parallel_reports_are_selected_by_field_and_unknown_transitions_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let mut flow: Flow = toml::from_str(
        r#"
start="inspect"
[states.inspect]
parallel={ api="API {input}", ui="UI {input}" }
next="review"
[states.review]
task="Review {inspect.api}"
on={ accept="done", retry="inspect" }
"#,
    )
    .unwrap();
    flow.name = "parallel".into();
    let agents = crate::agents::tests::agents_with(
        std::sync::Arc::new(crate::agents::tests::Echo),
        std::sync::Arc::new(crate::frontend::Nobody),
    );
    let seen = Seen::default();
    let kept = Runs::new(tmp.path().into());
    let around = Around {
        agents: &agents,
        stop: &Interrupt::default(),
        frontend: &seen,
        hooks: &Hooks::default(),
        root: tmp.path(),
        runs: Some(&kept),
    };
    run(&flow, "audit", &around).unwrap();
    let runs = kept.waiting();
    let kept = &runs[0];
    assert_eq!(kept.steps, 3);
    assert!(kept.reports["review"].contains("API audit"));
    assert!(!kept.reports["review"].contains("UI audit"));
    assert!(agents.unreported(1).is_none());
    assert!(resume(&[flow], &format!("{} accept", kept.id), &around).unwrap().contains("is done"));
}

#[test]
fn an_agent_that_does_not_finish_is_tried_again_and_then_the_run_goes_where_failed_says() {
    let tmp = tempfile::tempdir().unwrap();
    let mut flow: Flow = toml::from_str(TRIED).unwrap();
    flow.name = "tried".into();
    assert_eq!(flow.check(&[]), Ok(()));
    let agents =
        crate::agents::tests::agents_with(std::sync::Arc::new(Down), std::sync::Arc::new(crate::frontend::Nobody));
    let (seen, stop, runs, hooks) =
        (Seen::default(), Interrupt::default(), Runs::new(tmp.path().join("runs")), Hooks::default());
    let around =
        Around { agents: &agents, stop: &stop, frontend: &seen, hooks: &hooks, root: tmp.path(), runs: Some(&runs) };

    // A command is told when it is asked once more: `KLEENE_WORD` is `again` then, and empty the first time.
    run(&flow, "the login", &around).unwrap();
    let id = runs.waiting()[0].id.clone();
    fs::write(tmp.path().join("go"), "NEXT: go\n").unwrap();
    // The agent's first try does not finish: the run waits at its state, for `again`.
    let said = resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
    assert_eq!(fs::read_to_string(tmp.path().join("words")).unwrap(), "word=\nword=again\n");
    assert!(said.starts_with("The flow `tried` waits at `work` for `again`."), "{said}");
    assert_eq!(runs.waiting()[0].failures["work"], 1);
    // The second in a row is its last: the run goes to `failed`, and the count starts again.
    let said = resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
    assert!(said.starts_with("The flow `tried` waits at `ask` for `approved`."), "{said}");
    assert!(said.contains("did not finish 2 times in a row: on to `ask`"), "{said}");
    let kept = runs.waiting();
    assert!(kept[0].failures.is_empty() && kept[0].came_from.as_deref() == Some("work"));

    let mut odd = flow.clone();
    odd.states.get_mut("work").unwrap().failed = None;
    assert!(odd.check(&[]).unwrap_err().contains("needs `tries` and `failed` together"));
    odd.states.get_mut("work").unwrap().failed = Some("nowhere".into());
    assert!(odd.check(&[]).unwrap_err().contains("goes to `nowhere`"));
    odd.states.get_mut("work").unwrap().tries = None;
    odd.states.get_mut("work").unwrap().failed = None;
    odd.states.get_mut("ready").unwrap().tries = Some(2);
    odd.states.get_mut("ready").unwrap().failed = Some("ask".into());
    assert!(odd.check(&[]).unwrap_err().contains("only where an agent works"));
}

#[test]
fn a_command_state_decides_the_way_without_a_model_and_waits_where_it_names_none() {
    let tmp = tempfile::tempdir().unwrap();
    let mut flow: Flow = toml::from_str(CHECKS).unwrap();
    flow.name = "checks".into();
    assert_eq!(flow.check(&[]), Ok(()));
    let agents = crate::agents::tests::agents_with(
        std::sync::Arc::new(crate::agents::tests::Echo),
        std::sync::Arc::new(crate::frontend::Nobody),
    );
    let (seen, stop, runs, hooks) =
        (Seen::default(), Interrupt::default(), Runs::new(tmp.path().join("runs")), Hooks::default());
    let around =
        Around { agents: &agents, stop: &stop, frontend: &seen, hooks: &hooks, root: tmp.path(), runs: Some(&runs) };

    // The command names no word yet: the run waits there, for the state's words, the flow's and `again`.
    let said = run(&flow, "the login", &around).unwrap();
    assert!(said.starts_with("The flow `checks` waits at `checks` for `green`, `red`, `closed`, `again`."), "{said}");
    let kept = runs.waiting();
    let id = kept[0].id.clone();
    assert_eq!((kept[0].at.as_str(), kept[0].steps, kept[0].times["checks"]), ("checks", 0, 1));
    let words: Vec<String> = ["green", "red", "closed", "again"].map(String::from).to_vec();
    assert_eq!(
        seen.0.lock().unwrap().split_off(0),
        [
            Event::FlowStarted { run: id.clone(), flow: "checks".into(), word: None },
            Event::FlowStep { run: id.clone(), flow: "checks".into(), state: "checks".into(), agent: 0 },
            Event::FlowWaits {
                run: id.clone(),
                revision: 0,
                input: "the login".into(),
                flow: "checks".into(),
                state: "checks".into(),
                words
            },
        ]
    );

    // Once more with the checks red: fix, check, fix, check, and the third fix is passed over to `ask`.
    fs::write(tmp.path().join("state"), "two tests fail\nNEXT: red\n").unwrap();
    let said = resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
    assert!(said.starts_with("The flow `checks` waits at `ask` for `approved`, `closed`."), "{said}");
    assert!(said.contains("Step `fix` worked 2 times, its most: on to `ask`."), "{said}");
    let kept = runs.waiting();
    assert_eq!((kept[0].at.as_str(), kept[0].steps, kept[0].times["fix"]), ("ask", 2, 2));
    assert!(kept[0].reports["fix"].contains("two tests fail"), "a command's report is put in a task");
    let from = fs::read_to_string(tmp.path().join("seen")).unwrap();
    assert_eq!(from.lines().collect::<Vec<_>>(), ["from=", "from=", "from=fix", "from=fix"]);

    // A word told from outside counts each state anew: sent back, `fix` works again, twice more. A command
    // state takes `back` too, as a word told to it or as what it says.
    let mut again = flow.clone();
    again.states.get_mut("ask").unwrap().on.insert("more".into(), "back".into());
    again.states.get_mut("checks").unwrap().on.insert("undo".into(), "back".into());
    assert_eq!(again.check(&[]), Ok(()));
    let copy = tmp.path().join("kept-run.json");
    fs::copy(runs.file(&id), &copy).unwrap();
    let said = resume(std::slice::from_ref(&again), &format!("{id} more"), &around).unwrap();
    assert!(said.starts_with("The flow `checks` waits at `ask` for"), "{said}");
    let kept = runs.waiting();
    assert_eq!((kept[0].steps, kept[0].times["fix"]), (4, 2), "each state counted from the word on");
    fs::rename(&copy, runs.file(&id)).unwrap();
    seen.0.lock().unwrap().clear();

    // A command with `next` does what is to be done on the way, with the report before it.
    let done = resume(std::slice::from_ref(&flow), &format!("{id} approved"), &around).unwrap();
    assert!(done.starts_with("The flow `checks` is done."), "{done}");
    let shipped = fs::read_to_string(tmp.path().join("shipped")).unwrap();
    assert!(shipped.starts_with("shipped after: two tests fail"), "{shipped}");

    // A word told from outside goes on from a waiting command as from any waiting state.
    fs::remove_file(tmp.path().join("state")).unwrap();
    run(&flow, "x", &around).unwrap();
    let id = runs.waiting()[0].id.clone();
    let done = resume(std::slice::from_ref(&flow), &format!("{id} Green"), &around).unwrap();
    assert!(done.starts_with("The flow `checks` is done."), "{done}");

    // A command that fails leaves its run waiting too, and its agents' steps are the flow's own number.
    let mut failing = flow.clone();
    failing.states.get_mut("ship").unwrap().run = "echo no network >&2; exit 3".into();
    fs::write(tmp.path().join("state"), "NEXT: green\n").unwrap();
    let said = run(&failing, "x", &around).unwrap();
    assert!(said.starts_with("The flow `checks` waits at `ship` for `closed`, `again`."), "{said}");
    assert!(said.contains("names no way on yet") && said.contains("no network"), "{said}");
    let id = runs.waiting()[0].id.clone();
    resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
    assert!(runs.waiting().is_empty());
    let mut long = flow.clone();
    long.states.get_mut("fix").unwrap().most = Some(9);
    fs::write(tmp.path().join("state"), "NEXT: red\n").unwrap();
    assert!(run(&long, "x", &around).unwrap_err().starts_with("The flow `checks` went past 5 steps."));
    let mut round = flow.clone();
    round.states.get_mut("fix").unwrap().run = "true".into();
    round.states.get_mut("fix").unwrap().task = String::new();
    round.states.get_mut("fix").unwrap().most = Some(1000);
    let spun = run(&round, "x", &around).unwrap_err();
    assert!(spun.starts_with("The flow `checks` went through 200 states without waiting or ending."), "{spun}");

    let mut odd = flow.clone();
    odd.states.get_mut("ship").unwrap().task = "Ship".into();
    assert!(odd.check(&[]).unwrap_err().contains("runs a command, so no agent works in it"));
    odd.states.get_mut("ship").unwrap().task = String::new();
    odd.states.get_mut("fix").unwrap().past = None;
    assert!(odd.check(&[]).unwrap_err().contains("needs `most` and `past` together"));
    odd.states.get_mut("fix").unwrap().past = Some("nowhere".into());
    assert!(odd.check(&[]).unwrap_err().contains("goes to `nowhere`"));
}
