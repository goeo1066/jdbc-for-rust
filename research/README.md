# Independent Rust JVM research

`jdbc-jvm/` preserves the user's pre-existing Java 17 class/JAR inspection and
limited bytecode interpreter project from `jdbc.jvm/rust` as of 2026-12-03.
The original source directory was not modified. Its own AGENTS.md and technical
status documents remain with the snapshot. The only manifest change is an empty
`[workspace]` to make this copied research crate independently buildable.

This is **not** the production JDBC backend. It does not connect to databases;
its `Driver::connect` intentionally returns UnsupportedFeature. The production
crate uses a separate Java worker with unmodified JDBC JARs. Passing research
fixture tests never counts as production JDBC integration evidence.

```sh
cargo test --manifest-path research/jdbc-jvm/Cargo.toml
cargo clippy --manifest-path research/jdbc-jvm/Cargo.toml --all-targets -- -D warnings
```

Vendor JARs and build outputs are not copied. Inspection examples in the preserved
README need an explicitly supplied driver JAR path in this new repository layout.
