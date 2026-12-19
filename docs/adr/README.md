# Architecture decisions

An ADR records one decision, why it was made, and what follows from it. The
[architecture guide](../architecture.md) describes how the mechanisms work now;
these records explain the choices behind them.

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-quality-is-measured-on-isolated-inputs.md) | Quality is measured on isolated inputs | accepted |
| [0002](0002-the-browser-is-built-in-and-deferred.md) | The browser is built in and deferred | accepted |
| [0003](0003-no-workflows-the-agent-alone.md) | No workflows: the agent alone, and the artist's tools as an MCP server | accepted |
| [0004](0004-a-small-bench.md) | A small bench: run, pair, validate | accepted |
| [0005](0005-skills-agents-and-flows-of-ones-own.md) | Skills, agents and flows are the person's or the project's own files, on the one agent core | accepted |
| [0006](0006-the-model-is-chosen-by-the-request.md) | With `auto`, the model is chosen by the request, one for a turn | accepted |
| [0007](0007-permission-modes-as-in-claude-code.md) | The permission modes are Claude Code's, and auto goes by rules | accepted |
| [0008](0008-speech-is-recognized-in-kleene-itself.md) | Speech is recognized in kleene itself, or by macOS | accepted |
| [0009](0009-kleene-and-its-extension-prove-themselves.md) | kleene and its extension prove themselves to each other with a secret | accepted |
| [0010](0010-the-browsers-own-input-console-and-requests.md) | In Chrome kleene acts with the browser's own input, and reads the console and the requests | accepted |
| [0011](0011-kleene-sees-and-works-in-the-open-blender.md) | kleene sees and works in the Blender a person has open | accepted |

## Maintaining these records

Use `NNNN-short-name.md`, the next unused number, and the [template](template.md).
Keep `Status` and `Date` at the top, then `Context`, `Decision`, and `Consequences`,
as in Underdy's ADRs. Dates are ISO dates. A retrospective record says so.

Read the relevant ADR before changing a mechanism. Update it in the same commit
as the code and its tests. A clarification or compatible extension is a dated
addendum. A replacement gets a new record; mark the old one
`Status: superseded by NNNN` and link both records. A record nothing in use rests on any more is removed, and the
numbers after it are not changed. A record states what holds now: how it came to be is in Git history.
Keep this index current.

Use `proposed` while a design still has unresolved details or is not implemented,
`accepted` for the implemented decision, `rejected` for a proposal deliberately
not adopted, and `superseded by NNNN` for a replaced decision. State remaining
limitations explicitly. A proposal or a green scripted test is not evidence of
working model behavior.

Keep operational instructions in the README and contributing guide, detailed
reference in the architecture guide, and private source and measurements in
`.kleene/`. Link relevant implementation and tests from each ADR.
