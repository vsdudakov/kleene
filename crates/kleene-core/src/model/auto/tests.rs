use super::*;

/// `claude:auto` with a program in Claude Code's place: the weakest model says `level`, those in `refusing`
/// refuse, any other answers with its own name. Each call leaves a line in `calls`.
fn auto(dir: &std::path::Path, level: &str, refusing: &str) -> Auto {
    let program = dir.join("agent");
    let script = format!(
        r#"#!/bin/sh
model=default; system=
while [ $# -gt 0 ]; do
  case "$1" in --model) model=$2; shift;; --system-prompt) system=$2; shift;; esac
  shift
done
cat > /dev/null
case "$system" in "You sort"*) echo judge >> '{0}/calls'; say='{level}';; *) echo "$model" >> '{0}/calls'; say=$model
  case " {refusing} " in *" $model "*)
    echo "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"no $model left\"}}"; exit 1;; esac;;
esac
echo "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$say\"}}"
"#,
        dir.display()
    );
    crate::process::write_script(&program, &script);
    Auto::of("claude", &CLAUDE, |name| CliModel::new(name).map(|m| m.with_program(&program)))
}

/// `cursor:auto` with a program in Cursor's agent's place, as [`auto`]: those in `refusing` are not in the plan.
fn cursor(dir: &std::path::Path, level: &str, refusing: &str) -> Auto {
    let program = dir.join("cursor-agent");
    let script = format!(
        r#"#!/bin/sh
model=auto
while [ $# -gt 0 ]; do
  case "$1" in --model) model=$2; shift;; esac
  shift
done
case "$(cat)" in *"You sort"*) who=judge; say='{level}';; *) who=$model; say=$model;; esac
echo "$who $model" >> '{0}/calls'
case " {refusing} " in *" $model "*) echo "Cannot use this model: $model." >&2; exit 1;; esac
echo "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"$say\"}}]}}}}"
echo '{{"type":"result","subtype":"success","is_error":false,"result":""}}'
"#,
        dir.display()
    );
    crate::process::write_script(&program, &script);
    Auto::of("cursor", &CURSOR, |name| CliModel::new(name).map(|m| m.with_program(&program)))
}

#[test]
fn cursor_s_pools_have_a_model_of_each_provider_and_one_not_in_the_plan_gives_way_to_the_next_of_its_pool() {
    let tmp = tempfile::tempdir().unwrap();
    let auto = cursor(tmp.path(), "usual", "claude-haiku-5-5-low claude-sonnet-5-5-medium");
    let (name, reply) = turn(&auto);
    let medium = "gpt-6.2-sol-medium";
    assert_eq!((name, reply.unwrap().content), (format!("cursor:{medium}"), medium.to_string()));
    // (The judge that refused rests too: the next request is judged by the next of the light pool.)
    assert_eq!(turn(&auto).0, format!("cursor:{medium}"));
    let calls = std::fs::read_to_string(tmp.path().join("calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            "judge claude-haiku-5-5-low",
            "claude-sonnet-5-5-medium claude-sonnet-5-5-medium",
            "gpt-6.2-sol-medium gpt-6.2-sol-medium",
            "judge gpt-6.2-sol-low",
            "gpt-6.2-sol-medium gpt-6.2-sol-medium",
        ]
    );
}

#[test]
fn cursor_s_levels_go_to_its_light_medium_and_heavy_pools() {
    let ladder = Auto::new("cursor").unwrap().ladder;
    let at = |level| ladder.models[ladder.order(level)[0]].name().to_string();
    assert_eq!(at(0), "cursor:claude-haiku-5-5-low");
    assert_eq!(at(1), "cursor:claude-sonnet-5-5-medium");
    assert_eq!([at(2), at(3)], ["cursor:claude-opus-5-5-high", "cursor:claude-opus-5-5-high"]);
    assert_eq!(ladder.models.last().unwrap().name(), "cursor:default", "Cursor's own Auto, the last");
    // (A model of the heavy pool that failed at the work: none stronger takes over.)
    let failure = Failure { conversation: "fix it".into(), work: 2, model: 6, why: "it failed".into() };
    *ladder.failed.lock().unwrap() = Some(failure);
    assert_eq!(ladder.raised(2, "fix it"), (3, None));
}

fn turn(auto: &Auto) -> (String, Result<Reply, ModelError>) {
    let messages = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "go"})];
    let none = json!([]);
    let request = Request {
        messages: &messages,
        tools: &none,
        effort: Effort::Low,
        max_tokens: 100,
        session_prefix: None,
        prompt_tokens: crate::budget::Budget::default().prompt_tokens(),
        require_tool: false,
        schema: None,
        left_usd: None,
    };
    let model = auto.for_turn(&messages, &Interrupt::default()).unwrap().model;
    let reply = model.complete(&request, &Interrupt::default(), &mut |_| {});
    (model.name().to_string(), reply)
}

