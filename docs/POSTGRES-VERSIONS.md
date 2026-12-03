# PostgreSQL 10–19: final-candidate real-server verification

Scope: the exact patch versions below, macOS ARM64, original pgJDBC42.7.15,
Temurin17.0.21.1+2. Each run created its own loopback-only SCRAM-authenticated
cluster with disposable TLS certificates, executed seven PostgreSQL integration
tests plus the TLS suite, and stopped the cluster. At most two clusters ran at
once. No pre-existing database or long-running soak cluster was used.

Source commit: `0bf18468697eb9351e0dbd1618a485484f5e8da6` (tracked source unchanged throughout all runs).
The worker was built from that source once, copied to a private immutable
snapshot, and its checksum checked before/after each version. The original
`check_postgres_version.py` and tests at that source were used without edits.

- Worker SHA256: `761b9e3d0cb8c8ad6be7f0035fbc67a19dd60a460efebdebb3bd29ed69ce231b`
- pgJDBC42.7.15 SHA256: `9776fca62dfc84f312d5c1aff9791f6f3cf56d518a8eca4a3a8dca7a95ef8881`
- Host: macOS27.0.1 ARM64.
- Java runtime: OpenJDK Temurin17.0.21.1+2,64-bit ARM64.

| PostgreSQL | JDBC tests | TLS tests | Total elapsed | Source / worker |
|---|---:|---:|---:|---|
| 10.23 | 7 PASS | 1 PASS | 118.93s | `0bf1846` / `761b9e3d…` |
| 11.22 | 7 PASS | 1 PASS | 116.32s | `0bf1846` / `761b9e3d…` |
| 12.22 | 7 PASS | 1 PASS | 122.24s | `0bf1846` / `761b9e3d…` |
| 13.23 | 7 PASS | 1 PASS | 120.28s | `0bf1846` / `761b9e3d…` |
| 14.25 | 7 PASS | 1 PASS | 109.99s | `0bf1846` / `761b9e3d…` |
| 15.20 | 7 PASS | 1 PASS | 108.29s | `0bf1846` / `761b9e3d…` |
| 16.16 | 7 PASS | 1 PASS | 114.36s | `0bf1846` / `761b9e3d…` |
| 17.12 | 7 PASS | 1 PASS | 114.22s | `0bf1846` / `761b9e3d…` |
| 18.7 | 7 PASS | 1 PASS | 111.62s | `0bf1846` / `761b9e3d…` |
| 19.0 (Postgres.app) | 7 PASS | 1 PASS | 111.68s | `0bf1846` / `761b9e3d…` |


JDBC coverage includes scalar precision/NULL/Unicode/binary/temporal values,
prepared binds, JSON/JSONB/UUID lexical text with original metadata, bounded
pages and cell errors, transaction visibility from a separate session, cleanup,
user cancellation, query deadline classification, force-close, SQLState and
conditional streaming capability. This is the exact suite, not every possible
JDBC operation or vendor type.

TLS coverage uses actual pgJDBC with verify-full and queries pg_stat_ssl on the
JDBC connection to assert encryption. Both wrong CA and hostname mismatch must
fail with a preserved connection SQLState. Certificate-expiration evidence is a
separate fixture recorded in VALIDATION; it was not rerun against all ten servers.

Elapsed time includes initialization, compilation check, worker startups, all
tests and shutdown under concurrent host load. It is not query-latency or
performance benchmark evidence.

PostgreSQL10.23 and11.22 used private server builds linked to OpenSSL1.1.1w for
these disposable legacy-server tests. That library is not included in the Rust
crate, Java worker, bundled client runtime or application package. All versions
used the same current Java client and pgJDBC artifact.

This matrix proves only these named macOS combinations. Native Windows client
startup/packaging/SQLite and Oracle/Neo4j evidence are separate entries in
COMPATIBILITY. A later commit or rebuilt worker has a different evidence identity;
this report must not be silently relabeled as testing another source.

Machine-readable safe summary: [postgres-final-0bf1846.json](evidence/postgres-final-0bf1846.json).
Private logs, passwords, temporary data directories and certificate keys are not
part of the repository.

The orchestration final clean-check initially flagged only Python-generated
`scripts/__pycache__`. All database subprocesses had already exited0. Generated
bytecode was removed and the final clean checkout/source/artifact checks passed;
no production or test source was changed or rerun under a different revision.

## Worksheet additions

The later [worksheet matrix](WORKSHEET-VALIDATION.md) reran10.23,18.7 and19.0
with bootstrap/savepoint Apply tests at frozen source `aa2287d`. Historical rows
above retain their original seven-test scope; they do not certify new Apply on11–17.
