# Cassandra scalar CQL compatibility

This is a measured JDBC subset, not a general Cassandra administration client.
The adapter uses an unmodified, user-registered ING Cassandra JDBC bundle in the
same isolated Java worker as relational drivers. Public Rust APIs are unchanged.

## Exact acceptance environment

- Apache Cassandra **5.0.9**, one disposable Linux node; container digest
  `sha256:382facc92234327c9b0396372e068a82e57af3ecc6bc791175abb9f21df70ac9`.
- ING Cassandra JDBC **5.0.5** full bundle; SHA256
  `2b34fa087d0b5fc22f4456fa14e73ac6a17cb4f6a902d8a1844180444adacbaa`.
- Ubuntu 24.04 x86_64 client and Temurin Java 17; the test builds and uses the
  **same reduced module set** as `scripts/package_runtime.py`. No Cassandra-only
  JRE modules or context-classloader changes are needed.
- [Actual CI acceptance](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46936208418)
  uses source `84c946f11661181911448bb517e9dfd85b803c48`.
  Its `cassandra-linux-x64` artifact records source SHA, worker SHA256, host,
  Java version and module list. The preceding identical DB suite also passed
  at [c6f0cdc](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935982070).

## Verified contract and limits

The test reads the real server version, inserts prepared INT/TEXT/BIGINT/NULL,
reads Korean/emoji text and exact i64::MAX, and checks NULL without stringifying
vendor objects. It checks a two-page result and row-limit exhaustion separately.
An oversized UTF-8 cell fails with ValueTooLarge, leaving the connection usable
for Tables metadata. A request for manual transactions returns Unsupported and
leaves AutoCommit unchanged; this is not JDBC transaction emulation.

Only the identified Cassandra product plus the exact ING driver class uses the
scalar `getString` adapter. ING 5.0.5 character streams delegate to a binary codec
and fail for TEXT. Returned-cell, page and IPC limits still apply, but a scalar
can materialize inside the driver before the byte check. The worker heap ceiling
contains that process; page results do not imply driver streaming.

The Generic SQL parser accepts the tested SELECT/INSERT subset as one statement.
General CQL grammar, BATCH, collections/UDT, UUID/timeuuid/temporal types, consistency
and retry tuning, cancellation, TLS/authentication, multi-node routing, schema
migrations and desktop GUI flows are **not validated by this test**. Native
macOS/Windows Cassandra-client acceptance is also not claimed from this Linux run.

## Reproduce

Prerequisites: Docker, Rust from the repository toolchain, Python3 and JDK17 with
JAVA_HOME set. In the repository run:

```sh
python3 scripts/build-worker.py
python3 scripts/check_cassandra.py
```

The runner checks the official driver download checksum, creates a temporary
reduced JRE, starts a disposable server on a random loopback-only port, creates
its own `workbench` keyspace, runs `tests/cassandra.rs`, and removes the container
in a finally block. It does not contact an existing database. Evidence is written
to `target/platform-evidence/cassandra-linux-x64.json` only on success.

For a separately managed disposable endpoint, set JDBC_TEST_JAVA,
JDBC_TEST_WORKER, JDBC_TEST_CASSANDRA_JAR and JDBC_TEST_CASSANDRA_URL, create the
fixture described in `scripts/check_cassandra.py`, then run:

```sh
cargo test --locked --test cassandra -- --ignored
```

Example driver class: `com.ing.data.cassandra.jdbc.CassandraDriver`.
Example URL shape:
`jdbc:cassandra://127.0.0.1:9042/workbench?localdatacenter=datacenter1`.
Treat a user driver as executable code. Production credentials belong in the
existing ConnectOptions properties/secret-store path, not URL examples or logs.

Official references: [ING JDBC wrapper](https://github.com/ing-bank/cassandra-jdbc-wrapper),
[Apache Cassandra](https://cassandra.apache.org/doc/latest/cassandra/installing/installing.html).
