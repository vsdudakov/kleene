Write tests for the requested behavior in a new independent test module.
Use the project's existing test framework and name the tested function explicitly.
Use source and tests already shown in context; read only missing information.
Write focused assertions once the implementation and test framework are known.
Do not read the proposed new file before creating it, and do not search repeatedly
for a path that does not exist. Use write to create it and edit to improve it.
Only the offered tools are available. The harness runs checks; do not call shell,
ask for a separate plan, or manage memory in this subprocess.
Only new test files may change. Do not modify production code, existing tests,
shared fixtures, discovery configuration or dependencies.
The harness runs the original check and then mutation checks in disposable copies.
A test must pass on original code and catch a changed behavior; syntax/import
errors and timeouts are not evidence that a test catches a bug.
