# Compatibility matrix

Recorded 2026-12-03. A driver loading successfully is not evidence that all of its
features work. `PASS` below applies only to the named hosts, source revisions and actual test
cases. A native baseline does not certify every database version on every OS.

## Current verified combinations

Final PostgreSQL matrix host: macOS27.0.1 ARM64, Temurin17.0.21.1+2.
Earlier PostgreSQL bring-up used Corretto17.0.16/pgJDBC42.7.13; those are historical
results, separate from the frozen42.7.15 matrix below.

| Database / driver | Connect, query, bind | Types | Tx | Metadata | Cancel/deadline | TLS | Windows x64 |
|---|---|---|---|---|---|---|---|
| PostgreSQL10.23/11.22/12.22/13.23/14.25/15.20/16.16/17.12/18.7/19.0 / pgJDBC42.7.15 | PASS macOS named versions | PASS listed scalar/JSON/UUID set | PASS independent observer | PASS tested metadata; broader inventory pending | PASS explicit cancel, worker timer, force-close | PASS actual JDBC verify-full, wrongCA/hostname | PASS native baseline [46935225583](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583); ten-version matrix remains macOS-only |
| SQLite 3.54.1 / Xerial 3.54.1.0 | PASS file DB | PASS i64/Text/BLOB/NULL, SQLite storage semantics | PASS observer commit/rollback | PASS tables/columns/PK | PASS CPU recursive query cancel and worker timer; race/reuse test | Not applicable to local file | PASS actual native suite [46935225583](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583) |
| Oracle19c ADB / ojdbc17 23.26.4.0.0 | PASS Linux reduced JRE endpoint | PASS exact scalars, Unicode/RAW/small BLOB, bounded pages | PASS DML observer and DDL state suite | PASS Columns | PASS CPU cancel/reuse, hard deadline/force; sleep cooperative cancel limited | PASS PKCS12+PEM; wrong trust/DN/host rejected | Pending native Oracle endpoint |
| Oracle26ai Free23.26.4 / ojdbc17 23.26.4.0.0 | PASS Linux reduced JRE endpoint | PASS exact scalars, Unicode/RAW/small BLOB, bounded pages | PASS DML observer and DDL state suite | PASS Columns | PASS explicit cancel/reuse and hard deadline/force paths | Pending TCPS | Pending native Oracle endpoint |
| Neo4j Community5.26.0 / official full-bundle6.15.1 | PASS opt-in SQL translation and scalar bind | PASS i64 maximum/Text/NULL | PASS independent observer | PASS Tables | Cancel unsupported in driver; deadline pending | Pending | PASS scalar suite [46935225561](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225561) |
| Other JDBC / NoSQL / GraphDB | Experimental registration/connection | Unknown | Unknown | Unknown | Unknown | Unknown | Unknown |

Native PG/SQLite and release-runtime packaging passed on macOS ARM64 and Windows
x64 at `3d1392a7cb98e174ba91c42267fedce4bdc77b9e`. Neo4j's separate native matrix
passed at the same revision. Windows alpha Java17 requires an ASCII runtime
installation folder; spaces, Unicode DB/JAR paths and the tested long driver
path pass. Full Unicode runtime installation is an observed limitation, with
separate research that does not change this support declaration.

The Oracle rows use the final reduced-runtime Linux endpoint evidence at
`8723100cd539c7a9436965e22eca53ec4a91cf4d`, linked below. Oracle native
macOS/Windows endpoints and26ai TCPS remain unverified; the PG/SQLite native
matrix does not establish those combinations.

PostgreSQL scalar coverage: SQL NULL, empty text, Korean/emoji, i64 min/max,
38+ significant decimal digits/scale, boolean, date, time, timestamp,
timestamp-with-timezone and binary bytes. JSON/JSONB/UUID are read as Text with
original JDBC OTHER code1111 and type_name retained. JSON keeps lexical whitespace,
duplicate keys and numeric digits; JSONB preserves the server's normalized output,
not the original input spelling. JSON literal null is Text("null"), distinct from
SQL NULL. SQLState/vendor code are preserved.
SQLite NUMERIC/REAL affinity can change original decimal precision inside the DB;
that is not reported as lossless arbitrary-precision Decimal support. TEXT keeps
original decimal strings when callers choose that storage strategy.

Oracle grammar parsing is not proof of Oracle JDBC compatibility. Generic SQL
parsing does not provide Cypher/Gremlin or every vendor query language. Supported
syntax remains bounded by the selected parser version. No automatic SQL retry is
performed when a worker/connection is lost.

Neo4j native Cypher and graph values are not part of this scalar SQL translation
coverage. See [setup and constraints](NEO4J-AND-ORACLE-TESTING.md).

## Driver provenance

