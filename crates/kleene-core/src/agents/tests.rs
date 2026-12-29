use super::*;
use crate::budget::Budget;
use crate::frontend::Nobody;
use crate::gate::Permissions;
use crate::model::{Delta, Effort, Model, ModelError, Reply, Request};
use crate::tools::{Place, Toolbox};
use serde_json::json;

#[test]
fn each_agent_gets_a_worktree_of_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    // (No commit yet: no worktree.)
    git(&["init", "-q"]);
    assert!(worktree(root, 1).is_none());
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    std::fs::write(root.join("tracked.txt"), "base").unwrap();
    git(&["add", "tracked.txt"]);
    git(&["commit", "-qm", "base"]);
    std::fs::write(root.join("tracked.txt"), "local edit").unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/spec.md"), "new, not added").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("spec.md", root.join("docs/latest.md")).unwrap();
    let flow = Worktree::flow(root, "test-run", None).unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(flow.path.join("tracked.txt")).unwrap(), "local edit");
    assert_eq!(std::fs::read_to_string(flow.path.join("docs/spec.md")).unwrap(), "new, not added");
    #[cfg(unix)]
    assert_eq!(std::fs::read_link(flow.path.join("docs/latest.md")).unwrap(), std::path::Path::new("spec.md"));
    std::fs::write(flow.path.join("tracked.txt"), "agent fix").unwrap();
    let resumed = Worktree::flow(root, "test-run", Some(&flow.base)).unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(resumed.path.join("tracked.txt")).unwrap(), "agent fix");
    assert_eq!(std::fs::read_to_string(root.join("tracked.txt")).unwrap(), "local edit");
    assert!(Worktree::flow(root, "missing", Some(&flow.base)).is_err());
    let one = worktree(root, 1).unwrap();
    let two = worktree(root, 2).unwrap();
    let three = worktree(root, 3).unwrap();
    assert!(one.path.is_dir() && two.path.is_dir() && one.path != two.path);
    assert_eq!(one.branch, format!("worktree-{}", turn_of(1)));
    // (An agent that left nothing leaves no worktree and no branch; one that committed, or wrote a file, does.)
    let branches = || {
        let out = std::process::Command::new("git").arg("-C").arg(root).args(["branch"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    git(&["-C", &two.path.to_string_lossy(), "commit", "-q", "--allow-empty", "-m", "work"]);
    // (Committed, then gone back to look at the base: its branch has the work.)
    git(&["-C", &two.path.to_string_lossy(), "checkout", "-q", "--detach", &two.base]);
    std::fs::write(three.path.join("new.txt"), "x").unwrap();
    for tree in [&one, &two, &three] {
        tree.remove_if_unused(root);
    }
    assert!(!one.path.exists() && !branches().contains(&one.branch), "{}", branches());
    assert!(two.path.is_dir() && branches().contains(&two.branch));
    assert!(three.path.join("new.txt").is_file() && branches().contains(&three.branch));
}

/// A model that answers each task with its own words after a moment.
pub(crate) struct Echo;
impl Model for Echo {
    fn name(&self) -> &'static str {
        "echo"
    }
    fn complete(
        &self,
        request: &Request<'_>,
        _: &crate::Interrupt,
        _: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        std::thread::sleep(Duration::from_millis(50));
        let task = request.messages.last().and_then(|m| m["content"].as_str()).unwrap_or_default();
        Ok(Reply { content: format!("did {task}"), ..Reply::default() })
    }
}

#[test]
fn group_reports_the_failed_sibling_even_if_the_first_is_still_running() {
    let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
    let adopt =
        || agents.adopt_command("job", crate::Interrupt::default(), Arc::new(Tagged::new(0, agents.frontend())), 0);
    let (first, second) = (adopt(), adopt());
    agents.finish(second, broke("2".into(), &"failure"));
    assert_eq!(agents.join_group(&[first, second], Duration::ZERO, &crate::Interrupt::default()), Err(second));
    assert!(agents.stop(first));
}

#[test]
fn a_command_sent_to_the_background_as_the_session_ends_is_stopped() {
    let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
    agents.close();
    let stop = crate::Interrupt::default();
    agents.adopt_command("make", stop.clone(), Arc::new(Tagged::new(0, agents.frontend())), 0);
    assert!(stop.is_raised());
}

#[test]
fn an_agent_that_ends_unwaited_is_announced_once_with_its_report_and_a_stopped_one_is_not() {
    let (go, held) = std::sync::mpsc::channel();
    let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
    let (told, ended) = std::sync::mpsc::channel();
    agents.on_end(Arc::new(move |id| {
        let _ = told.send(id);
    }));
    let (stopped, done) = (agents.start("stopped", None), agents.start("done", None));
    assert!(agents.stop(stopped));
    go.send(()).unwrap();
    assert_eq!(ended.recv_timeout(Duration::from_secs(10)).unwrap(), done);
    let report = agents.unreported(done).unwrap();
    assert!(report.starts_with(&format!("Agent {done} finished.")) && report.contains("did done"), "{report}");
    assert_eq!(agents.unreported(done), None, "a report is given once");
    assert!(ended.recv_timeout(Duration::from_millis(300)).is_err(), "the stopped one is not announced");
}

/// Agents that answer with `model`, shown to `frontend`.
pub(crate) fn agents_with(model: Arc<dyn Model>, frontend: Arc<dyn Frontend>) -> Agents {
    let make: Arc<Maker> = Arc::new(move |_: &dyn Frontend, _: Option<&Subagent>| {
        let agent = Agent {
            model: Arc::clone(&model),
            effort: Effort::Medium,
            max_tokens: 100,
            replay_reasoning: false,
            tools: Toolbox::new(Vec::new()),
            place: place(),
            permissions: Arc::new(Mutex::new(Permissions::default())),
            ends_turns: false,
            limits: None,
        };
        (agent, "system".into())
    });
    Agents::new(make, frontend, Vec::new())
}

fn place() -> Place {
    Place {
        root: ".".into(),
        interrupt: crate::Interrupt::default(),
        budget: Budget::default(),
        model: String::new(),
        effort: Effort::Medium,
        request: String::new(),
        background: None,
    }
}

/// A model that answers with the last message once the test lets it, or stops.
struct Held(Mutex<std::sync::mpsc::Receiver<()>>);
impl Model for Held {
    fn name(&self) -> &'static str {
        "held"
    }
    fn complete(
        &self,
        request: &Request<'_>,
        stop: &crate::Interrupt,
        _: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let task = request.messages.last().and_then(|m| m["content"].as_str()).unwrap_or_default().to_string();
        while !stop.is_raised() {
            // (It waits with the lock let go: agents that held it as they waited could keep another from it, which
            // then never saw that it was stopped.)
            let let_go = self.0.lock().unwrap().try_recv().is_ok();
            if let_go {
                return Ok(Reply { content: format!("did {task}"), ..Reply::default() });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Reply { interrupted: true, ..Reply::default() })
    }
}

/// A model that runs its command first, then answers with all it was told and given since its task.
struct Runs(String, std::sync::atomic::AtomicBool);
impl Model for Runs {
    fn name(&self) -> &'static str {
        "runs"
    }
    fn complete(
        &self,
        request: &Request<'_>,
        _: &crate::Interrupt,
        _: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        if !self.1.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let arguments = json!({"command": self.0}).to_string();
            let call = crate::model::ToolCall { id: "1".into(), name: "shell".into(), arguments };
            return Ok(Reply { tool_calls: vec![call], ..Reply::default() });
        }
        let said: Vec<&str> = request.messages.iter().skip(2).filter_map(|m| m["content"].as_str()).collect();
        Ok(Reply { content: said.join("\n"), ..Reply::default() })
    }
}

