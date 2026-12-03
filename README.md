# JDBC for Rust

A Rust library that runs unmodified JDBC drivers in a supervised Java process.
Each session owns one worker. A blocked or crashed driver can be terminated
without taking down the application hosting this crate.

This repository contains verified PostgreSQL and SQLite integration paths and
named Oracle, Neo4j and Cassandra compatibility suites. It remains an alpha
implementation with the limits recorded in the compatibility matrix. It is not yet a general compatibility guarantee for all
JDBC drivers or a stable production release.

For the native SQL editor, grid and schema browser, see [DB Workbench](https://github.com/goeo1066/db-workbench). Download the runtime ZIP for your OS from [JDBC for Rust releases](https://github.com/goeo1066/jdbc-for-rust/releases). The desktop app download includes its own matching runtime.

[다음 워크시트 개발판의 JDBC 계약 및 검수 계획](docs/WORKSHEET-JDBC-PLAN.ko.md)

## Current scope

- PostgreSQL: typed query/update results, prepared parameters, finite page/row
  limits, metadata, manual transactions, cancellation, query deadlines and TLS.
- SQLite: file-based Xerial JDBC connections, scalar/BLOB results, prepared
  parameters, pagination, table/column/primary-key metadata, transactions,
  cancellation and worker-enforced query deadlines.
- Oracle 19c ADB over TCPS and Oracle 26ai Free passed the named Linux suites with the reduced Java 17 runtime and ojdbc17 at `8723100`. Tests covered transaction observers and cooperative versus forced cancellation. [Oracle results](docs/ORACLE-OPERATIONS.md)
- Neo4j: opt-in scalar SQL translation through the official JDBC driver; native
  Cypher and graph-object results are outside the current API.
- Cassandra: the named real-server suite verifies its narrow scalar CQL adapter;
  this is not a general NoSQL interface.
- Other JDBC drivers: registration/connection uses the common bridge, with a
  generic SQL grammar and unknown capabilities. Cypher, Gremlin and other
  non-SQL query languages need dedicated adapters and are not promised.

The named PostgreSQL 10–19 patch versions passed the frozen macOS matrix.
Other patches and platforms require their own evidence. See
[validation evidence](docs/VALIDATION.md) and [compatibility](docs/COMPATIBILITY.md).

## Runtime packages

Native developer packages contain a pinned Java runtime, worker, licenses and
`jdbc-smoke`; they are library support bundles, not a graphical database client.
See [packaging and verification](docs/PACKAGING.md) for layout and commands.
The macOS ARM64 and Windows x64 baseline passed
[the native validation run](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583).
On Windows, extract the alpha runtime to an ASCII folder such as
`C:\Apps\JDBC Runtime`; spaces are supported. Unicode database and driver paths
remain supported by the tested cases. A separate Unicode runtime launcher
experiment does not change the alpha support policy. Research source
`172e7163b37c177108ad3a32b095f891fa6fd13a` passed a Korean-path worker probe,
but emoji and complete SDK/package acceptance remain unresolved; see the
[separate native research result](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46947161223).

Release ZIP manifests record package version and source commit. Publication
requires both native packages to match the tag and its source; the accompanying
`SHA256SUMS` hashes the unchanged archives. Packages remain unsigned.

## Build

Rust builds do not require Java or Maven:

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
```

Build the worker separately with a JDK 17 or newer:

```sh
python3 scripts/build-worker.py --java-home /absolute/path/to/jdk
```

The script downloads checksum-pinned Gson 2.15.0 from Maven Central and compiles
Java 17 bytecode. Output is `target/worker/jdbc-worker.jar`, its `lib/` dependency,
and license/version metadata. Driver JARs are provided explicitly by the caller.
Packaged applications provide their own pinned runtime and do not need Java in
PATH. `RuntimeConfig::default()` uses PATH only as a development convenience;
release code should set absolute `java_path` and `worker_jar` values.

## Rust API

Add the matching Git tag to your Cargo dependencies and point the session at the extracted runtime. On Windows the Java filename is `java.exe`. Register the database vendor's driver JAR separately.

```toml
[dependencies]
jdbc-for-rust = { git = "https://github.com/goeo1066/jdbc-for-rust", tag = "v0.1.0-alpha.1" }
```

```rust,no_run
use jdbc_for_rust::*;
use std::{collections::BTreeMap, time::Duration};

fn query(password: String) -> Result<()> {
    let runtime = RuntimeConfig {
        java_path: "/app/runtime/bin/java".into(),
        worker_jar: "/app/worker/jdbc-worker.jar".into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec!["/drivers/postgresql.jar".into()],
        class_name: "org.postgresql.Driver".into(),
    };
    let options = ConnectOptions {
        url: "jdbc:postgresql://localhost/example".into(),
        properties: BTreeMap::from([
            ("sslmode".into(), "verify-full".into()),
            ("sslrootcert".into(), "/certificates/database-ca.pem".into()),
            ("user".into(), "example".into()),
            ("password".into(), password),
        ]),
        connect_timeout: Duration::from_secs(10),
    };
    let mut session = Session::connect(runtime, driver, options)?;
    match session.execute("SELECT 1", &[], ExecuteOptions::default())? {
        QueryResult::Rows { page, .. } => assert_eq!(page.rows[0][0], Value::Int32(1)),
        QueryResult::Update { .. } => unreachable!(),
    }
    session.close(ClosePolicy::RollbackPending)
}
```

All ordinary methods block. Use a background thread in a desktop application.
`cancellation_handle()` returns a separately usable `CancelHandle`; cancellation
acknowledgement means a request was delivered, not that SQL definitely stopped.
`force_close()` kills and reaps the worker and makes the session unusable. It
never automatically replays SQL. An interrupted write can have an unknown DB
outcome; verify it independently before deciding whether to retry.

Result IDs belong to a specific session. Only one result is active per session;
close or exhaust it before executing another operation or changing transaction
state. `Drop` makes a bounded cleanup attempt and never commits. Explicitly
commit or roll back manual transactions.

## Data and limits

Values preserve NULL versus empty text, 64-bit integers, decimal strings,
temporal tags and binary bytes. The wire representation does not route bigint
or decimal through floating-point JSON numbers. SQLite follows its own storage
classes: NUMERIC affinity may store REAL, so arbitrary decimal precision is not
promised where the database itself does not preserve it. Store decimal text as
TEXT when exact original digits are required.

Defaults: 200 rows/page, 10,000 total rows, 1 MiB/cell, 4 MiB/page and 8 MiB/frame.
Limits are finite and invalid/overflowing options are rejected. A too-large cell
is an explicit error, not silent truncation. `limit_reached` distinguishes a
result cap from natural EOF. Large next-row values beyond the cap are not decoded.

PostgreSQL driver streaming requires manual transactions, forward-only results
and a positive fetch size. Auto-commit page delivery is bounded at the IPC layer,
but does not guarantee the driver internally streams. The application owns any
pages it retains. JVM heap limits are not total-process RSS guarantees.

SQL is validated as exactly one statement using the selected grammar. Original
SQL is sent unchanged. PostgreSQL JDBC `?` binds and `??` operator escapes are
handled in validation tokens. CALL, COPY and raw transaction-control statements
are currently rejected; use the explicit transaction APIs. Some vendor syntax
may be rejected by the parser. SQLite PRAGMA string arguments should be quoted
(e.g. `PRAGMA table_info('items')`). Oracle PL/SQL blocks and vendor-specific
objects/LOB behavior require additional compatibility work.

## Security boundary

Connection properties are sent over the child's stdin, not argv or inherited
credential environment variables. ConnectOptions Debug is redacted, and known
property values are removed from returned error messages. No result/SQL log file
is created by the library. Java strings and serialization buffers are ordinary
process memory; complete secret zeroization is not promised.

A driver JAR is executable code. Process supervision isolates failures and
liveness, not access to the user's files or network. Only register trusted JARs.
Use verified TLS settings appropriate for the selected driver; PostgreSQL
`sslmode=verify-full` is the tested certificate/hostname-verification mode.

## Tests and evidence

Real integration tests are explicitly ignored by the default unit test command.
They are not silently counted as passed when a DB is unavailable. Test setup and
artifact versions are documented in [VALIDATION.md](docs/VALIDATION.md).

`jdbc-smoke` runs SELECT 1 with `JDBC_TEST_*` variables. `jdbc-soak` exercises
independent sessions, exact types, paging, transaction visibility, expected SQL
errors, cancellation and worker recycling:

```sh
cargo run --bin jdbc-soak -- --duration-seconds 10800
```

The soak binary is for a disposable PostgreSQL test database and creates/drops
its own uniquely named table. It reports only counts, elapsed time and control
latency; external monitoring records RSS/process counts.

## Development

[Detailed goals](docs/01-goals-and-tests.md), [runtime specification](docs/02-runtime-spec.md),
[reference review](docs/03-reference-review.md), and [API contract](docs/API-CONTRACT.md)
track implementation and review. [CONTRIBUTING.md](CONTRIBUTING.md) describes
main/develop and `codex/feature`, `codex/release`, `codex/hotfix` Gitflow branches.
The earlier custom Rust JVM remains separately documented under
[research](research/README.md); it is not the production backend.

The Rust library is MIT licensed. Gson and runtime/driver distributions carry
their own licenses. Product packaging must preserve their notices and provenance.

### Graph JDBC and Oracle endpoints

Neo4j uses the official JDBC full-bundle with explicit
`enableSQLTranslation=true` in connection properties. The existing SQL API
remains a single-statement interface; native Cypher and graph-object rendering
are not enabled. See [Neo4j/Oracle test setup](docs/NEO4J-AND-ORACLE-TESTING.md)
for version-specific evidence, limits and opt-in endpoint tests. Oracle endpoint
passes do not certify GUI behavior, every vendor type or TCPS on 26ai.

The final macOS PostgreSQL 10–19 matrix passed all 80 JDBC/TLS checks with one frozen
worker and pgJDBC 42.7.15. Exact patch versions, hashes, scope and limitations are
listed in [POSTGRES-VERSIONS](docs/POSTGRES-VERSIONS.md). Native Windows evidence
is tracked separately; a macOS version matrix is not a Windows execution claim.
