use super::*;
use crate::artifacts::Artifact;

struct Find;
impl HarnessStep for Find {
    fn execute(&self, ctx: &Context<'_>, _: &Bindings) -> Result<Produced, Error> {
        Ok(Produced {
            outcome: "done".into(),
            values: BTreeMap::from([(
                "items".into(),
                ProducedArtifact::on(&ctx.current, Artifact::Locations(vec!["src/a.rs".into()])),
            )]),
        })
    }
}
struct Consume {
    contract: Contract,
}
impl Subprocess for Consume {
    fn name(&self) -> &'static str {
        "consume"
    }
    fn contract(&self) -> &Contract {
        &self.contract
    }
    fn run(&self, _: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error> {
        Ok(StepResult { outcome: "done".into(), outputs: Bindings::from([("result".into(), inputs["locations"])]) })
    }
}
fn registry() -> Registry {
    let mut registry = Registry::default();
    let port = |name| Port::new(name, Kind::Locations, SnapshotRequirement::Current);
    registry
        .register(Arc::new(HarnessSubprocess {
            name: "find".into(),
            contract: Contract {
                inputs: vec![],
                outcomes: BTreeMap::from([("done".into(), vec![port("items")]), ("stuck".into(), vec![])]),
            },
            step: Find,
        }))
        .unwrap();
    registry
        .register(Arc::new(Consume {
            contract: Contract {
                inputs: vec![port("locations")],
                outcomes: BTreeMap::from([("done".into(), vec![port("result")])]),
            },
        }))
        .unwrap();
    registry
}
const MACHINE: &str = r#"
name = "locate-and-consume"
start = "locate"
max_steps = 8
[contract]
inputs = []
[contract.outcomes]
done = [{name="result",kind="Locations",snapshot="current"}]
stuck = []
[states.locate]
process = "find"
[states.locate.on]
done = "consume"
stuck = "end:stuck"
[states.consume]
process = "consume"
[states.consume.inputs]
locations = "locate.items"
[states.consume.on]
done = "end:done"
[returns.done]
result = "consume.result"
[returns.stuck]
"#;
#[test]
fn machine_runs_with_explicit_ids_and_schemas_and_can_be_nested() {
    let machine = machine::FlowSubprocess::compile(MACHINE, registry()).unwrap();
    let schema = machine.contract().schema();
    assert_eq!(schema["payloads"]["Locations"]["type"], "array");
    let tmp = tempfile::tempdir().unwrap();
    let snapshot = Snapshot::capture(tmp.path()).unwrap();
    let mut state = TaskState::default();
    state.remember(snapshot.clone());
    let mut remaining = 8;
    let interrupt = crate::Interrupt::default();
    let mut ctx = Context {
        executor: None,
        state: &mut state,
        current: snapshot,
        base: None,
        remaining_steps: &mut remaining,
        interrupt: &interrupt,
    };
    let result = machine.run(&mut ctx, &Bindings::new()).unwrap();
    assert_eq!(result.outcome, "done");
    assert!(result.outputs.contains_key("result"));
    let mut parent = Registry::default();
    parent.register(Arc::new(machine)).unwrap();
    assert!(parent.get("locate-and-consume").is_ok());
}
#[test]
fn failure_path_cannot_use_outputs_promised_only_on_success() {
    let invalid = MACHINE.replace("stuck = \"end:stuck\"", "stuck = \"consume\"");
    let error = machine::FlowSubprocess::compile(&invalid, registry()).err().unwrap();
    assert!(error.to_string().contains("not guaranteed"), "{error}");
}
#[test]
fn missing_outcomes_and_unbounded_machines_are_rejected() {
    assert!(machine::FlowSubprocess::compile(&MACHINE.replace("stuck = \"end:stuck\"", ""), registry()).is_err());
    assert!(machine::FlowSubprocess::compile(&MACHINE.replace("max_steps = 8", "max_steps = 0"), registry()).is_err());
}
#[test]
fn wrong_schema_and_forged_trust_are_not_decoded_as_check_results() {
    assert!(Kind::CheckRun.decode(serde_json::json!({"trust":"confirmed","spec":1})).is_err());
    assert!(Kind::Locations.decode(serde_json::json!([17])).is_err());
}
#[test]
fn nested_machine_consumes_the_shared_budget() {
    let machine = machine::FlowSubprocess::compile(MACHINE, registry()).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let snapshot = Snapshot::capture(tmp.path()).unwrap();
    let mut state = TaskState::default();
    let mut remaining = 1;
    let interrupt = crate::Interrupt::default();
    let mut ctx = Context {
        executor: None,
        state: &mut state,
        current: snapshot,
        base: None,
        remaining_steps: &mut remaining,
        interrupt: &interrupt,
    };
    assert!(machine.run(&mut ctx, &Bindings::new()).unwrap_err().to_string().contains("budget"));
}

