# Developer workflow benchmarks

Two runnable baseline repositories. Scenarios copy a baseline into an isolated Git repository and introduce a specific defect or requested change. Baselines themselves must pass their tests.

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
│   └── rust/
│       ├── crates/domain/{src,tests}/
│       ├── crates/storage/{src,tests,migrations}/
│       ├── crates/api/{src,tests}/
│       ├── Cargo.toml
│       ├── Cargo.lock
│       └── Makefile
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

`catalog.json` is the source of truth. The initial 18 cases cover targeted fixes, existing-code reviews, dirty-diff reviews, investigation without edits, self-review, repository onboarding, MCP log pagination, scoped Git commits, translations and an API addition. These are a starting coverage set, not proof that every developer workflow works.

- `smoke`: four mutation tasks across both repositories.
- `daily`: all 18 cases.
- `regression`: review and MCP cases.

```sh
python3 bench/harness/suites.py --check
RUSTC_WRAPPER= cargo build --locked -p kleene-bench -p kleene
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false target/debug/kleene-bench validate daily
target/debug/kleene-bench run smoke --agent kleene-process:binary=target/debug/kleene --runs 1 --parallel 1 --seed 42
```

Use an absolute binary path if launching from another directory. The local model must already be running. Validate checks fixture preparation and mutation/reference grading; it does not run an agent or prove workflow quality. Review validation checks source locations. Read-only cases also protect source files during execution. Translation and API-change graders inspect behavior independently of visible tests. Git grading inspects the resulting commit. Log grading currently checks answer content; it does not independently certify every tool call.

Generated Python/React copies link to the installed, ignored frontend dependencies. No installation happens during a measured agent run. Install dependencies before validation. Rust dependencies should likewise be fetched before timing runs. Results from earlier removed suites are historical and are not current acceptance evidence.
