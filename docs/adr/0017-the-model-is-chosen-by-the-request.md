# 0017: With `auto`, the model is chosen by the request, one for a turn

Status: accepted
Date: 2026-12-15

## Context

`claude` and `codex` ran every request on the agent's default model, the dear one, though most requests (a question,
a small fix, a commit) need less. The person asked for the model to be chosen as the effort is, for speed and for
tokens. Claude Code and Codex run a turn in one process: its model and its effort are fixed when it starts (asked to
change the effort within a turn, Claude Code says yes and goes on as before).

## Decision

- `claude` and `codex` alone are `claude:auto` and `codex:auto`
  ([`model/auto.rs`](../../crates/kleene-core/src/model/auto.rs)). `claude:default`, `claude:opus`, `codex:<model>`
  name one, and nothing is chosen.
- Before a turn a light model (Haiku; `gpt-6.2-sol`) answers one question: is the request small, usual, hard or
  hardest. The answer is the turn's model and its effort, unless the person set the effort. Claude's four
  models are a level each; with Codex, Sol is small and usual, Astra hard and hardest.
- A model that refuses before its first word (a limit used up) is passed over for the next, and rested for ten
  minutes.
- A model that fails at the work gives way to the next stronger one, in the next turn (a turn keeps its model). The
  sign is read from the turn's calls, no model is asked ([`trouble.rs`](../../crates/kleene-core/src/trouble.rs)):
  one check failed three times with an edit before each run and did not pass since, or the model made one call on and
  on after it was told that it is not run. A test red before the fix, a search with no match and a comparison do not
  count. Requests of that work's level or above in the same conversation then start above the model that failed last,
  until a turn changes something or passes a check and leaves nothing failing; a smaller request keeps its own model.
  The person is told which model takes over and why. Not measured on the bench yet.
- Codex is given kleene's tools only: its own shell, web search and other tools, and what its prompt says of them,
  are off: that shell stands in an empty folder, and a model that used it said there was no project. Codex waits for
  kleene's tools to be listed before its first request.

## Consequences

Measured on `smoke`, 13 tasks, one run, `--parallel 4`, seed 7, each pair in one session, at API prices. Claude
ran twice:

| | passed | p50 | tokens a task | cost a task |
| --- | --- | --- | --- | --- |
| `claude:default` | 13/13, 13/13 | 15 s, 14 s | 44K, 38K | 12.0¢, 10.5¢ |
| `claude:auto` | 13/13, 13/13 | 10 s, 10 s | 22K, 20K | 2.0¢, 1.6¢ |
| `codex:default` | 13/13 | 30 s | 63K | 8.7¢ |
| `codex:auto` | 12/13 | 25 s | 76K | 1.5¢ |

- Codex's own tools off: 88K to 60K tokens a task, 11.1¢ to 8.3¢, all 13 passed on both sides.
- `codex:auto` is cheaper, not smaller: Codex sends its own prompt with every step, the judge's included (about 15K
  tokens; Claude 1.2K), and its smaller models take nearly as many steps.
- These `codex:auto` figures are with Luna (`gpt-6-luna`) for small requests. With Sol for them, two runs a
  side in one pair: 26/26 against Luna's 26/26, p50 32 s against 24 s, 83K tokens against 71K, 3.2¢ a task against 1.7¢.
  So `codex:auto` saves money against `codex:default`, about 60%, and no time.
- Luna is left out. Asked where a sum is computed (`corners-where-total`) it says "I'll look", or that it has no
  tools, and ends its turn with no tool called: at `low` 16/24, 17/24 and 21/24 passed in three runs, and at `medium`
  it failed too after a first 24/24. A line telling it that the project is there, waiting for the tools, and the
  tools' exact names in its instructions (9/24) did not cure it. Sol at `low` passed 24 of 24. As a judge, Luna took
  hard requests for small ones.
- Codex shows a server's tools to its models only through a search of its own, which costs a step. Naming them in the
  instructions gave Sol 70K tokens a task for 74K, and no fewer steps: not kept.
- `smoke` is small and easy. The `dev` suite is not run yet: whether hard work is judged hard enough is open.
