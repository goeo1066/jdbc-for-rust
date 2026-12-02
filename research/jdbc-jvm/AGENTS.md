# Rust subproject

This subtree implements the user's Rust library request with Java 17 semantics.
The parent Go/Java 21 directions do not determine this subtree's language or target.
Preserve the parent Go PoC; keep this crate independently buildable.

Implement only behavior demonstrated by JDBC drivers or focused Java fixtures.
Do not claim JDBC support from successful structural inspection. Keep unsupported
behavior explicit and update the local compatibility/status documents with evidence.
Use `cargo test` and `cargo clippy --all-targets -- -D warnings` for relevant changes.
Fixture generation uses `javac --release 17`; checked-in fixtures allow tests without Java.

For exposed JDBC method families, use the callable Java 17 overload with the most
parameters as the single Rust signature. Resolve equal-arity alternatives with
explicit selectors or document the supported minimum choice. Do not add short-form
overloads. Exclude inherited Statement calls forbidden on PreparedStatement.
