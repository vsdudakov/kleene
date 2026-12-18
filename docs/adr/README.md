# Architecture decisions

An ADR records one decision, why it was made, and what follows from it. The
[architecture guide](../architecture.md) describes how the mechanisms work now;
these records explain the choices behind them.

| ADR | Decision | Status |
| --- | --- | --- |
| [0006](0006-quality-is-measured-on-isolated-inputs.md) | Quality is measured on isolated inputs | accepted |
| [0011](0011-the-browser-is-built-in-and-deferred.md) | The browser is built in and deferred | accepted |
| [0014](0014-no-workflows-the-agent-alone.md) | No workflows: the agent alone, and the artist's tools as an MCP server | accepted |
| [0015](0015-a-small-bench.md) | A small bench: run, pair, validate | accepted |
| [0016](0016-skills-agents-and-flows-of-ones-own.md) | Skills, agents and flows are the person's or the project's own files, on the one agent core | accepted |
| [0017](0017-the-model-is-chosen-by-the-request.md) | With `auto`, the model is chosen by the request, one for a turn | accepted |
| [0018](0018-permission-modes-as-in-claude-code.md) | The permission modes are Claude Code's, and auto goes by rules | accepted |
| [0019](0019-speech-is-recognized-in-kleene-itself.md) | Speech is recognized in kleene itself, or by macOS | accepted |
| [0020](0020-kleene-and-its-extension-prove-themselves.md) | kleene and its extension prove themselves to each other with a secret | accepted |
| [0021](0021-the-browsers-own-input-console-and-requests.md) | In Chrome kleene acts with the browser's own input, and reads the console and the requests | accepted |
| [0022](0022-kleene-sees-and-works-in-the-open-blender.md) | kleene sees and works in the Blender a person has open | accepted |

The records these replaced (0001–0005, 0007–0010, 0012, 0013: the workflow engine, and the browser as a server
started with every session) are not kept here; Git history has them.

## Maintaining these records

Use `NNNN-short-name.md`, the next unused number, and the [template](template.md).
Keep `Status` and `Date` at the top, then `Context`, `Decision`, and `Consequences`,
as in Underdy's ADRs. Dates are ISO dates. A retrospective record says so.

Read the relevant ADR before changing a mechanism. Update it in the same commit
as the code and its tests. A clarification or compatible extension is a dated
addendum. A replacement gets a new record; mark the old one
`Status: superseded by NNNN` and link both records. A record nothing in use rests on any more is removed, and
the index says which were. Keep this index current.

Use `proposed` while a design still has unresolved details or is not implemented,
`accepted` for the implemented decision, `rejected` for a proposal deliberately
not adopted, and `superseded by NNNN` for a replaced decision. State remaining
limitations explicitly. A proposal or a green scripted test is not evidence of
working model behavior.

Keep operational instructions in the README and contributing guide, detailed
reference in the architecture guide, and private source and measurements in
`.kleene/`. Link relevant implementation and tests from each ADR.
