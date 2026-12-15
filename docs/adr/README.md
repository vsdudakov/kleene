# Architecture decisions

An ADR records one decision, why it was made, and what follows from it. The
[architecture guide](../architecture.md) describes how the mechanisms work now;
these records explain the choices behind them.

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-the-engine-owns-workflow-execution.md) | The engine owns workflow execution | superseded by 0014 |
| [0002](0002-the-model-selects-the-workflow.md) | The model selects the workflow | superseded by 0014 |
| [0003](0003-reasoning-effort-belongs-to-the-stage.md) | Reasoning effort belongs to the stage | superseded by 0014 |
| [0004](0004-review-drafts-are-not-final-reports.md) | Review drafts are not final reports | superseded by 0014 |
| [0005](0005-workflows-share-dependency-planning.md) | Workflows share dependency planning | superseded by 0014 |
| [0006](0006-quality-is-measured-on-isolated-inputs.md) | Quality is measured on isolated inputs | accepted |
| [0007](0007-development-workflows-and-mcp-operations.md) | Development workflows and MCP operations | superseded by 0014 |
| [0008](0008-a-review-posts-its-report-when-asked.md) | A review posts its report when asked, and reads the reviewed repository's instructions | superseded by 0014 |
| [0009](0009-the-browser-is-an-mcp-server-the-extension-connects-to.md) | The browser is an MCP server the extension connects to | superseded by 0011 |
| [0010](0010-the-general-agent-is-the-base-and-a-workflow-is-its-helper.md) | The general agent is the base, and a workflow is its helper that cannot stop the work | superseded by 0014 |
| [0011](0011-the-browser-is-built-in-and-deferred.md) | The browser is built in and deferred | accepted |
| [0012](0012-one-agent-path-and-helpers-that-cannot-hurt.md) | One agent path for every request, and helpers whose absence costs nothing (partly supersedes 0010) | superseded by 0014 |
| [0013](0013-a-simple-agent-core-and-workflows-apart.md) | A simple agent core, and the workflows apart | superseded by 0014 |
| [0014](0014-no-workflows-the-agent-alone.md) | No workflows: the agent alone, and the artist's tools as an MCP server | accepted |
| [0015](0015-a-small-bench.md) | A small bench: run, pair, validate (partly supersedes 0012) | accepted |
| [0016](0016-skills-agents-and-flows-of-ones-own.md) | Skills, agents and flows are the person's or the project's own files, on the one agent core | accepted |
| [0017](0017-the-model-is-chosen-by-the-request.md) | With `auto`, the model is chosen by the request, one for a turn | accepted |
| [0018](0018-permission-modes-as-in-claude-code.md) | The permission modes are Claude Code's, and auto goes by rules | accepted |
| [0019](0019-speech-is-recognized-in-kleene-itself.md) | Speech is recognized in kleene itself, or by macOS | accepted |

## Maintaining these records

Use `NNNN-short-name.md`, the next unused number, and the [template](template.md).
Keep `Status` and `Date` at the top, then `Context`, `Decision`, and `Consequences`,
as in Underdy's ADRs. Dates are ISO dates. A retrospective record says so.

Read the relevant ADR before changing a mechanism. Update it in the same commit
as the code and its tests. A clarification or compatible extension is a dated
addendum. A replacement gets a new record; mark the old one
`Status: superseded by NNNN` and link both records. Keep this index current.

Use `proposed` while a design still has unresolved details or is not implemented,
`accepted` for the implemented decision, `rejected` for a proposal deliberately
not adopted, and `superseded by NNNN` for a replaced decision. State remaining
limitations explicitly. A proposal or a green scripted test is not evidence of
working model behavior.

Keep operational instructions in the README and contributing guide, detailed
reference in the architecture guide, and private source and measurements in
`.kleene/`. Link relevant implementation and tests from each ADR.
