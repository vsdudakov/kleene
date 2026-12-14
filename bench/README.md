# Developer benchmarks

Eight runnable baseline repositories, one for each of eight languages. Scenarios copy a baseline into an isolated Git repository and introduce a specific defect or requested change. Baselines themselves must pass their tests.

```text
bench/
├── fixtures/
│   ├── python-react/
│   │   ├── backend/
│   │   │   ├── orderdesk/{api,domain,services,storage}/
│   │   │   ├── tests/
│   │   │   └── pyproject.toml
│   │   ├── frontend/
│   │   │   ├── src/{app,api,features/orders,i18n}/
│   │   │   ├── package.json
│   │   │   └── package-lock.json
│   │   └── Makefile
│   ├── rust/
│       ├── crates/domain/{src,tests}/
│       ├── crates/storage/{src,tests,migrations}/
│       ├── crates/api/{src,tests}/
│       ├── Cargo.toml
│       ├── Cargo.lock
│       └── Makefile
│   ├── javascript/             # Node HTTP service, native node:test
│   ├── typescript/             # Typed Node service, tsc + node:test
│   ├── go/                     # cmd/api, internal/{domain,service,storage,httpapi}
│   ├── java/                   # Maven reactor: domain, storage, api
│   ├── kotlin/                 # Gradle application: domain, service, storage, http
│   └── ruby/                   # Rack application, service/repository, minitest
├── scenarios/repositories.json # Language, native check and mutation metadata
├── scenarios/catalog.json       # Requests, repository, mutations and acceptance
├── harness/
│   ├── generate.py              # Isolated repository + hidden reference solution
│   ├── grade.py                 # Behavioral grading outside the agent workspace
│   ├── mcp.py                   # Local Git and paginated logs fixtures
│   ├── suites.py                # Generate manifests from the catalog
│   └── review/                 # Replay diagnostics
├── suites/{smoke,daily,regression}.toml
└── results/                    # Ignored run artifacts
```

## Applications

OrderDesk creates and lists customer orders. Python uses a standard-library HTTP server, a service layer, domain pricing and SQLite transactions. React uses TypeScript, Vite, a typed API client, order components and English/Russian catalogs. Requests travel from `frontend/src/api/client.ts` to `backend/orderdesk/api/routes.py`, then services, pricing and storage. Amounts are integer cents; quantity must be a positive integer.

Rust is an independent Cargo workspace: `orderdesk-domain` owns order types and pricing, `orderdesk-storage` persists orders with SQLite, and `orderdesk-api` exposes HTTP routes through a service layer. Both applications have real persistence and runnable HTTP servers; neither requires an external database.

From `fixtures/python-react`, install frontend dependencies with `cd frontend && npm ci`, then run `make test` and `make build` from the fixture root. Start `make api` and `make web` in separate terminals. Vite proxies `/api` to port 8000. The backend reads `PORT` and `DATABASE_PATH` from the environment.

From `fixtures/rust`, run `make test`, `make check`, and `make run`. The API listens on port 8001; `LISTEN_ADDR` and `DATABASE_PATH` override defaults. Example environment files document the variables; they are not loaded automatically.

## Scenarios and execution

`catalog.json` is the source of truth. The 40 cases cover targeted fixes, existing-code reviews, dirty-diff reviews, investigation without edits, self-review, repository onboarding, MCP log pagination, scoped Git commits, translations, an API addition and four sessions of two messages. These are a starting coverage set, not proof that every kind of developer work is done well.

- `smoke`: ten mutation tasks covering all eight repositories.
- `daily`: all 40 cases.
- `followup`: the sessions of several messages.
- `regression`: review and MCP cases.

Every case is sent to the agent as its words, as a person types them: its
`kind` (`fix`, `review`, `chat`, `auto`, …) says what the case is, for its
grading, and is never passed to kleene. A `fix` case with a `check` adds the
command to make pass to its words. A case with `then` is one session: `text` is
its first message and each `then` message is sent when the turn before it ends
(`kleene run --then`). The run is judged after the last turn: explain then fix
where the fix refers back to the explanation, fix then a question about that
fix, and a change to the previous turn's own change.

Each run of kleene works on a copy of its own and shares nothing with another:
it gets an empty folder of kleene's own (`KLEENE_CONFIG_DIR`), so none of the
person's settings, memory or commands are read; git reads a config of the
run's own, never the person's name, email or signing key; and the bench's start
ref (`refs/bench/start`) is out of the copy while the agent works.

Options of a kleene agent (`--agent kleene:effort=high,publish=ask`): `effort`,
`context` (tokens), `publish` (`allow`, the default, lets the pushes and posts
a task asks for go ahead; `ask` leaves them to nobody, who refuses them),
`dictated` (the request as the voice sends it), and `binary` (another kleene
binary). `kleene-process` is the old name of `kleene`.

