# Validation and requirement review

Date: 2026-12-03. This document distinguishes current acceptance evidence from
historical bring-up runs. Credentials and private connection data are excluded.

## Current acceptance summary (R01–R39)

- [Dual native PG/SQLite/runtime46935225583](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583),
  source `3d1392a7cb98e174ba91c42267fedce4bdc77b9e`: macOS ARM64 and Windows x64
  passed9unit,7PG,4SQLite, TLS identity/expiry, worker SQL errors, portable process
  faults, release jlink/archive relocation and actual SELECT without system Java.
  Windows adds a no-console worker check. See [platform scope](PLATFORM-VALIDATION.md).
- [Neo4j native46935225561](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225561)
  passes the declared scalar SQL subset on both targets at the same source.
- [PostgreSQL10–19 matrix](POSTGRES-VERSIONS.md) is80executed tests across ten named
  macOS patch versions at0bf1846, not a claim that each patch was run on Windows.
- [Cassandra46936208418](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46936208418)
  is Linux scalar CQL evidence at84c946f1; native Cassandra/TLS remain unverified.
- Oracle19c TCPS and26ai TCP reduced-runtime endpoint suites passed at8723100;
  [operational evidence](ORACLE-OPERATIONS.md) distinguishes cooperative cancel,
  hard deadline/unknown outcome, and unverified native Oracle platforms.
- Windows full Unicode runtime installation is explicitly unsupported in this
  alpha; ASCII/space installation and Unicode DB/driver paths pass separately.
  Multi-hour soak, clean-desktop installation, signing and UI acceptance remain
  independent gates. No history row marked pending overrides later explicit proof.

## Initial local checks (historical snapshot)

| Evidence | Command / scope | Result |
|---|---|---|
| V01 | `cargo test` | 7 library tests + 5 native process-fault tests passed locally; real DB tests explicitly ignored in this command |
| V02 | `cargo clippy --all-targets -- -D warnings` | Passed |
| V03 | `cargo test --test postgres -- --ignored --test-threads=1` | 5 real PostgreSQL tests passed; earlier run 6.25 s, concurrent-build rerun 47.89 s; Graph fallback regression under host load 144.24 s |
| V04 | `cargo test --test sqlite -- --ignored` | 2 real SQLite file/cancel tests passed; earlier run 1.10 s, concurrent-build rerun 9.94 s; strengthened cancellation regression 13.31 s |
| V05 | `cargo test --test worker_sql_errors -- --ignored` | 3 tests: exception code/state preserved, optional generic APIs Unknown, overlapping/URL-encoded secrets redacted |
| V06 | `cargo test --test tls -- --ignored` | Trusted certificate accepted, wrong CA and hostname rejected; SQLState preserved; 1.30 s |
| V07 | `jdbc-soak --duration-seconds 30 --iterations 210` | 210 iterations / 22 s, 10 cancellations, maximum observed cancel 4 ms, 2 worker recycles, zero unexpected errors |
| V08 | `cargo test --manifest-path research/jdbc-jvm/Cargo.toml` | 12 original tests + 1 compile doctest passed |
| V09 | research clippy all-targets `-D warnings` | Passed |
| V11 | `run_expired_tls.py --cert … --key …` | Actual pgJDBC rejects expired CA-signed localhost certificate before authentication; SQLState 08006; 1.00 s |
| V12 | `cargo test --test neo4j -- --ignored` | Actual Community5.26.0/full-bundle6.15.1 SQL translation: exact scalars, bind, row cap, Tables metadata, observer commit/rollback; 39.60 s |
| V14 | `cargo test --test postgres document_values -- --ignored` | PG19 real JSON/JSONB/UUID: lexical precision, original metadata, SQL/JSON null, page/cell caps, unknown OTHER rejection/reuse passed; 7.01 s |
| V15 | `cargo test --test sqlite sqlite_json -- --ignored` | Actual SQLite file TEXT JSON lexical value, metadata, NULL distinction, cap/reuse passed; 5.11 s |
| V13 | `cargo test --test oracle --no-run` | Initial compile-only evidence; later Oracle endpoint and DDL runs listed below |
| V10 | `build-worker.py --with-test-fixtures` using Temurin17 | Java17 worker and test-only driver built, pinned Gson+license verified |

V07 is a short exercise, not a long-duration reliability claim. The root agent
started a separate immutable binary/worker snapshot for a multi-hour soak with
RSS/process sampling. Its completion and metrics must be reviewed separately.
Later hardening changes are not retroactively covered by that older snapshot.

## What the real tests assert