#[test]
fn the_agent_s_bare_name_and_auto_choose_and_any_other_name_is_that_model() {
    for name in ["claude", "claude:auto", "codex", "codex:auto", "cursor", "cursor:auto"] {
        assert_eq!(Auto::new(name).unwrap().name(), name);
    }
    for name in ["claude:default", "claude:opus", "codex:gpt-6-luna", "cursor:default", "inkling-2-mini"] {
        assert!(Auto::new(name).is_none(), "{name}");
    }
}

#[test]
fn the_turn_is_the_work_of_the_model_for_the_request_s_level() {
    for (said, model, effort) in [
        ("small", "haiku", Effort::Low),
        ("Usual.", "sonnet", Effort::Medium),
        ("hard", "opus", Effort::Medium),
        ("hardest", "fable", Effort::High),
        ("I cannot say", "sonnet", Effort::Medium),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let auto = auto(tmp.path(), said, "");
        let chosen = auto.for_turn(&[], &Interrupt::default()).unwrap().model;
        assert_eq!(chosen.turn_effort(), Some(effort), "{said}");
        let (name, reply) = turn(&auto);
        assert_eq!((name, reply.unwrap().content), (format!("claude:{model}"), model.to_string()), "{said}");
    }
}

#[test]
fn the_agent_that_hands_work_over_is_judged_by_what_it_does_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("agent");
    // (The judge says `hardest` of any request, unless it was told the agent hands the work over.)
    let script = r#"#!/bin/sh
system=
while [ $# -gt 0 ]; do
  case "$1" in --system-prompt) system=$2; shift;; esac
  shift
done
cat > /dev/null
case "$system" in *"hands work to background agents"*) say=usual;; *) say=hardest;; esac
echo "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$say\"}"
"#;
    crate::process::write_script(&program, script);
    let open = || Auto::of("claude", &CLAUDE, |name| CliModel::new(name).map(|m| m.with_program(&program)));
    let messages = [json!({"role": "user", "content": "big work"})];
    let chosen = |auto: &Auto| {
        let model = auto.for_turn(&messages, &Interrupt::default()).unwrap().model;
        (model.name().to_string(), model.turn_effort())
    };
    assert_eq!(chosen(&open()), ("claude:fable".to_string(), Some(Effort::High)));
    assert_eq!(chosen(&open().handing_over()), ("claude:sonnet".to_string(), Some(Effort::Medium)));
}

#[test]
fn a_short_reply_that_goes_on_keeps_the_level_of_the_work_and_the_judge_is_not_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let (program, calls) = (tmp.path().join("agent"), tmp.path().join("calls"));
    let script = format!(
        "#!/bin/sh\ncat > /dev/null\necho x >> '{}'\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"hard\"}}'\n",
        calls.display()
    );
    crate::process::write_script(&program, &script);
    let auto = Auto::of("claude", &CLAUDE, |name| CliModel::new(name).map(|m| m.with_program(&program)));
    let asked = || std::fs::read_to_string(&calls).map_or(0, |t| t.lines().count());
    let level = |messages: &[Value]| {
        let model = auto.for_turn(messages, &Interrupt::default()).unwrap().model;
        model.name().to_string()
    };
    let mut messages = vec![json!({"role": "user", "content": "find why the login fails"})];
    let hard = level(&messages);
    assert_eq!(asked(), 1);
    let usual = auto.ladder.models[auto.ladder.own(USUAL)].name().to_string();
    assert_ne!(hard, usual, "the judge's level, not the usual one");
    messages.push(json!({"role": "assistant", "content": "The token expires early. Fix it?"}));
    messages.push(json!({"role": "user", "content": "да, делай"}));
    assert_eq!((level(&messages), asked()), (hard, 1), "a short reply is not judged");
    messages.push(json!({"role": "assistant", "content": "Fixed."}));
    messages.push(json!({"role": "user", "content": "now add a test for the expiry, and one for the refresh"}));
    let _ = level(&messages);
    assert_eq!(asked(), 2, "a request of its own is judged");
    let other = [json!({"role": "user", "content": "да"})];
    let _ = level(&other);
    assert_eq!(asked(), 3, "a new conversation is judged, however short");
}

#[test]
fn codex_s_two_models_share_the_four_levels() {
    let ladder = Auto::new("codex").unwrap().ladder;
    let at = |level| ladder.models[ladder.order(level)[0]].name().to_string();
    assert_eq!([at(0), at(1)], ["codex:gpt-6.2-sol", "codex:gpt-6.2-sol"]);
    assert_eq!([at(2), at(3)], ["codex:gpt-6.3-astra", "codex:gpt-6.3-astra"]);
}

#[test]
fn a_model_that_refuses_is_passed_over_and_not_asked_again_for_a_while() {
    let tmp = tempfile::tempdir().unwrap();
    let auto = auto(tmp.path(), "hardest", "fable");
    assert_eq!(turn(&auto).1.unwrap().content, "opus");
    assert_eq!(turn(&auto).0, "claude:opus");
    let calls = std::fs::read_to_string(tmp.path().join("calls")).unwrap();
    assert_eq!(calls.lines().collect::<Vec<_>>(), ["judge", "fable", "opus", "judge", "opus"]);
}

