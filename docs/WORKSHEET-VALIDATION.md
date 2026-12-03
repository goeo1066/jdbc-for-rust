# Worksheet runtime acceptance evidence

Recorded2026-12-03. These results cover JDBC-TX/CELL/REF additions, not every JDBC
feature or every supported database version. Plans remain in
[WORKSHEET-JDBC-PLAN.ko.md](WORKSHEET-JDBC-PLAN.ko.md).

## Actual databases

| Combination | Revision and evidence | Verified scope |
|---|---|---|
| PostgreSQL10.23,18.7,19.0(Postgres.app), macOS27.0.1 ARM64, pgJDBC42.7.15 | Frozen `aa2287d79c0a5f9cbedd8f87411eb81c00ed116c`; three independent localhost clusters, each8PG+1TLS tests | Verified manual bootstrap, exact typed conditional UPDATE, composite PK/NULL predicate, two-row conflict and constraint-error savepoint rollback preserving earlier user DML, observer visibility until commit; existing type/paging/cancel/TLS suite |
| SQLite3.54.1 / Xerial3.54.1.0, macOS ARM64 | Worker production source at `e87fe77`;5 actual file tests | Bootstrap/manual Apply, conflict/constraint rollback, prior pending DML preservation, Unicode and observer commit visibility; existing bounded values/paging/cancel tests |
| Oracle19c Autonomous fixture, ojdbc17 23.26.4.0.0, Linux x64 reduced JRE | [`e87fe77` run47082544939](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47082544939),11 tests plus PEM1 | Actual conditional Apply/savepoint recovery/observer, OUT/function return, multiple/NULL/empty cursors, sibling close,100 repeated calls and execution count, overload rejection, manual Unknown, callable deadline/force recovery; previous operations/TLS negative gates |
| Oracle26ai Free23.26.4, same ojdbc17, Linux x64 reduced JRE | [`a5fbce0` run47083564443](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47083564443),10 tests | Same new Apply/callable gates, previous operations; TCPS remains separate/unverified for26ai |
| Native macOS ARM64 + Windows x64 | [`e87fe77` run47082544593](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47082544593) | Native PG/SQLite, portable fault fixtures and packaged runtime; not native actual Oracle endpoint certification |

Frozen PostgreSQL worker SHA256:
`57dd83a9368dc04aa5af1f7b9206c6f4327338db2df4f6837a4f38ed315f257c`.
Driver SHA256:
`9776fca62dfc84f312d5c1aff9791f6f3cf56d518a8eca4a3a8dca7a95ef8881`.
Java: Temurin17.0.21.1+2 ARM64. All three reports record source_dirty=false;
worker checksum was checked before/after each suite. At most two isolated clusters
ran together; existing databases and the old soak port were not used. PostgreSQL10
uses the private legacy OpenSSL1.1.1w **test server** build only, never the product
Java bundle. New Apply coverage on11–17 is not inferred from the historical
[general10–19 matrix](POSTGRES-VERSIONS.md).

Oracle CI uses Temurin17.0.21+2 Linux tooling and builds a reduced JRE from the
product module list. This is distinct from the local macOS17.0.21.1+2 matrix and
from proving each native Oracle endpoint. SHA/version/module evidence is attached
by the successful CI fixture scripts.100 repeated close cycles and no failure do
not by themselves measure server open-cursor statistics; the later Linux resource fixture section records the measured baseline and the
19c permission limitation.

## Faults and implementation corrections

Local test-only JDBC fixtures pass8 tests. New cases exercise unknown/>1 affected
counts, savepoint rollback failure → Unknown, release failure, ignored mode change,
generic supported/unsupported/unknown transaction probing, standard REF registration
fallback without double execution, producer survival after sibling close, and
ResultSet.close failure followed by a fresh call. Rust cleanup bookkeeping at
`aa2287d` clears handles after a dispatched call failure and retains them after a
local queue rejection. The final candidate evidence below includes this Rust cleanup correction.

Two actual Oracle findings changed the implementation/test fixture:

- Both19c and26ai return ORA-17023 for releaseSavepoint. Oracle now uses one random
  named savepoint per session and still requires confirmed rollback-to on error.
  The same-name replacement is the documented Oracle SAVEPOINT behavior.