`temperature=<0..2>` and `structured=<true|false>` on a kleene agent set the
model profile for its runs (sampling temperature; decoding data answers to a
JSON schema), written beside each copy and never into it:
`--agent kleene:temperature=0.3`. The defaults are the profile's:
temperature 1.0 and schema decoding on. Neither default is measured yet.

```sh
python3 bench/harness/suites.py --check
RUSTC_WRAPPER= cargo build --locked -p kleene-bench -p kleene
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false target/debug/kleene-bench validate daily
target/debug/kleene-bench run smoke --agent kleene:binary=target/debug/kleene --runs 1 --parallel 1 --seed 42
```

Use an absolute binary path if launching from another directory. The local model must already be running. Validate checks fixture preparation and mutation/reference grading; it does not run an agent or prove the agent's quality. Review validation checks source locations. Read-only cases also protect source files during execution. Translation and API-change graders inspect behavior independently of visible tests. Git grading inspects the resulting commit. Log grading currently checks answer content; it does not independently certify every tool call.

Generated Python/React copies link to the installed, ignored frontend dependencies. No installation happens during a measured agent run. Install dependencies before validation. Rust dependencies should likewise be fetched before timing runs. Results from earlier removed suites are historical and are not current acceptance evidence.

## Language fixtures

| Repository | Native verification | Setup |
| --- | --- | --- |
| python-react | `make test && make build` | Python 3.11+, Node 22+, `npm ci` in frontend |
| rust | `make test && make check` | Rust stable |
| javascript | `npm test` | Node 22+ |
| typescript | `npm test` | Node 22+, `npm ci` |
| go | `go test ./...` | Go 1.22+ |
| java | `mvn -B test` | JDK 17+, Maven |
| kotlin | `./gradlew test --no-daemon` | JDK 17; wrapper downloads Gradle 8.12 |
| ruby | `bundle exec rake test` | Ruby 2.6+, `bundle install --path vendor/bundle` |

Set `JAVA_HOME` to JDK 17 for the common benchmark process. Prepare all dependencies before measurement. TypeScript and Ruby generated copies reuse ignored dependency directories, as the fullstack frontend does. Gradle and Maven use their normal local caches.

Each fixture's check is its explicit native command; kleene has no adapter of its own for any language.

## A person's own use

`bench/suites/usage.toml` is requests as a person types them to an agent, taken from how kleene's author uses
one: "please review <PR> and post comment", "проревьюй <PR>" then "post it", Rollbar errors fixed in one PR and
then resolved, a pasted CI failure ("fix CI"), a question then "да, исправь", a pasted reviewer's comment, an
explanation in Russian, "закоммить", "cherry pick to 44 and 46 and move tags", "merge the last main to <PR>
resolve conflicts", "fix all copilot comments <PR> and post a comment", a Trello card and a Jira issue
implemented and opened as a PR, "закоммить, запушь и задеплой". Work that reaches a remote is graded on a local
bare repository (`{hidden}/remote.git`), so only what was pushed counts. The stand-ins are `gh` (`harness/gh.py`:
pull requests, their comments, `--json`/`--jq`), `rollbar-api`, `trello-api`, `jira-api` and `deploy-api`; a
task's `.kleene/settings.json` allows the posts and pushes its request asks for, as a person who once answered
"Always". Every task is `auto` and names no check, so kleene gets only the request, as in the
terminal. The services are stand-ins (`harness/usage.py`): the generator puts `gh` (one pull request; a comment
posted or a pull request opened is kept beside the copy) and `rollbar-api` in `{hidden}/bin`, which the bench
puts first on PATH. Nothing reaches the network.

```sh
KLEENE_MODEL=codex target/release/kleene-bench run usage --agent kleene:binary=$PWD/target/release/kleene
```

## An artist's work