| Artifact | SHA-256 | Distribution |
|---|---|---|
| pgJDBC42.7.15 | `9776fca62dfc84f312d5c1aff9791f6f3cf56d518a8eca4a3a8dca7a95ef8881` | Current frozen10–19 matrix artifact, official Maven pin; not committed |
| pgJDBC 42.7.13 (historical) | `6e0e4cc2d8cae902084f8a2b18728b073a6fd9d1f87c9d8bff8f298c18185b93` | User-provided existing unmodified JAR; not committed |
| Xerial SQLite JDBC 3.54.1.0 | `f8dce420a6016278497f4f0560f65602b9db858de141b541cf91a4644ebe4639` | Official Maven artifact, checksum verified; not committed |
| Neo4j JDBC full-bundle6.15.1 | `ac5292a6e10341b34d2a6338a1cd36c4f8eba537303fa3b8df051ad3ec5cfadc` | Official Maven artifact; not committed or bundled |
| Gson 2.15.0 | `96d3dd843dc2911de01cdabcd50064cb9e860353102a0a78c96fd833d396fc7d` | Worker dependency; build script pins checksum and copies Apache-2.0 license |

## Important execution differences

- PostgreSQL cursor streaming needs manual transactions, forward-only results
  and positive fetch size. Auto-commit pages alone do not prove driver streaming.
- pgJDBC reports timestamptz with a TIMESTAMP type code in the tested version;
  the adapter also inspects the vendor type name to preserve timezone tagging.
- SQLite JDBC INTEGER values are read without narrowing a 64-bit runtime value.
  Its metadata NULL getters do not all set `wasNull` state, so a returned null
  object is handled before consulting `wasNull`.
- SQLite JDBC's timer alone is not treated as a general CPU-query deadline.
  The worker schedules generation-checked `Statement.cancel` for execute/fetch,
  reasserting pending cancellation because SQLite can reset a pre-execution interrupt,
  and the independent Rust watchdog remains the final liveness boundary.
- A page cap checks whether another row exists without decoding that out-of-cap
  row. A large excluded cell cannot invalidate already permitted rows.
- Result metadata and row values may differ for SQLite dynamic storage classes;
  value tags preserve the retrieved value, while column metadata preserves the
  driver's schema report.

Document values retain the existing byte caps: JSON/JSONB page splitting and
oversized-cell errors are tested, including successful reuse afterwards. No JSON
number is parsed as f64. SQLite JSON stored as TEXT preserves the same lexical
content; SQLite JSONB blobs are not decoded by this feature. PG unlisted OTHER
(e.g. point) remains Unsupported rather than using object.toString(). Bounded
character readers limit worker/IPC output, not a promise that every JDBC driver
streams an individual cell internally without buffering it.

Parent-verified native endpoint runs (Java17, Linux client for Oracle):
[Oracle19c ADB TCPS](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46933377361),
[Oracle26ai Free](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46932330831),
[Neo4j macOS/Windows](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46933478799).
These certify the tests at those run commits, not GUI behavior, all vendor types,
Oracle26TCPS. Later DDL-state evidence is recorded below at its own source SHA.
Neo4j remains scalar SQL translation coverage.

Final macOS PostgreSQL10–19 evidence uses source0bf18468697eb9351e0dbd1618a485484f5e8da6,
worker761b9e3d0cb8c8ad6be7f0035fbc67a19dd60a460efebdebb3bd29ed69ce231b
and pgJDBC42.7.15. See [all ten rows](POSTGRES-VERSIONS.md). This does not certify
every patch release or all platforms. Legacy OpenSSL1.1.1w was only a server-side
fixture dependency for10/11, never a shipped client component.

OracleDDL/state reruns passed at sourceecb20fd:
[19c ADB TCPS PKCS12+PEM](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46933801148),
[26ai Free](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46933801167).
Earlier text that called that suite pending describes pre-rerun evidence. The
final0bf1846 native PG/SQLite run46934195266 was still under Windows launcher
investigation when this matrix was recorded; do not convert that run to PASS.


## Cassandra measured subset

Apache Cassandra 5.0.9 + ING JDBC full bundle 5.0.5 passed actual scalar CQL
acceptance on Ubuntu24.04 x86_64 with reduced Temurin17.0.21+2 at source
`84c946f11661181911448bb517e9dfd85b803c48`,
[CI46936208418](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46936208418).
Prepared INT/TEXT/BIGINT/NULL, Korean/emoji, exact i64::MAX, two-page fetch, row cap,
cell cap and recovery, Tables metadata and unsupported manual-transaction guard
are covered. No additional JRE modules were needed. Authentication/TLS, native
macOS/Windows Cassandra clients, collections/UDT, broader CQL and multi-node
operation are not claimed. See [Cassandra scope and reproduction](CASSANDRA.md).
## Oracle operational gates on the product module set

Source `8723100cd539c7a9436965e22eca53ec4a91cf4d`, ojdbc17 23.26.4.0.0,
Temurin17 on Linux x86_64: [19c TCPS](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949963733)
passed 8 PKCS12 tests and 1 PEM test; [26ai TCP](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949964034)
passed 7 tests. Every worker used the unchanged reduced jlink module list.
[Operational scope and artifact links](ORACLE-OPERATIONS.md) distinguish the
actual cancel/reuse paths from requested-but-completed 19c sleep and hard
Timeout/Broken/Unknown outcomes. Oracle capability remains Unknown; these
observations are not unconditional cancellation guarantees.

## Worksheet extension scope

[Worksheet acceptance](WORKSHEET-VALIDATION.md) records actual conditional Apply
and Oracle explicit OUT/function-return tests separately from this baseline.
Implicit results, nested SELECT cursors, overloaded/synonym routine resolution,
and general vendor call support are not enabled by those results.