- PostgreSQL exact scalar types and prepared parameter data, including SQL-like
  text that must remain a bound value.
- Separate transaction observer: before commit invisible, after commit visible,
  rollback and close discard pending writes. Auto-commit toggle cannot silently
  commit pending work.
- Million-row source with bounded pages and finite cap, exact EOF versus cap,
  foreign result handle rejection, huge cell errors, large *excluded next row*
  does not invalidate a capped page.
- Long-running PostgreSQL and SQLite cancellation, query deadlines, force-close,
  worker replacement and usable sessions after recoverable errors.
- SQLite file path containing Korean/spaces, i64 maximum, text/BLOB/NULL,
  table/column/primary-key metadata, multiple-statement rejection and file removal
  after connection close.
- TLS is tested through pgJDBC itself, not just psql.
- Transport fixtures cover handshake hang/version/frame mismatch, oversized or
  duplicate-key frames, wrong response ID, malformed page shape, invalid fetch
  progress/width/count/cap, input byte limits and usize option overflow. Child
  processes are verified dead after failure via Unix kill(0) or Windows process handles.
  Windows execution evidence must come from the native runner; local macOS cannot
  certify the Windows path. These fixtures are not JDBC
  compatibility evidence.

## Test setup contract

Build the worker before integration tests. Credentials belong only in the test
process environment; the product worker starts with a restricted allowlist and
does not inherit JDBC_TEST_PASSWORD or other application credential variables.

| Variable | Used by |
|---|---|
| JDBC_TEST_JAVA | All real worker tests; absolute Java executable |
| JDBC_TEST_WORKER | All real worker tests; absolute worker JAR |
| JDBC_TEST_DRIVER_JAR | PostgreSQL tests/smoke/soak |
| JDBC_TEST_URL / JDBC_TEST_USER / JDBC_TEST_PASSWORD | PostgreSQL tests/smoke/soak |
| JDBC_TEST_SSLROOTCERT | Optional verified TLS in PostgreSQL suite; required TLS suite |
| JDBC_TEST_UNTRUSTED_CA | TLS negative fixture CA |
| JDBC_TEST_MISMATCH_URL | Reachable PostgreSQL address absent from certificate SAN |
| JDBC_TEST_SQLITE_JAR | SQLite tests; Xerial driver |
| JDBC_TEST_FIXTURE_JAR | Test-only FailingDriver/LimitedDriver JAR |

`build-worker.py --with-test-fixtures` creates
`target/test-fixtures/jdbc-fixtures.jar` outside the distributable worker folder.
It must not be bundled as a product driver. The TLS negative suite is a separate
target so CI without certificates does not silently count it as passed.

For expiration coverage, `tests/fixtures/run_expired_tls.py --cert <expired-cert>
--key <key>` starts an ephemeral loopback PostgreSQL SSLRequest/TLS fixture and
runs `tls_expired`. Supply the Java/worker/PG-driver/CA variables above. The
fixture accepts no authentication data, does not alter the real database server,
and requires an already expired certificate signed by that trusted CA with a
matching localhost SAN. This is TLS negotiation evidence, not SQL-server evidence.

## Requirement-by-requirement review