/// A person who allows everything.
struct Allows;
impl Frontend for Allows {
    fn emit(&self, _: crate::events::Event) {}
    fn ask(&self, _: crate::frontend::Question) -> crate::events::Answer {
        crate::events::Answer::Yes
    }
    fn mode(&self) -> crate::events::Mode {
        crate::events::Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn what_an_agent_is_told_or_ctrl_b_in_its_view_sends_the_command_it_waits_on_to_the_background() {
    for told in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let up = tmp.path().join("up");
        let command = format!("touch '{}'; sleep 600", up.display());
        let root = tmp.path().to_path_buf();
        let make: Arc<Maker> = Arc::new(move |_: &dyn Frontend, _: Option<&Subagent>| {
            let agent = Agent {
                model: Arc::new(Runs(command.clone(), std::sync::atomic::AtomicBool::new(false))),
                effort: Effort::Medium,
                max_tokens: 100,
                replay_reasoning: false,
                tools: Toolbox::new(vec![Box::new(crate::tools::shell::Shell::default())]),
                place: Place { root: root.clone(), ..place() },
                permissions: Arc::new(Mutex::new(Permissions::default())),
                ends_turns: false,
                limits: None,
            };
            (agent, "system".into())
        });
        let agents = Agents::new(make, Arc::new(Allows), Vec::new());
        let id = agents.start("build it", None);
        while !up.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        if told {
            agents.tell(id, "the tests first").unwrap();
        } else {
            while !agents.send_to_background(id) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let result = agents.result(id, true, Duration::from_secs(20), &|| false).unwrap().unwrap();
        let why = if told { "their message comes first" } else { "The person sent this command" };
        assert!(result.answer.contains(why) && result.answer.contains("as number 2"), "{}", result.answer);
        assert_eq!(told, result.answer.contains("the tests first"), "{}", result.answer);
        // (The command runs on, its own, under the agent's number.)
        assert_eq!(agents.list().iter().filter(|(_, _, done)| !done).count(), 1);
        assert_eq!(agents.registry().agents[&2].owner, id);
        // (Its tools take and stop what it sent there, and nothing else.)
        let mine = agents.of(id);
        let other = AgentResult(mine.clone()).call(&json!({"agent": id}), &place(), &Nobody);
        assert!(!other.ok && other.for_model.contains("not of the work you sent"), "{}", other.for_model);
        assert!(AgentResult(mine.clone()).call(&json!({"agent": 2}), &place(), &Nobody).ok);
        let stopped = StopAgent(mine).call(&json!({"all": true}), &place(), &Nobody);
        assert_eq!(stopped.for_model, "Stopped: agent 2.");
        agents.stop_all();
    }
}

#[test]
fn a_command_an_agent_sent_to_the_background_is_stopped_with_the_agent() {
    let (_go, held) = std::sync::mpsc::channel();
    let held = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
    let id = held.start("work", None);
    let stop = crate::Interrupt::default();
    let command = held.adopt_command("make", stop.clone(), Arc::new(Tagged::new(id, held.frontend())), id);
    let main = held.adopt_command("serve", crate::Interrupt::default(), Arc::new(Tagged::new(0, held.frontend())), 0);
    assert!(held.stop(id));
    assert!(stop.is_raised(), "the agent's command is stopped with it");
    assert!(!held.registry().agents[&main].interrupt.is_raised(), "the main agent's is not");
    // (One taken in once its agent was stopped is stopped at once.)
    let late = crate::Interrupt::default();
    held.adopt_command("late", late.clone(), Arc::new(Tagged::new(id, held.frontend())), id);
    assert!(late.is_raised() && command != main);
    held.stop_all();
}

/// Keeps the numbers of the agents whose questions were withdrawn.
#[derive(Default)]
struct Withdrawn(Mutex<Vec<u32>>);
impl Frontend for Withdrawn {
    fn emit(&self, _: crate::events::Event) {}
    fn ask(&self, _: crate::frontend::Question) -> crate::events::Answer {
        crate::events::Answer::Nobody
    }
    fn mode(&self) -> crate::events::Mode {
        crate::events::Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
    fn withdraw(&self, agent: u32) {
        self.0.lock().unwrap().push(agent);
    }
}

#[test]
fn an_agent_told_more_as_its_turn_ends_goes_on_with_it_and_reports_both() {
    let (go, held) = std::sync::mpsc::channel();
    let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
    let id = agents.start("the first thing", None);
    let told = TellAgent(agents.clone()).call(&json!({"agent": id, "message": "and the second"}), &place(), &Nobody);
    assert!(told.ok, "{}", told.for_model);
    // (Whether it read it at its first step or after it, nothing of it is lost.)
    go.send(()).unwrap();
    go.send(()).unwrap();
    let result = agents.result(id, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
    assert!(result.answer.contains("and the second"), "{}", result.answer);
    let late = TellAgent(agents.clone()).call(&json!({"agent": id, "message": "a third"}), &place(), &Nobody);
    assert!(!late.ok && late.for_model.contains("agent_result"), "{}", late.for_model);
}

#[test]
fn the_agents_are_listed_and_stopped_one_or_all_and_their_questions_withdrawn() {
    let (_go, held) = std::sync::mpsc::channel();
    let person = Arc::new(Withdrawn::default());
    let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::clone(&person) as Arc<dyn Frontend>);
    let none = StopAgent(agents.clone()).call(&json!({"all": true}), &place(), &Nobody);
    assert!(none.ok && none.for_model.contains("No agent"), "{}", none.for_model);
    for i in 1..=3 {
        agents.start(&format!("task {i}"), None);
    }
    let listed = ListAgents(agents.clone()).call(&json!({}), &place(), &Nobody).for_model;
    assert!(listed.contains("Agent 2, working: task 2"), "{listed}");
    let mut stop = StopAgent(agents.clone());
    assert_eq!(stop.call(&json!({"agent": "2"}), &place(), &Nobody).for_model, "Stopped: agent 2.");
    let ended = |id| {
        let result = agents.result(id, true, Duration::from_secs(10), &|| false);
        result.unwrap().unwrap().stop
    };
    assert_eq!(ended(2), Some(crate::events::Stop::Cancelled));
    assert_eq!(stop.call(&json!({"all": true}), &place(), &Nobody).for_model, "Stopped: agent 1, 3.");
    assert_eq!((ended(1), ended(3)), (Some(crate::events::Stop::Cancelled), Some(crate::events::Stop::Cancelled)));
    assert_eq!(*person.0.lock().unwrap(), [2, 1, 3]);
    assert!(!stop.call(&json!({"agent": 9}), &place(), &Nobody).ok);
    assert!(!stop.call(&json!({}), &place(), &Nobody).ok, "neither one nor all: nothing is stopped unasked");
}

/// A model that panics.
struct Broken;
impl Model for Broken {
    fn name(&self) -> &'static str {
        "broken"
    }
    fn complete(&self, _: &Request<'_>, _: &crate::Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        panic!("the model fell over");
    }
}

#[test]
fn an_agent_whose_thread_panics_has_failed_and_its_place_is_free_again() {
    let agents = agents_with(Arc::new(Broken), Arc::new(Nobody));
    // (More than work at once: the last ones work only in a place a panic gave back.)
    let ids: Vec<u32> = (0..AT_ONCE + 2).map(|i| agents.start(&format!("task {i}"), None)).collect();
    for id in ids {
        let result = agents.result(id, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
        assert_eq!(result.status, Status::Failed);
        assert!(result.reason.unwrap().contains("the model fell over"));
    }
    assert_eq!(agents.registry().working, 0);
}

#[test]
fn an_agent_stopped_while_it_waits_its_turn_ends_there() {
    let (_go, held) = std::sync::mpsc::channel();
    let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
    for i in 0..=AT_ONCE {
        agents.start(&format!("task {i}"), None);
    }
    // (Whichever came last to the places there are.)
    let waiting = || {
        let registry = agents.registry();
        let waiting: Vec<u32> = registry.agents.iter().filter(|(_, e)| e.queued).map(|(id, _)| *id).collect();
        (registry.working == AT_ONCE && waiting.len() == 1).then(|| waiting[0])
    };
    let started = std::time::Instant::now();
    let last = loop {
        if let Some(id) = waiting() {
            break id;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "the agents did not take their places");
        std::thread::sleep(Duration::from_millis(10));
    };
    let listed = ListAgents(agents.clone()).call(&json!({}), &place(), &Nobody).for_model;
    assert!(listed.contains(&format!("Agent {last}, waiting its turn")), "{listed}");
    assert!(agents.tell(last, "one thing more").is_ok());
    assert!(agents.stop(last));
    // (With every place still taken.)
    let result = agents.result(last, true, Duration::from_secs(2), &|| false).unwrap().unwrap();
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::Cancelled)));
    assert_eq!(agents.registry().working, AT_ONCE);
    agents.stop_all();
}

#[test]
fn agents_work_in_parallel_and_each_report_is_taken_once_done() {
    let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
    let ids: Vec<u32> = (0..6).map(|i| agents.start(&format!("task {i}"), None)).collect();
    for (i, id) in ids.iter().enumerate() {
        let result = agents.result(*id, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
        assert_eq!(result.answer, format!("did task {i}"));
    }
    assert!(agents.list().iter().all(|(_, _, done)| *done));
    assert!(matches!(agents.result(99, false, Duration::ZERO, &|| false), Some(Err(_))));
    let taken = AgentResult(agents.clone()).call(&json!({"agent": "1", "wait": true}), &place(), &Nobody);
    assert!(taken.ok && taken.for_model.contains("did task 0"), "{}", taken.for_model);
    // (A wait the turn's stop ends at once: the main agent is free again.)
    let slow = agents.start("a long task", None);
    let stopped = crate::Interrupt::default();
    stopped.raise();
    let started = std::time::Instant::now();
    assert!(agents.result(slow, true, Duration::from_secs(10), &|| stopped.is_raised()).is_none());
    assert!(started.elapsed() < Duration::from_secs(1));
}
