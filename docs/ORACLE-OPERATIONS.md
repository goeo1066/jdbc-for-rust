# Oracle operational compatibility gates

This document separates observed driver behavior from bridge guarantees. The
endpoint runners use disposable Linux x86_64 servers and Linux clients with
Temurin 17 and checksum-pinned ojdbc17 23.26.4.0.0. These are not native Windows or
macOS Oracle endpoint certifications, and 26ai TCP testing does not certify TCPS.

## Values, pages and transaction observation

Both 19c ADB TCPS and 26ai Free accept the extended Unicode VARCHAR2, RAW and binary
BLOB prepared-bind suite. Five inserted rows are read in two pages of two rows;
the fourth row reaches the configured cap, and the fifth row is excluded. Text
and BLOB byte-budget failures leave the connection usable. A subsequent invalid
column error preserves vendor904 and SQLState, followed by a successful SELECT.
The earlier exact NUMBER, SQL NULL, timestamp, Columns metadata, independent
commit/rollback observer and DDL implicit-commit tests remain part of acceptance.

Oracle rejects byte[] with generic setObject(..., Types.BLOB): actual error
99999/vendor17004. The adapter uses JDBC setBlob(InputStream, exactLength) for
Oracle bytes explicitly typed BLOB; RAW/VARBINARY keep their original path. A
nonzero supplied BLOB length must match the bytes. This is small binary-BLOB
coverage, not all LOB, temporary-LOB, CLOB/NCLOB or multi-gigabyte coverage.

## Cancellation is an observation, not a promise

The 26ai TCP fixture interrupts the bounded sleep function for both explicit
cancel and query timeout. Oracle reports SQLTimeoutException/72000/vendor1013
even for explicit cancellation. The worker records the first cancellation cause
and uses its independent timer, preserving the SQLState/vendor fields while
returning Cancelled for user intent and Timeout for deadline intent. Auto-commit trials reused the same connection; a manual-transaction sleep can
exceed the grace and correctly require forced recovery instead.

The 19c ADB TCPS fixture completed JDBC_TEST_SLEEP(8) successfully despite a cancel
request. An explicit oracle.net.disableOob=true comparison did not change this.
The final profile therefore retains the driver default; it records cancellation
as requested-but-completed and verifies the connection is still usable. It does
not silently label this cooperative cancellation as supported. A separate CPU
SELECT control uses a five-second supervisor cap and records whether the driver
interrupts CPU execution or needs forced recovery. Both 19c and 26ai CPU controls actually returned Cancelled/72000/vendor1013 with
Ready and successful reuse at a864e9c. This distinguishes a statement-path
limitation from a blanket claim that 19c TCPS cancellation never works.

User cancel and force_close remain separate actions. No automatic SQL replay is
performed after either action. Oracle cancellation/query_timeout capabilities
remain Unknown rather than generalizing one endpoint's behavior to every Oracle
network configuration or statement type.

## Deadline and uncertain outcomes

For Oracle execute and each fetch, the supervisor budget is:

`min(runtime.request_timeout, query_timeout.saturating_add(2 seconds))`

The 2 seconds allow cooperative cancellation before forced worker recovery. This
budget includes the request's preparation/IPC work; it cannot extend the runtime
request timeout. A zero query timeout leaves the runtime deadline in force. An
omitted ExecuteOptions timeout uses the existing 30 second default. Other vendors'
request semantics are unchanged; initial metadata retains its stricter existing
request budget. Saturating addition and a runtime clamp prevent overflow.

If a response wins before expiry it may be returned. If the watchdog wins, the
worker is killed/reaped and the state stays Broken/Unknown; a late response cannot
restore Ready. Unknown is not a confirmed rollback and never authorizes replay.
Native process fixtures test execute, fetch, late replies and reaping. The real
transaction test inserts a row without commit, forces the deadline, uses a fresh
connection if necessary, and checks that the observer has no committed visibility.
Absence of a committed row alone does not prove server-side rollback completion.

## 19c TCPS negative cases

The correct trusted connection uses a certificate with CN=localhost. Separate
negative connects use an unrelated valid PKCS12 store, an incorrect full DN, and
127.0.0.1 with the explicit full-DN override removed so hostname matching applies.
Actual 6d9896f errors were:

| Rejection | SQLState | Vendor code |
|---|---|---|
| Unrelated trust anchor | 08006 | 17002 |
| Wrong explicit certificate DN | 22023 | 17954 |
| Trusted certificate, wrong hostname | 22023 | 17965 |

Each check verifies that database and truststore passwords are absent from the
returned error. A good connection follows the negatives. Failed connects report
Broken after supervisor teardown even if a driver uses a non-08 SQLState. A native
fault fixture verifies actual reaping for that non-08 error path. The PEM positive
profile is exercised separately after the full PKCS12 suite.

## Reproduce and evidence

Use scripts/check_oracle_free.py or scripts/check_oracle_adb19.py on a disposable
Linux Docker host, with JAVA_HOME pointing to JDK17 and the worker built first.
The runners pin image/driver digests and expose random loopback-only ports. The
JDBC test user has only schema-local privileges and quota; ADB ADMIN provisions
it but is not the application connection. The bounded sleep function is installed
in that schema, and temporary CREATE PROCEDURE permission is revoked afterwards.
Both runners remove their own containers in a finally block. No production
endpoint or broad DBA account is used by the application tests.

Verified before the final supervisor extension:
- [26ai6d9896f](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46941085367): 6 actual tests passed.
- [19c6d9896f](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46941085306): 5 tests passed; strict cooperative sleep cancel and timeout checks failed and motivated the supervisor extension. All 3 TLS negatives passed.

The a864e9c CPU control passed on both endpoints; its full suites failed only
a test's version-based timeout assumption and immediate locked-table cleanup.
The aaef793 full-JDK candidate corrected those fixture assumptions; its
[26ai suite passed](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949284587).
That full-JDK evidence is separate from the final reduced-runtime gates below.

At frozen source `8723100cd539c7a9436965e22eca53ec4a91cf4d`, both endpoint runners
used the unchanged product jlink module list for every JDBC worker. Full JDK17
was used only for tooling. No additional Java module was needed:

| Endpoint | Actual result | Public evidence |
|---|---|---|
| Oracle26ai Free23.26.4, TCP | 7/7 tests, 27.02 seconds | [Run46949964034](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949964034), [runtime evidence](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949964034/artifacts/15642418538) |
| Oracle19c ADB, TCPS PKCS12 | 8/8 tests, 40.73 seconds | [Run46949963733](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949963733), [runtime evidence](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46949963733/artifacts/15644351098) |
| Same19c endpoint, PEM | precision/metadata/observer test passed, 2.60 seconds | Same19c run |

The artifacts record source SHA, worker/driver SHA256, Java version and actual
module list. Both final CPU controls returned Cancelled/72000/vendor1013 and
reused the connection. Both final manual-transaction sleep deadlines required
supervisor recovery and reported Timeout/Broken/Unknown without fabricated
SQLState/vendor fields. Observer checks found no committed row. The 19c sleep
cooperative-cancel limitation and the three TLS negative codes above reproduced.
These Linux endpoint results do not certify every Oracle SQL type, native OS,
26ai TCPS, or all network/server configurations.