| Requirement | Implementation / evidence | State and remaining work |
|---|---|---|
| R01 independent library | Cargo crate, public Session, native smoke | Implemented; dual-native baseline passes |
| R02 native targets | Dual-native46935225583 | PASS macOS ARM64/Windows x64 within explicit alpha installation scope |
| R03 bundled runtime | Native jlink/archive/SELECT, Java removed from PATH | PASS both targets; clean desktop without Java separately pending |
| R04 unmodified JAR | Pinned driver SHA table, actual vendor suites | PG/SQLite/Neo4j native pass; Oracle/Cassandra named endpoint subsets only |
| R05 connection/auth/timeout | bad auth, handshake/execute watchdog | Dual-native baseline pass; unreachable-host permutations pending |
| R06 bind/query/update | PG/SQLite real tests | Dual-native baseline pass |
| R07 value precision | V03/V04 | Listed types pass; vendor types/LOB expansion pending |
| R08 page/cap | V03/V04, strict page invariant tests | Dual-native baseline pass; full RSS evidence pending soak |
| R09 large cells/framing | V01/V03 | Dual-native baseline pass |
| R10 result columns | ordinal/type/nullability fields | Local pass for fixtures; broad driver types pending |
| R11 metadata | JDBC metadata cursors | PG column + SQLite table/column/PK pass; full schema/catalog matrix pending |
| R12 cancellation | V03/V04, generation-locked control | Named PG10–19/macOS and SQLite cases pass; other driver/OS combinations remain separate |
| R13 deadlines | PG/SQLite cause-tracking worker timers, Rust watchdog | Dual-native baseline pass |
| R14 isolation | one process/session, foreign-ID and observer tests | Dual-native baseline pass |
| R15 transactions | observer tests + conservative state | Dual-native baseline pass; generic driver semantics unknown |
| R16 cleanup | failure fixtures, repeat sessions, file removal | Dual-native baseline pass; long-duration leak evidence pending |
| R17 diagnostics | real SQLState + subclass fixtures | Dual-native baseline pass |
| R18 TLS | V06 real driver | Trusted/wrongCA/hostname pass; expired certificate rejected by real pgJDBC (V11) |
| R19 capabilities | three-state public capability | Conditional adapter capabilities; unknown adapters remain Unknown, exact versions in compatibility evidence |
| R20 reconnect/outcome | force_close Broken, new generation, no replay | Implemented; dual-native baseline pass |
| R21 IPC | strict framed JSON + fault fixtures | Dual-native baseline pass |
| R22 secrets | stdin-only, stripped env, redacted Debug/errors | Canary auth test pass; full OS argv/log audit pending root review |
| R23 packaging/license | Gson/JRE notices, immutable inventory, archive tests | PASS both native package gates; unsigned artifacts, clean-host pending |
| R24 Gitflow/public | Public repository, main/develop and codex/feature branches | Implemented; root owns release branch/tag approval |
| R25 Oracle | Oracle dialect + common bridge | Oracle19c/26ai reduced-runtime DML/DDL and bounded-operation suites passed at8723100; exact runs below |
| R26 research preservation | V08/V09 | Original source unchanged, independent copied crate |
| R27 option bounds | overflow/count/size/depth tests | Dual-native baseline pass |
| R28 close policy | reject pending or rollback | Dual-native baseline pass |
| R29 examples/docs | Compiling API/examples, requirements and compatibility reconciliation | Native examples/smoke compile; root final release review pending |
| R30 single SQL | dialect parser + JDBC token adaptation | Tested dialect examples pass; vendor syntax gaps explicit |
| R31 adapter separation | URL dialect + additive helper | Implemented/local tests |
| R32 SQLite |4real tests on each target,46935225583 | PASS macOS/Windows file/typed value/tx/cancel/deadline/cleanup cases |
| R33 Oracle versions | compatibility matrix | Named reduced-runtime Oracle endpoints passed at8723100; broad LOB/types, native Oracle platforms and26ai TCPS remain unverified |
| R34 PG10..latest | final0bf1846 matrix, POSTGRES-VERSIONS | All ten named macOS patch versions pass with42.7.15; other OS/patches separate |
| R35 NoSQL/Graph JDBC | Neo4j scalar SQL + isolated Cassandra scalar CQL | Neo4j dual-native pass; Cassandra named Linux subset; others experimental |
| R36 Neo4j evidence | Native46935225561 at3d1392a | Both targets scalar suite PASS; TLS/cancel/deadline remain pending |
| R37 native Cypher | Guard unchanged | Deferred separate grammar/API approval; no unsafe SQL bypass |
| R38 Oracle endpoints | V13 + opt-in test | Reduced-runtime19c/26ai suites passed at8723100;19c TCPS trust/DN/hostname negatives included |
| R39 document scalars | V14/V15 | Explicit text representation with original metadata; no numeric JSON reparsing |

## Review findings and fixes

Development defects fixed without weakening goals: fetch budget overflow,
malformed protocol remaining usable, missing fetch shape/progress validation,
late cancellation targeting the next operation, metadata statement lifecycle,
PostgreSQL timestamptz type-code mismatch, SQLite NULL metadata getter behavior,
JDBC question-mark parser mismatch, row-limit lookahead decoding an excluded
large value, and SQLException subclass code/state loss. Each has direct real or
fault-fixture coverage. Product/driver scope expansion was instead handled by
updating steps 1→2→3 before implementation.

Neo4j compatibility defects found by real execution: optional
`getMoreResults(int)`, `getLargeUpdateCount()` and four-argument `setObject` were
unsupported. The worker uses JDBC no-argument getMoreResults (which also closes
the current result), a reported int update count fallback and typed three-argument
setObject only for non-decimal scalars without scale/length. Decimal scale is never
silently dropped. Unnamed NULL uses standard two-argument setNull. Existing
PostgreSQL/SQLite real suites are rerun after these common-path changes.

