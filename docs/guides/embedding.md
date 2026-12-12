---
title: Rust library
description: Embed the workflow engine, kleene-core, in a program of your own.
---

# Rust library

The core is in [`crates/kleene-core`](https://github.com/vsdudakov/kleene/blob/main/crates/kleene-core). To embed a local checkout:

```toml
[dependencies]
kleene-core = { path = "../kleene/crates/kleene-core" }
```

```rust
use kleene_core::{Config, Interrupt, Io, RunResult, Session};

fn review(config: Config, io: &mut dyn Io) -> RunResult {
    let mut session = Session::new(config, Vec::new());
    session.run("review", "Review the changes", io, &Interrupt::default())
}
```

The host supplies `Config` and handles `Io` events and permission requests.
`Session::with_parts` accepts a custom model, index, and tool providers.
See the [architecture guide](../architecture.md) and
[embedding reference](https://github.com/vsdudakov/kleene/blob/main/ARCHITECTURE.md#embedding).