- SQLPlus locale corrupted a fixture literal. ASCII UNISTR defines the same Korean
  value independently of fixture input encoding; JDBC Korean output assertions remain.
- A50ms callable deadline on cold Oracle metadata returned recursive SQL vendor604,
  SQLState60000; direct cancellation can return1013. The test now accepts these
  observed preserved codes and requires same-session SELECT reuse when Ready.
  It does not rewrite vendor evidence or accept unbounded completion.

Compile/unit/process tests, cargo fmt and all-target clippy with warnings denied
passed locally. Synthetic fixtures are not counted as actual Oracle success.

## Reproduction

Build using `python3 scripts/build-worker.py --java-home <JDK17> --with-test-fixtures`.
For PostgreSQL use `scripts/check_postgres_version.py --pg-bin <bin> --java <java>
--worker <frozen-worker.jar> --driver <pgjdbc.jar> --expected-source <full-SHA>
--expected-worker-sha256 <SHA256> --report <private-json>` for each version.

Actual Oracle uses the existing isolated Linux Docker commands
`python3 scripts/check_oracle_free.py` and `python3 scripts/check_oracle_adb19.py`.
They provision only the disposable JDBC_MATRIX schema plus the test-only
`tests/fixtures/oracle_calls.sql`, execute the endpoint suite, then remove containers.
Credentials stay private. Both download pinned JDBC bytes through the same bounded,
SHA-verified Maven mirror path as worker dependencies. No server or Oracle driver
binary is added to the product repository or release.

## Final corrected candidate

Source `dd05b97870eb958618fb6c6b80f2ccb813e0fd54` passed:

- [Oracle 19c actual TCPS fixture](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47085211905).
- [Oracle 26ai actual Free fixture](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47085211993).
- [macOS ARM64 and Windows x64 native runtime](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47085212634).
- [Native Neo4j scalar compatibility](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47085212323).

A cold metadata lookup can exhaust the callable deadline before execution. That
known local Timeout has no invented SQLState/vendor code and is tested separately
from an actual JDBC cancellation. Oracle user cancellation wrapped in ORA-00604 is
classified as Cancelled only when the exception chain contains vendor 1013 or the
604 message explicitly contains ORA-01013. The original outer SQLState/vendor code
is retained. A deterministic wrapped-error fixture and the actual Oracle suites
cover this correction; generic ORA-00604 remains an SQL error. These passes do not
expand the native Oracle endpoint/resource-measurement scope described above.

## Additional Linux resource fixture gate

The isolated Oracle fixture now measures `opened cursors current` for the same
JDBC session after 10 warmup calls and after 100 further partial-fetch/explicit
cursor-close/producer-close cycles. A bounded allowance of eight cursors covers
server/driver cache effects; this detects linear per-call leaks, not all possible
long-term resource growth. Free grants only the two statistic views to its
disposable test schema. ADB19 uses its available view permissions: ORA-00942 or
ORA-01031 is reported as unavailable, not as a measured cursor pass.

Linux `/proc` records worker VmRSS before/after (observation only; no deterministic
JVM RSS bound), and requires worker PID removal within five seconds of Session
drop. JSON observations join the existing CI evidence artifact. No production
permissions, API or worker implementation changes. Actual source `0494a68` results:

| Isolated Linux endpoint | Open cursors before → after | Worker RSS KiB before → after | Worker reaped | CI |
| --- | --- | --- | --- | --- |
| Oracle 26ai Free | 4 → 4 | 106192 → 113988 | yes | [11 tests](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47087202925) |
| Oracle 19c ADB | unavailable | 108128 → 122748 | yes | [12 tests + PEM test](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47087203001) |

The19c JDBC_MATRIX account returned ORA-00942 / SQLState42000 for the session
statistic query. Its evidence explicitly sets `server_statistics_measured=false`
and cursor counts to null. No additional19c system privileges were assumed or
granted; server cursor stability there remains unverified. Both endpoints used
10 warmup cycles then100 measured cycles. These RSS observations do not establish
a heap/leak bound. Native-OS Oracle endpoint coverage remains separate.
[Native macOS/Windows regression CI](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47087202924)
also passed on this fixture revision. Production `src/` and `worker/` are unchanged
from `dd05b97870eb958618fb6c6b80f2ccb813e0fd54`.
