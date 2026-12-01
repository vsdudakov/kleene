Write tests for the requested behavior in a new independent test module.
Use the project's existing test framework and name the tested function explicitly.
Read its implementation and existing tests, then write focused assertions.
Only new test files may change. Do not modify production code, existing tests,
shared fixtures, discovery configuration or dependencies.
The harness runs the original check and then mutation checks in disposable copies.
A test must pass on original code and catch a changed behavior; syntax/import
errors and timeouts are not evidence that a test catches a bug.
