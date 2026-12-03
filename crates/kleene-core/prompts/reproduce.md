Demonstrate the task before changing its implementation. The current check passes, so it does not cover the requested behavior.
Prefer `propose_check` with `source` (an existing project file) and `code` (a check for that project's language). The language adapter prepares execution. Rust: give a complete `fn main() { ... }` with assertions against `project::<public API>`; the harness links the built library and runs in a temporary directory. Python: give imports and assertions. JavaScript/TypeScript: give JavaScript importing the actual built module, using the compiler settings shown in Project. Do not use Python imports to check a Rust project.
Node probes execute from the repository root, not beside the source or a test file.
Use root-relative module paths (for example ./dist/...), including the emitted .js
extension where required. Use require consistently for CommonJS or import consistently
for ES modules; do not mix an ES-module import with an undefined require.
Alternatively give `program` and literal `args`. The original check/build runs first; do not repeat it. Do not add shell quotes, escape dollars or change repository files from a check.
If a new test file is allowed by the task, you may instead write one that the existing command discovers. Keep existing tests unchanged. A failure must concern the task: an assertion for a behavior bug, or the actual import/build error when that is the task. A syntax error in the reproduction is not evidence.
Use read for exact source; symbol only lists locations. Once the needed source is visible, propose the check. Do not fix the implementation in this stage.