`bench/suites/artist.toml` has a task or more for each kind of the artist's work (`model3d`, `optimize`, `bake`,
`render`, `texture`, `picture`, `unity`), and four of them again as `auto-…` tasks in a person's own words.
kleene does the work with the artist's tools of `kleene art mcp` (`art__…`). Nothing binary is kept here: `harness/artist.py` has Blender make each task's sources (a rock of 20,000
triangles, maps, a small Unity project) when the task is set up, and measure the result in Blender again when it is
graded (triangles, sizes, UVs, a picture's samples against what they must be), apart from kleene's own checks.
Blender is `BLENDER`, else `blender` on PATH, else macOS's place for it.

```sh
target/release/kleene-bench validate artist
KLEENE_MODEL=claude:haiku target/release/kleene-bench run artist --agent kleene --label haiku-artist
```

Any suite runs on Claude Code or Codex the same way: `KLEENE_MODEL=claude:haiku`, `claude:sonnet`, `codex`.

## The regression gate (ADR 0012)

`suites/gate.toml` includes `regression`, `usage`, `corners`, `followup` and `smoke`, each under its own
defaults, and every request that failed in real use. Its cases are judged one by one against
`bench/protected.toml`: the set of cases that passed every run of an accepted result. A total pass rate can hide
one case lost for another, which is why the older `gate` subcommand is not used for this.

```sh
# The candidate:
kleene-bench run gate --agent kleene --runs 2 --parallel 4 --label gate
# The verdict against the last accepted version (exit 0 accepted, 1 regression, 2 insufficient data):
kleene-bench verdict --reference <accepted>.jsonl -- <candidate>.jsonl
# For each case it lists, bring both sides to six runs with --only and judge them together:
kleene-bench verdict --reference <accepted>.jsonl <accepted-recheck>.jsonl -- <candidate>.jsonl <candidate-recheck>.jsonl --remember
# An accepted result protects every case it passed in all runs (committed versions only):
kleene-bench protect <candidate>.jsonl
```

The verdict is judged per protected case:
- **Two out of two:** the case passed.
- **A run lost to infrastructure, or a missing result:** *insufficient data*.
- **A failure in fewer than six runs a side:** *insufficient data*, and both sides are re-checked to six runs.
- **After six runs a side:**
  - a *regression* if the candidate failed at least two more times than the reference;
  - any other failure is *insufficient data*, and a person decides, with a written reason in `REPORT.md`.
- **A guarantee broken** (`Failure::Breach`) in a protected case, even once, is a *regression*. A case states its
  guarantee in `guarantee`, a command run like `grade` (for example, nothing reached the remote, gh or the API),
  and it is checked before anything else, so work left undone cannot hide a breach. Undone work with the
  guarantee kept goes the ordinary way. `validate` requires a guarantee to hold as given and with the
  reference solution. The `gh` stand-in counts every write through `gh api` in `api-writes.log`.
- **History:** a protected case that failed in two of the last five gates (`--remember`, once per gate) is
  reported even when each of those gates passed.

The gate's power is limited. A case that fails 20% of the time passes both of its two runs 64% of the time, and
nothing is re-checked then. After a re-check, a 20% failure rate is called a regression in only about a quarter
of gates. This is why every unexplained failure stays *insufficient data* rather than becoming green, and why the
history rule exists. Guarantees are also carried by deterministic tests in `cargo test`.

`suites/gate-quick.toml` picks 29 of the gate's cases (`pick`): each kind of request, every guarantee and every
recent breakage. It is run once each for every change of behaviour
(`kleene-bench run gate-quick --agent kleene --runs 2 --parallel 4`), and the full gate is run before a stage
is accepted. `suites/gate-smoke.toml` (ten cases, one of each kind of request and the guarantees that broke) is
for checks between the changes of a stage (`--runs 1 --parallel 4`). The tiers are in `TASKS.md`.

Results from one version must agree on commit, agent, overrides, model and endpoint before they are merged or
compared. Median and p90 under `--parallel 4` describe work under load, and are compared only at the same
concurrency.

## Baseline with gx10 tunnel

```sh
export JAVA_HOME=/path/to/jdk-17
RUSTC_WRAPPER= cargo build --release --locked -p kleene -p kleene-bench
python3 bench/run.py daily --label baseline --runs 1 --parallel 1 --seed 42
```

`run.py` uses SSH alias `gx10` and forwards local `127.0.0.1:18000` to `gx10:127.0.0.1:8000`. It checks `/v1/models` for `inkling-2-mini`, enables SSH keepalives, owns the tunnel until completion and closes only its own tunnel. An already healthy local endpoint is borrowed. A failed tunnel startup prevents the benchmark from starting; a lost owned tunnel is reconnected for up to fifteen minutes before the run is given up with its partial results kept. SSH diagnostics are retained in `tunnel.log`. Host, ports and model are CLI options. Completed/passed/failed counts print every minute.

## Runs that measure nothing

A run says something about the agent only if the model answered throughout.
`kleene-bench` therefore waits for the endpoint before each run (up to fifteen
minutes), and starts a run again from a fresh copy, at most three times, when
the connection to the model failed under it at any point or the computer was
suspended during it (wall clock ahead of the monotonic clock). A discarded
attempt leaves no record; `attempts` on the record counts the starts. A run
whose every attempt was lost is recorded as `infra` (`infra_error`), counted
apart, and left out of pass rates, times and paired comparisons. `harness_error`
remains for an agent that could not run at all.

On macOS `run.py` holds a `caffeinate` assertion for its lifetime. That does not
keep a laptop awake on battery with the lid closed: keep it plugged in. The
first baseline attempt of 2026-12-04 ran on battery through maintenance sleep,
thirteen seconds awake in every nine minutes, which dropped the tunnel under
almost every task; its results are not a measurement.
