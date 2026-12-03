# Development and review

This repository uses Gitflow. `main` is the released baseline and `develop` is
the integration branch. Work in isolated worktrees on `codex/feature/<topic>`.
Use `codex/release/<version>` for release stabilization and
`codex/hotfix/<issue>` for fixes branched from main. Merge release/hotfix changes
back into both main and develop with reviewed, non-fast-forward merges.

## Required sequence

1. Maintain goals and acceptance tests in `docs/01-goals-and-tests.md`.
2. Specify behavior, state, failure paths and architecture in the detailed plan.
3. Review official product/API references and reconcile every inconsistency.
4. Implement in feature worktrees, review changes and test actual behavior.
5. Compare every requirement against evidence, in steps 1–3 order. Planning
   defects return to steps 1–3; implementation defects return to step 4.

Compilation, mocked tests, live database tests, native platform execution, and
interactive UI checks are separate evidence. Never describe a skipped check as
passing. Do not automatically replay SQL on reconnect. Do not log credentials,
query contents, or result data. No scheduled maintenance workflow is configured.

Before integration run format, unit tests, clippy, applicable actual JDBC tests
and the target-specific package checks. Review the diff for secrets, private
local configuration, generated databases and unlicensed third-party binaries.
