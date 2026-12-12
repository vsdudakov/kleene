---
title: Contributing
description: How to build, test and send a change to kleene.
---

# Contributing

Bug reports and focused pull requests are welcome through the repository's
[issues](https://github.com/vsdudakov/kleene/issues) and
[pull requests](https://github.com/vsdudakov/kleene/pulls).

## Development setup

Install Git and Rust through rustup, clone the repository, and run:

```sh
cargo build --workspace --locked
cargo test --workspace --locked
```

The toolchain is pinned in `rust-toolchain.toml`. Workspace tests use scripted
models; a model server is needed only for interactive use and model benchmarks.

## Before submitting a change

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Explain the concrete problem, resulting behavior, and relevant validation in the
pull request. Add regression coverage for changes to execution, permissions,
completion conditions, or protocol handling. Update architecture documentation
and workflow diagrams when transitions or responsibility boundaries change.

Read the relevant [architecture decisions](https://github.com/vsdudakov/kleene/blob/main/docs/adr/README.md) before changing a
mechanism. Record a new decision or a dated addendum in `docs/adr` in the same
commit as its implementation and tests. Proposed capabilities must remain marked
as proposed until implemented and verified.

Keep model decisions separate from execution authority. The engine validates
proposals, applies tool permissions, accounts for usage, respects cancellation,
and preserves an honest incomplete/failed result. A model's claim of success is
not a passing check. Changes to these boundaries should include failure cases.

## Reporting bugs

Include the commit or version, operating system, command or flow, model/server,
and a minimal reproduction. For terminal problems, include the terminal and its
size. Redact credentials, private source, and personal data before attaching run
logs; `.kleene/` contains local session and repository state.

## Model measurements

Use the documented [benchmark tooling](https://github.com/vsdudakov/kleene/blob/main/bench/README.md). Report the endpoint,
model, effort, budgets, fixtures, and whether the result was complete. Scripted
tests establish execution behavior; they do not establish model review accuracy.

## License

Kleene is licensed under [Apache 2.0](https://github.com/vsdudakov/kleene/blob/main/LICENSE). Contributions are made under the
same license.
