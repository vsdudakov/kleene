---
title: Rust library
description: Embed kleene's agent, kleene-core, in a program of your own.
---

# Rust library

The agent is in [`crates/kleene-core`](https://github.com/vsdudakov/kleene/blob/main/crates/kleene-core). To embed a local checkout:

```toml
[dependencies]
kleene-core = { path = "../kleene/crates/kleene-core" }
```

```rust
use kleene_core::budget::Budget;
use kleene_core::chat::{Chat, Setup};
use kleene_core::events::{Mode, TurnResult};
use kleene_core::frontend::Nobody;
use kleene_core::model::Effort;
use std::path::PathBuf;
use std::sync::Arc;

fn review(root: PathBuf) -> TurnResult {
    let setup = Setup {
        settings_files: vec![root.join(".kleene/settings.json")],
        root,
        model: "codex".into(),
        base_url: "http://127.0.0.1:18000/v1".into(),
        api_key: None,
        effort: Effort::Medium,
        mode: Mode::Auto,
        budget: Budget::default(),
        roomy: Some(Budget::roomy()),
        instructions: Vec::new(),
        sessions: None,
        sandbox: None,
        servers: Vec::new(),
        memory: None,
        alone: true,
        skill_dirs: Vec::new(),
        agent_dirs: Vec::new(),
        flow_dirs: Vec::new(),
        fallback: Vec::new(),
        search: None,
        max_turns: None,
        max_budget_usd: None,
    };
    let mut chat = Chat::new(setup, Arc::new(Nobody));
    chat.say("Review the uncommitted changes")
}
```

`Chat` is one conversation with the main agent: `say` runs a turn and returns how it ended (`status`, `answer`,
`files_changed`); a further `say` continues the same conversation. The host supplies a `Setup` (the model, the
effort, the permission mode, the settings files with their rules, hooks and MCP servers, and MCP servers of its own
in `servers`) and a `Frontend` (`kleene_core::frontend`): it is shown every event, answers each permission question
and says the mode. `Nobody` shows nothing and answers every question `Answer::Nobody`, which refuses the step and
not the turn. `max_turns` and `max_budget_usd` bound what the work may take, as
[`kleene run --max-turns` and `--max-budget-usd`](using.md#limits) do: a turn stopped by one ends with `stop`
`max_turns` or `max_budget_usd`. `kleene_core::session::spawn` runs a chat on a thread of its own, driven by commands, as a frontend
that waits for nothing uses it. See the [architecture guide](../architecture.md).

A program that gives a `sandbox` calls `kleene_core::sandbox::enter()` first in its `main`: on Windows it is started
again between itself and each command. Without that call nothing is isolated there, and the chat says so.