During the common regression run, SQLite's pre-execution interrupt was lost
under host load and the explicit cancel ended as a 30second timeout. This was a
development defect, not a reason to weaken the test. The SQLite timer now
reasserts pending cancel/deadline intent every25ms only while the same operation
is active; finish and timer cancellation keep later queries isolated. Twelve
immediate-cancel/next-query cycles supplement the existing25late-cancel races.

## Portable process-fault suite

`cargo test --test worker_failures` now compiles a std-only native Rust executable
from `tests/fixtures/fault_worker.rs` once per test process. It requires the Rust
toolchain already used by Cargo, no Java/Python/shell launcher. No production API
or distribution binary is added. The regular executable path and worker argument
carry a private fixture mode file, including spaces/Unicode in its directory.
The suite runs by default on Windows and macOS rather than being cfg(unix).

The five tests cover malformed hello/version/frame limits, startup/execute
deadlines, oversized/duplicate/wrong-id responses, malformed initial/fetch pages,
invalid-input state preservation, and explicit force-close after the fixture has
received execute. Windows uses OpenProcess(SYNCHRONIZE), a zero-time wait and
CloseHandle: a live process or access-denied inspection fails; only a signaled
handle or absent PID succeeds. This tests native termination, not cross-compile
compatibility. Native Windows PASS remains pending until the parent CI run.

## Step5 correction evidence

Local current worker regression: PostgreSQL7tests passed58.89s; SQLite4tests
passed11.02s; test-only JDBC drivers4tests passed5.72s. Default suite8unit +
5native fault tests +1doctest and clippy all-targets passed.

Added direct checks: ManualFailed cannot be cleared by SQL, metadata, commit or
auto-commit settings before rollback; pending writes are absent after rollback.
PostgreSQL streaming is Unknown in autocommit, Supported in explicit manual mode
and Unknown again after returning to autocommit. An unknown fixture driver that
claims supportsTransactions=true stays Unknown. A metadata SQL exception preserves
42000/vendor62 and keeps the session usable; a200ms metadata budget against a10s
blocking call produces Timeout/Broken/Unknown/outcome_known=false.

Oracle AST DML-versus-DDL classification unit test passed. The new Oracle DDL
observer test passed parent ecb20fd actual-server CI: successfulDDL and
failedDDL attempt can commit earlier DML, so state becomes Unknown while the
connection may remain Ready. No local Oracle endpoint PASS is inferred.

Parent endpoint evidence: Oracle19c ADB TCPS run46933377361 and Oracle26ai Free
run46932330831 used ojdbc17 23.26.4.0.0/Java17/Linux client and passed the original
scalar/metadata/DML observer suite. Neo4j native macOS/Windows run46933478799
passed its scalar SQL translation suite. These are distinct from the newly added
OracleDDL/state test, which subsequently passed at ecb20fd in both Oracle reruns. GUI, all Oracle
types and TCPS on26 remain separate evidence. See COMPATIBILITY links.

F03/F06/F07 correction regression: PG7tests passed63.84s, SQLite4tests
passed13.59s and JDBCfixture5tests passed. PostgreSQL timer test now requires
Timeout and preserved57014, while explicit user cancel requires Cancelled.
Explicit rollback-close failure preserves40001/vendor71, attempts driver close,
returns Broken/Unknown with outcome_known=false and reaps the worker. The native
fault suite now includes missing/malformed error bodies and invalid ok type, all
requiring Broken and actual process exit. Default8unit+5native+1doctest and
clippy passed. No production public signature change was needed.

## Final-candidate PostgreSQL matrix and evidence reconciliation

[POSTGRES-VERSIONS.md](POSTGRES-VERSIONS.md) records ten actual installed patch
versions10.23 through19.0 at clean tracked source0bf1846, one frozen worker and
pgJDBC42.7.15/Temurin17.0.21.1+2/macOS27.0.1ARM64. All ten ran7PostgreSQL+1TLS
tests:80executed tests,0failures. Data/credentials/certificate keys remained in
private disposable clusters. These results supersede “PG10–18 planned” status;
they do not expand type coverage or establish other platform/patch combinations.

OracleDDL/state testing is now complete at parent sourceecb20fd in runs
46933801148(19cTCPS PKCS12+PEM) and46933801167(26aiFree). Earlier pending statements
are historical snapshots. Final0bf1846 Windows/native PG/SQLite/packaging evidence
is separate: run46934195266 remained under Windows launcher investigation at
this recording, so native/package rows are not silently promoted. Multi-hour
soak, broad metadata escaping, all vendor types, Oracle26TCPS and GraphTLS remain
separate evidence requirements. A design goal or workflow file is not a PASS.

