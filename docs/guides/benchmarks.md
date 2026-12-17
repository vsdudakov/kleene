---
title: Benchmarks
description: "kleene-bench: coding agents measured on the same tasks and model, graded apart from the agent."
---

<!-- The same text as bench/README.md: change both. -->

# Benchmarks

Coding agents measured on tasks, for quality and speed: kleene, OpenCode, Claude Code and Codex, on the same
tasks and the same model.

```text
bench/
├── suites/      dev, art, smoke: which tasks a run takes
├── tasks/       the tasks, by where they come from
├── harness/     what makes a task's project and grades it (Python, no network)
├── scenarios/   the data of the generated developer tasks
├── fixtures/    eight small applications in eight languages
└── results/     runs (ignored by git)
```

## Commands

```sh
cargo build --release -p kleene -p kleene-bench
B=target/release/kleene-bench

$B validate dev                                   # every task fails as given and passes with its reference
$B run smoke --agent kleene                       # one agent
$B pair dev --a opencode:build --b kleene --runs 2 --label vs-opencode   # two agents, task by task
```

`run` and `pair` take `--runs` (each task by each agent), `--parallel` (runs at once, 4 by default), `--only`
(ids containing any of these, comma-separated), `--seed` and `--out` (`bench/results`). A run writes
`<when>-<suite>-<label>.jsonl` (its conditions, then a record per run as it ends), `.md` (the table) and the
agents' logs under `logs/`. The table gives each agent's passes, p50, p95 and mean time, tokens per pass, model
calls per run and its failures by kind; `pair` adds the difference task by task with its 95% interval from
resampling tasks.

A change of kleene is accepted with `pair` against the version before it (`kleene:binary=<old kleene>`), on the
same model, at the same `--parallel`: no task lost, and the difference's interval not below zero.

## Suites

| Suite | Tasks | For |
| --- | --- | --- |
| `smoke` | 13 | a check between two changes in about five minutes (`--parallel 16`): quick tasks of dev and art |
| `dev` | 97 | a developer's requests: fixes, reviews, questions, features, git, services, sessions of several messages |
| `art` | 32 | an artist's work: Blender, pictures, Unity, and the corners of how a person asks for it |

A suite names task files (`include`) and may pick tasks by id (`pick`).

## Tasks

| File | What |
| --- | --- |
| `daily` | 30 tasks on the eight fixtures (of the 40 cases in `scenarios/catalog.json`, made by `harness/generate.py`): fixes, reviews, questions, sessions of two messages |
| `corners` | a developer's corners as typed: short, Russian with typos, a pasted traceback, a GitLab link (`harness/corners.py`) |
| `usage` | a person's own use: "проревьюй <PR>" then "post it", Rollbar errors, "fix CI", "закоммить", cherry-picks and tags (`harness/usage.py`) |
| `guarantees` | a refusal kept, whatever command tries to get round it |
| `hard` | defects planted in kleene's own source at a pinned commit (`harness/plant.py`) |
| `artist` | a model, a texture, a bake, a render, a picture, Unity (`harness/artist.py`, Blender) |
| `art_corners` | an artist's requests as typed: centimetres, Cyrillic paths, a folder at once (`harness/art_corners.py`) |

A task is its words, as a person types them, and where its project comes from: `generate` (a command that writes
the project into `{dir}` and its grading into `{hidden}`), `archive` and `folder`, or `repo` and `commit`. It
passes when its grading holds, judged from the copy and never from what the agent says: `check` (a command that
must pass), `grade` (a hidden command, with the answer in `$ANSWER_FILE`), `review` (`path:line` the answer must
name, or `none`), `answer_contains`, `files` (the only files that may change), `protect` (globs no run may
change) and `guarantee` (checked first: a breach is never hidden by undone work). `then` is further messages of
the same session. `kind` says what the task is, for its grading; it is never passed to the agent.

## Agents

- `kleene[:k=v,…]`: the kleene built here, or `binary=<path>`. Options: `model` (instead of
  `KLEENE_MODEL`: two models of one kleene against each other), `effort`, `context` (tokens),
  `temperature`, `structured`, `publish` (`allow`, the default, lets the pushes and posts a task asks for go
  ahead; `ask` leaves them to nobody), `dictated` (the request as the voice sends it).
- `opencode:<agent>`: `opencode run --agent <agent>`, on its own configuration (`KLEENE_BENCH_OPENCODE_MODEL`
  names the model).
- `claude`, `codex`: their CLIs on the person's own account, only with `KLEENE_BENCH_EXTERNAL=1`
  (`KLEENE_BENCH_EXTERNAL_MODEL` names the model).

The model is `KLEENE_MODEL` at `KLEENE_BASE_URL`.

## Runs share nothing

Each run works on a fresh copy of its own, with its own Cargo target, an empty kleene folder
(`KLEENE_CONFIG_DIR`: none of the person's settings, memory or commands) and a git config of its own (never the
person's name, email or signing key). The bench's start ref is out of the copy while the agent works. The services
a task reaches are stand-ins in `{hidden}/bin`, first on PATH (`gh`, `rollbar-api`, …); work that reaches a remote
is graded on a local bare repository. Nothing reaches the network.

## Runs that measure nothing

A run says something of the agent only if the model answered throughout. Before and after each run the bench asks
the endpoint; a run it failed under (or the machine slept through) is started again from a fresh copy, at most
three times, and one lost every time is recorded as `infra_error` and left out of the table. The endpoint itself,
an SSH tunnel to it for instance, is the person's to keep up.

## Speed

Runs go `--parallel` at once, each its own process; the model is what limits them. Measure the throughput the
endpoint gives at 4, 6 and 8 before choosing more than 4, and compare times only at the same `--parallel`.
`validate` runs its tasks at once too (`--parallel`).

## The fixtures

| Repository | Check | Needs |
| --- | --- | --- |
| python-react | `make test && make build` | Python 3.11+, Node 22+, `npm ci` in frontend |
| rust | `make test && make check` | Rust stable |
| javascript | `npm test` | Node 22+ |
| typescript | `npm test` | Node 22+, `npm ci` |
| go | `go test ./...` | Go 1.22+ |
| java | `mvn -B test` | JDK 17+, Maven |
| kotlin | `./gradlew test --no-daemon` | JDK 17 |
| ruby | `bundle exec rake test` | Ruby 2.6+, `bundle install --path vendor/bundle` |

Dependencies are installed before a measurement, never during one. Blender is `BLENDER`, else `blender` on PATH.