/// A turn of `auto`'s in the conversation that began with `first`, which ended so; its model, its effort and
/// what the person was told.
fn works(auto: &Auto, first: &str, failure: Option<&str>) -> (String, Option<Effort>, Option<String>) {
    let messages = [
        json!({"role": "user", "content": first}),
        json!({"role": "assistant", "content": "Tried."}),
        json!({"role": "user", "content": "go on"}),
    ];
    let turn = auto.for_turn(&messages, &Interrupt::default()).unwrap();
    turn.model.worked(failure);
    (turn.model.name().to_string(), turn.model.turn_effort(), turn.note)
}

#[test]
fn a_model_that_fails_at_the_work_gives_way_to_a_stronger_one_until_the_work_is_done() {
    let tmp = tempfile::tempdir().unwrap();
    let auto = auto(tmp.path(), "usual", "");
    let why = "`cargo test` failed 3 times, each after an edit";
    let failed = Some(why);
    let told = |next: &str, before: &str| Some(format!("claude:{next} takes over from claude:{before}: {why}."));
    let medium = Some(Effort::Medium);
    assert_eq!(works(&auto, "fix it", failed), ("claude:sonnet".into(), medium, None));
    assert_eq!(works(&auto, "another", None).0, "claude:sonnet", "another conversation");
    assert_eq!(works(&auto, "fix it", failed).0, "claude:sonnet", "which took the place of this one");
    assert_eq!(works(&auto, "fix it", failed), ("claude:opus".into(), medium, told("opus", "sonnet")));
    assert_eq!(works(&auto, "fix it", failed), ("claude:fable".into(), Some(Effort::High), told("fable", "opus")));
    // (There is none stronger: it goes on, and nothing takes over.)
    assert_eq!(works(&auto, "fix it", None), ("claude:fable".into(), Some(Effort::High), None));
    assert_eq!(works(&auto, "fix it", None), ("claude:sonnet".into(), medium, None), "done: the usual choice");
}

#[test]
fn a_smaller_request_and_a_new_conversation_keep_their_own_model() {
    let tmp = tempfile::tempdir().unwrap();
    let usual = auto(tmp.path(), "usual", "");
    works(&usual, "fix it", Some("it failed"));
    let small = Auto { name: "claude".into(), ladder: Arc::clone(&usual.ladder), hands_over: false };
    std::fs::create_dir(tmp.path().join("small")).unwrap();
    let judge = auto(&tmp.path().join("small"), "small", "");
    let (level, _) = judge.judge(&[], &Interrupt::default());
    assert_eq!(small.ladder.raised(level, "fix it"), (0, None), "a commit on the side");
    assert_eq!(usual.ladder.raised(1, "fix it").0, 2);
    // (The same first words, with no reply to them yet.)
    let first = [json!({"role": "user", "content": "fix it"})];
    assert_eq!(usual.for_turn(&first, &Interrupt::default()).unwrap().model.name(), "claude:sonnet");
}

#[test]
fn nothing_takes_over_when_the_stronger_models_refused_lately() {
    let tmp = tempfile::tempdir().unwrap();
    let auto = auto(tmp.path(), "usual", "");
    works(&auto, "fix it", Some("it failed"));
    for model in [2, 3] {
        auto.ladder.refused.lock().unwrap()[model] = Some(Instant::now());
    }
    let (model, _, note) = works(&auto, "fix it", None);
    assert_eq!((model.as_str(), note), ("claude:sonnet", None));
}

#[test]
fn codex_s_stronger_model_takes_over_too() {
    let ladder = Auto::new("codex").unwrap().ladder;
    let failure = Failure { conversation: "fix it".into(), work: 0, model: 0, why: "it failed".into() };
    *ladder.failed.lock().unwrap() = Some(failure);
    let (level, note) = ladder.raised(0, "fix it");
    assert_eq!(
        (level, note.as_deref()),
        (2, Some("codex:gpt-6.3-astra takes over from codex:gpt-6.2-sol: it failed."))
    );
}

#[test]
fn when_every_model_refuses_the_first_refusal_is_said() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, reply) = turn(&auto(tmp.path(), "usual", "haiku sonnet opus fable default"));
    assert!(reply.unwrap_err().to_string().contains("no sonnet left"));
}

#[test]
fn a_request_is_judged_with_what_was_said_before_it() {
    let messages = [
        json!({"role": "system", "content": "S"}),
        json!({"role": "user", "content": "why does it deadlock?"}),
        json!({"role": "assistant", "content": "Two locks. Fix it?"}),
        json!({"role": "user", "content": "да"}),
    ];
    let text = shown(&messages);
    assert!(text.contains("<earlier_request>\nwhy does it deadlock?") && text.contains("Two locks. Fix it?"));
    assert!(text.contains("<request>\nда\n</request>"));
    assert!(!shown(&messages[..2]).contains("earlier_request"));
    assert!(ends(&"я".repeat(9000), SHOWN).chars().count() < SHOWN + 10);
}