#[test]
fn malformed_contracts_are_rejected_at_registration_and_load() {
    let duplicate = Port::new("locations", Kind::Locations, SnapshotRequirement::Current);
    let invalid =
        Contract { inputs: vec![duplicate.clone(), duplicate], outcomes: BTreeMap::from([("done".into(), vec![])]) };
    assert!(Registry::default().register(Arc::new(Consume { contract: invalid })).is_err());
    assert!(Registry::default().register(Arc::new(Consume { contract: Contract::default() })).is_err());
    let invalid = MACHINE.replace("done = [{name=\"result\",kind=\"Locations\",snapshot=\"current\"}]",
        "done = [{name=\"result\",kind=\"Locations\",snapshot=\"current\"}, {name=\"result\",kind=\"Locations\",snapshot=\"current\"}]");
    assert!(machine::FlowSubprocess::compile(&invalid, registry()).is_err());
    assert!(machine::FlowSubprocess::compile(&format!("{MACHINE}\n[returns.unused]\n"), registry()).is_err());
}

#[test]
fn baseline_outputs_keep_their_snapshot_and_invalid_outputs_publish_nothing() {
    struct Observe(Snapshot);
    impl HarnessStep for Observe {
        fn execute(&self, _: &Context<'_>, _: &Bindings) -> Result<Produced, Error> {
            Ok(Produced {
                outcome: "done".into(),
                values: BTreeMap::from([(
                    "items".into(),
                    ProducedArtifact::on(&self.0, Artifact::Locations(vec!["a.py".into()])),
                )]),
            })
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let base = Snapshot::capture(tmp.path()).unwrap();
    std::fs::write(tmp.path().join("a.py"), "new").unwrap();
    let current = Snapshot::capture(tmp.path()).unwrap();
    let mut state = TaskState::default();
    state.remember(base.clone());
    let mut remaining = 3;
    let interrupt = crate::Interrupt::default();
    let mut ctx = Context {
        executor: None,
        state: &mut state,
        current,
        base: Some(base.id.clone()),
        remaining_steps: &mut remaining,
        interrupt: &interrupt,
    };
    let step = Checked(HarnessSubprocess {
        name: "baseline".into(),
        contract: Contract {
            inputs: vec![],
            outcomes: BTreeMap::from([(
                "done".into(),
                vec![Port::new("items", Kind::Locations, SnapshotRequirement::Base)],
            )]),
        },
        step: Observe(base.clone()),
    });
    let result = step.run(&mut ctx, &Bindings::new()).unwrap();
    ctx.state.resolve(&result.outputs, "items", Kind::Locations, At::Snapshot(&base.id)).unwrap();
    let before = serde_json::to_value(&ctx.state).unwrap();
    let bad = Checked(HarnessSubprocess {
        name: "wrong-baseline".into(),
        contract: step.contract().clone(),
        step: Observe(ctx.current.clone()),
    });
    assert!(bad.run(&mut ctx, &Bindings::new()).is_err());
    assert_eq!(serde_json::to_value(&ctx.state).unwrap(), before);
}

#[test]
fn a_closed_cycle_is_rejected_even_with_a_runtime_budget() {
    let text = MACHINE
        .replace("done = \"end:done\"", "done = \"locate\"")
        .replace("stuck = \"end:stuck\"", "stuck = \"locate\"");
    let error = machine::FlowSubprocess::compile(&text, registry()).err().expect("closed cycle");
    assert!(error.to_string().contains("terminal outcome"), "{error}");
}

#[test]
fn cancellation_during_the_terminal_subprocess_cannot_return_done() {
    struct Cancel {
        contract: Contract,
    }
    impl Subprocess for Cancel {
        fn name(&self) -> &'static str {
            "cancel"
        }
        fn contract(&self) -> &Contract {
            &self.contract
        }
        fn run(&self, ctx: &mut Context<'_>, _: &Bindings) -> Result<StepResult, Error> {
            ctx.interrupt.raise();
            Ok(StepResult { outcome: "done".into(), outputs: Bindings::new() })
        }
    }
    let mut registry = Registry::default();
    registry
        .register(Arc::new(Cancel {
            contract: Contract { inputs: vec![], outcomes: BTreeMap::from([("done".into(), vec![])]) },
        }))
        .unwrap();
    let machine = machine::FlowSubprocess::compile(
        r#"
name = "terminal-cancel"
start = "work"
[contract]
inputs = []
[contract.outcomes]
done = []
[states.work]
process = "cancel"
[states.work.on]
done = "end:done"
[returns.done]
"#,
        registry,
    )
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut state = TaskState::default();
    let mut budget = 2;
    let interrupt = crate::Interrupt::default();
    let mut ctx = Context {
        executor: None,
        state: &mut state,
        current: Snapshot::capture(tmp.path()).unwrap(),
        base: None,
        remaining_steps: &mut budget,
        interrupt: &interrupt,
    };
    assert!(machine.run(&mut ctx, &Bindings::new()).unwrap_err().to_string().contains("interrupted"));
}