The cleaned-up matrix helper was separately executed against PostgreSQL19.0
at80b162e:7JDBC+1TLS tests passed in110.75s; source/worker guards
and stop/cleanup succeeded. The original ten-version evidence remains0bf1846.

## Cassandra step5 acceptance

The optional wide-column goal in phase1, the phase2 isolated worker/cap contract,
and the phase3 ING source reference were checked against actual execution.
[Run46936208418](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46936208418)
at `84c946f11661181911448bb517e9dfd85b803c48` passes the full Cassandra scalar
suite on the product reduced Java17 module set. See [exact scope](CASSANDRA.md).
The observed TEXT/ByteBuffer mismatch was a driver character-stream behavior,
fixed only for the identified ING adapter with returned UTF-8 limits retained.
No classloader, Java module or public API changes were necessary.

Local checks also passed:9 Rust unit tests,5 native malformed/timeout/reaping
fixture tests, all-targets Clippy with warnings denied, formatting and4 Python
download-policy tests. The common build dependency downloader retries only
HTTP429/5xx at most5times, honors Retry-After with a30s sleep ceiling, and leaves
checksum failures and HTTP401/403/404 fatal. One intervening CI run failed at
Maven429 before any DB test; this is not counted as a compatibility pass.
These Cassandra checks do not upgrade unrelated platform or vendor evidence.

Native runtime follow-up at3d1392a passed both macOSARM64 and Windowsx64:
[run46935225583](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583).
Windows requires an ASCII runtime installation path; its Unicode runtime probe
is recorded as unsupported observed failure. Unicode DB/JAR paths and ASCII
runtime with spaces passed. See [platform details](PLATFORM-VALIDATION.md).
## Final Oracle operational validation (8723100)

The phase1 operational goals and phase2 timeout/state contract were compared
against phase3 Oracle caveats and the actual reduced-JRE endpoint suites:
[19c TCPS run46949963733](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949963733)
passed 8 PKCS12 tests plus1 PEM test;
[26ai TCP run46949964034](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949964034)
passed 7 tests. Frozen source8723100cd539c7a9436965e22eca53ec4a91cf4d,
ojdbc17 23.26.4.0.0, Temurin17, Linux x86_64; unchanged product jlink modules.
This supersedes earlier pending Oracle operational/reduced-JRE statements only.

Unicode VARCHAR2, RAW/small BLOB bind, actual fetch_next and row/cell caps,
error/reuse, CPU cancellation, cooperative-or-forced query deadline,
forced-close uncertainty, independent transaction visibility, DDL boundaries,
and19c trust/DN/hostname negatives passed. The observer proves absence of a
committed write, not confirmed rollback after a forced close. 19c sleep can
complete despite a cooperative cancel request; capabilities remain Unknown.
No automatic retry was added. Native failure fixtures cover deadline races and
reaping; Oracle native macOS/Windows endpoint,26ai TCPS and broad LOB/type
certification remain separate. Full details and hashed runtime artifacts are
linked in [ORACLE-OPERATIONS.md](ORACLE-OPERATIONS.md).

The 3-hour 40-minute PostgreSQL workload completed with 88,936 iterations, 4,446 cancellations and zero unexpected errors. The [endurance report](STABILITY.md) includes resource peaks, server cleanup and the frozen source revision.


## 다음 워크시트 런타임 검수

| 목표 | 상태 | 필요한 증거 |
|---|---|---|
| JDBC-TX | NOT_RUN | 첫 쓰기 전 모드 확인과 독립 세션의 커밋 전후 가시성 |
| JDBC-CELL | NOT_RUN | 조건부 갱신 건수, 충돌 뒤 기존 DML 보존, savepoint 복구 |
| JDBC-REF | NOT_RUN | Oracle 19c·26ai 실서버에서 OUT·함수 반환, 복수 커서의 수명과 호출 횟수 |

각 조합의 앱·런타임·드라이버·DB·OS를 기록한 뒤 기능별로 판정한다. [재현 절차와 합격 기준](WORKSHEET-JDBC-PLAN.ko.md#5-호환성과-인수-시험)

## Worksheet runtime implementation evidence

The earlier worksheet planning-only note is superseded **only for the named
combinations and gates** in [WORKSHEET-VALIDATION.md](WORKSHEET-VALIDATION.md).
It records actual PG10/18/19, SQLite, Oracle19c/26ai and native/fault evidence,
source/checksum boundaries and remaining native Oracle/resource-measurement gaps.
