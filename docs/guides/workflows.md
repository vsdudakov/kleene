---
title: Workflows
description: Kleene runs state machines: workflows that are files of yours, chosen for each request by the model.
---

# Workflows

A workflow is a state machine written in TOML: its states are steps of the model (with the tools that step may
use) and of the harness (gathering context, running the check, looking a change over), and its rules say which
state follows which. Kleene runs the workflows in your settings; above them is one thing only, a chooser: the
model reads the request and the descriptions of the workflows there are, and names one.

| Automatic choice | Purpose |
| --- | --- |
| `chat` | Answer or clarify from conversation; no tools in automatic mode |
| `review` | Review a local diff, GitHub PR, or described existing behavior |
| `spike` | Investigate a bug or explain code using evidence and private experiments |
| `fix` | Reproduce, repair, verify, self-review, and repair remaining findings |
| `implement` | Plan, implement with agents when useful, verify, and self-review |
| `git` | Perform the requested Git operation with the project's own `git` |
| `service` | Query or operate other configured MCP services |
| `model3d` | Build a 3D model in Blender by sizes, reference pictures or photographs |
| `texture` | Make a texture: generated, seamless, with a normal map, packed into an atlas |
| `picture` | Work on a picture: remove an object, cut the background away, upscale |
| `optimize` | Make a 3D model lighter for an engine, keeping its size, outline and UVs |
| `bake` | Bake maps for a model (normals, colour, occlusion, roughness, metalness), or bake again |
| `render` | Render a model or scene: stills, light, a turnaround or a fly-through video |
| `unity` | Work in a Unity project: assets, materials, prefabs, scenes, editor scripts |
| `plain` | No workflow fits: Claude Code or Codex does the request on its own, as it was asked |

## The workflows are files of yours

The workflows this program carries are in it. `kleene flows reset` writes them out to
`~/.config/kleene/flows/`, by category, for you to change (kleene itself never writes there):

```text
~/.config/kleene/flows/
  general/    chat.toml  explore.toml  plain.toml
  developer/  fix.toml  implement.toml  review.toml  spike.toml  self-review.toml
  artist/     model3d.toml  texture.toml  picture.toml  optimize.toml  bake.toml  render.toml  unity.toml
  services/   git.toml  service.toml
  prompts/    the prompts the workflows name
```

- **Change one**: edit its file: it is yours, whatever version of kleene runs it. A file you have not changed
  is not: each kleene runs its own text of it, so kleene of two versions running side by side never change
  each other's workflows.
- **Remove one**: delete its file. It is no longer chosen or run, and it does not come back.
- **Add one**: put a `.toml` in a category folder (a new folder is a new category). With a `description`
  line it is chosen for requests like any other; without one it is run by name (`/run <name> <task>`).
- **For one project**: `<project>/.kleene/flows/`, read first.

`description` says when the workflow is chosen, in the words the chooser reads; `intent` (`read`, `change`
or `operation`) says what its work always is. `kleene flows` lists what there is; `kleene flows reset`
writes every template out again as this kleene has it.

## No workflow fits: plain

A request no workflow is for goes to `plain`: `claude -p` or `codex exec` run in the project with their own
instructions and tools, the request given as it was asked, nothing of kleene between them and the task (no
prompt, no tool, no gate; changes and commands in the project go ahead unless kleene was started with
`--ask`, when the agent only reads). `/plain <request>` and `kleene run --flow plain` ask for it by name.
With a model of an endpoint (`KLEENE_MODEL` that is not `claude` or `codex`) the request is sent to that model
through its API as it was asked: what was said before and the request, no prompt of kleene's and no tool.
Remove `general/plain.toml` and such a request is answered as `chat` again.

The same names are terminal commands (`/review`, `/spike`, `/fix`, `/implement`,
`/plain`, `/git`, `/service`, `/model3d`, `/texture`, `/picture`, `/optimize`, `/bake`, `/render`, `/unity`) and headless
subcommands (the artist's seven through `kleene run --flow <name>`). `/review <description>` reviews
existing logic even with no diff; `/review --base main` selects changes.
A request that also asks for a pull request's review to be posted ("review <link> and post a comment") ends
with the report posted as one comment (`gh pr comment`); it is a publication, so kleene asks first (in every mode;
`Shell(gh pr comment:*)` as a rule stops the question), and a review that could not be posted ends `stuck`.
"Post it" after a review posts the report already given. A review reads
the instruction files (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`, `.cursorrules`, `.github/copilot-instructions.md`)
that speak for the changed files; for a pull request named by its link, those of its own repository. In any
workflow, a folder's instruction file is given to the model the first time it opens a file in that folder, and
`@path` imports in instruction files are read, as in Claude Code.
`kleene mcp` serves Kleene's own tools; it does not run an MCP client request.
The internal `self-review` stage is used by development tasks. Old workflow
aliases and local commit/recovery entrypoints have been removed.

```mermaid
flowchart LR
    Input[User request] --> Auto{Automatic?}
    Auto -->|yes| Classifier[Model selects flow]
    Auto -->|explicit command| Flow[Workflow engine]
    Classifier --> Validate[Validate selection]
    Validate --> Flow
    Flow --> Model[Model proposes answer or action]
    Model --> Gate[Permissions and validation]
    Gate --> Tools[Tools and checks]
    Tools --> Flow
    Flow --> Result[Done, incomplete, failed, or interrupted]
```

## What is not in the files

Some files only say when they are chosen (`builtin = true`): `explore` (a question the repository answers),
`git`, `plain`, and `aside` (speech the [voice](voice.md#whose-speech-it-is) heard that asks for nothing:
ignored). The workflow a request is read as is advice to the general agent, which does the work (ADR 0012); a
workflow named with `--flow` runs itself, and the agent carries it on if it stops for kleene's own reason.
`fix` and `implement` run their files inside kleene's own checks (the reproduction, the review of a finished
change).
