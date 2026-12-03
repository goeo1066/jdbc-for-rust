# Graph JDBC and Oracle endpoint validation

## Neo4j test scope

The tested path uses the official Neo4j JDBC **full-bundle**, with
`enableSQLTranslation=true` explicitly in ConnectOptions.properties. The ordinary
bundle does not provide the default SQL translator. Existing `Session::execute`
retains single-SQL parsing; this does not expose arbitrary Cypher execution.
Graph node/relationship/path values are not converted silently into strings.
Select scalar properties through SQL projections. Graph visualization and native
Cypher grammar/types are separate future work.

Official references: [JDBC manual](https://neo4j.com/docs/jdbc-manual/current/),
[distribution](https://neo4j.com/docs/jdbc-manual/current/distribution/),
[configuration](https://neo4j.com/docs/jdbc-manual/current/configuration/).
The JDBC manual requires client Java17 and server5.5 or newer. This project's
actual evidence covers only Community5.26.0 and full-bundle6.15.1 on macOS ARM64.

## Reproduce the isolated server

Download from official origins into a private test directory (never the product
bundle or Git repository):

| Artifact | Official URL | SHA-256 |
|---|---|---|
| Community5.26.0 tar | https://dist.neo4j.org/neo4j-community-5.26.0-unix.tar.gz | `ad8ac3398606145502b8f489530bbd39333707ae4668156af16b6086b5b037d7` |
| JDBC full-bundle6.15.1 | https://repo.maven.apache.org/maven2/org/neo4j/neo4j-jdbc-full-bundle/6.15.1/neo4j-jdbc-full-bundle-6.15.1.jar | `ac5292a6e10341b34d2a6338a1cd36c4f8eba537303fa3b8df051ad3ec5cfadc` |

The server hash was also compared with the official `.tar.gz.sha256` file.
Extract with safe path filtering. Preserve all included LICENSE/NOTICE files;
server/JAR redistribution is not part of this test or the Rust MIT license.
Run with JAVA_HOME pointing at Java17. Use an unused loopback port, fresh data
folder and this test-only configuration:

```properties
server.default_listen_address=127.0.0.1
server.default_advertised_address=localhost
server.bolt.enabled=true
server.bolt.listen_address=127.0.0.1:57687
server.bolt.advertised_address=localhost:57687
server.http.enabled=false
server.https.enabled=false
dbms.security.auth_enabled=false
server.memory.heap.initial_size=256m
server.memory.heap.max_size=512m
server.memory.pagecache.size=128m
```

This auth-disabled configuration is exclusively for a disposable loopback test;
it is not an application connection default. Use normal credentials for an
existing server. Start `bin/neo4j console` and wait for the Bolt listener before
running tests. Stop that specific server process when finished.

Set JDBC_TEST_JAVA, JDBC_TEST_WORKER and:

- JDBC_TEST_NEO4J_JAR: absolute full-bundle path
- JDBC_TEST_NEO4J_URL: `jdbc:neo4j://127.0.0.1:57687/neo4j`
- JDBC_TEST_NEO4J_USER/PASSWORD: optional for an authenticated test server

Run `cargo test --test neo4j -- --ignored --test-threads=1`. It creates only a
randomly named test label and removes its nodes on successful completion. An
interrupted run can leave those fixtures in the disposable test database.
Cold initialization on a loaded host exceeded10seconds; the suite uses a bounded
60second connect timeout. This is no responsiveness guarantee.

The tested Neo4j driver does not implement `Statement.cancel()`. Keep its
cancellation capability Unknown until an explicit supported path is available;
force-close remains the process isolation escape hatch. Query-timeout and TLS
coverage are pending. `getMoreResults()` retains close-current-result semantics;
optional large update count falls back to the driver's reported int count.
Counts beyond that driver's range are not certified by this suite.

## Oracle19c/26ai opt-in suite

Supply JDBC_TEST_ORACLE_JAR (appropriate Thin artifact for Java17),
JDBC_TEST_ORACLE_URL, JDBC_TEST_ORACLE_USER and JDBC_TEST_ORACLE_PASSWORD in the
test process, plus the shared Java/worker variables. The worker receives secrets
only through stdin. The account needs CREATE TABLE and access to its own
randomly named table. Run separately against each server:

`cargo test --test oracle -- --ignored --test-threads=1`

The test checks NUMBER precision, NULL, timestamp, independent observer commit
and rollback, and column metadata. Setup/cleanup DDL runs outside the tested
manual transaction. Panic cleanup attempts rollback, closes the writer and
drops its own table. A killed process can leave the disposable table behind.
The original suite has now passed parent-run Oracle19c ADB TCPS and26ai Free
Linux/Java17 endpoints with ojdbc17 23.26.4.0.0; see COMPATIBILITY run links.
OracleDDL boundary/state tests also passed at ecb20fd in runs46933801148(19c)
and46933801167(26ai); see the source-specific compatibility links.

[Oracle driver/JDK/database matrix](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/JDBC-getting-started.html)
and [Oracle value mapping](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/accessing-and-manipulating-Oracle-data.html)
provide driver selection guidance; Oracle's certification is separate from this
library's endpoint evidence. TCPS on26ai, broad LOB families, timezone vendor codes and product PL/SQL
execution remain unverified. Small binary BLOB and conditional cancellation
coverage are recorded in the operational gates below.

## Dedicated native CI

`.github/workflows/neo4j.yml` runs `scripts/ci_neo4j.py` separately from the
PostgreSQL/SQLite suite. It downloads checksum-pinned server and driver artifacts,
starts only a disposable loopback listener, executes the real scalar SQL suite,
and terminates its own server process tree. macOS ARM64 and Windows x64 each
produce an evidence JSON only after successful execution. Source changes and
manual dispatch trigger checks; no scheduled maintenance job is installed.

The Windows5.26.0 archive is pinned to SHA-256
`ea9c98111b72310dab8ae00b7ae4d43df59a1ea82a490579b886bffb3e30de8f`,
verified against the [official checksum](https://dist.neo4j.org/neo4j-community-5.26.0-windows.zip.sha256).
The server runs with the documented console entry point, without installing a
Windows service. [Windows installation](https://neo4j.com/docs/operations-manual/current/installation/windows/)

Local script validation passed the real Neo4j suite in80.80seconds on the loaded
macOS host. The scalar suite subsequently passed on macOS ARM64 and Windows x64
in run46933478799, at that run's source revision.
This still does not claim native Cypher, graph visualization, Neo4j TLS or
cooperative cancellation support.

## Additional Oracle operational gates (actual reduced-JRE pass)

The extended suite adds prepared Unicode VARCHAR2/RAW/BLOB values, bounded pages
and fetch, text/binary cap failures with reuse, explicit cancellation versus
query timeout, and forced-close Broken/Unknown outcomes. Fixture setup creates
a schema-owned JDBC_TEST_SLEEP(number) function that sleeps at most10seconds;
this is not a product PL/SQL execution feature. The ADB fixture provisions a
dedicated JDBC_MATRIX user and revokes CREATE PROCEDURE after installing the
function. Application tests no longer execute as ADMIN.

The19c-only negative suite uses a valid but unrelated PKCS12 truststore, an
incorrect full certificate DN, and trusted CN=localhost accessed by127.0.0.1
with full-DN override removed. Each failed connect must preserve SQLState and
vendor code without revealing password values. A positive connection follows.
The26ai fixture skips that named TCPS test because it exposes only plain TCP;
this skip must never be presented as26ai TLS verification.

Use the repository fixture scripts to install the sleep function safely. For an
external disposable endpoint, install an equivalent bounded function in the
test schema explicitly; absent fixture setup is a failure, not a passing skip.
The negative test additionally requires JDBC_TEST_ORACLE_WRONG_TRUSTSTORE and
the correct trust/password variables. Use `--skip oracle_tcps_negative` only
for non-TCPS endpoint suites and state that TLS was not exercised.

Oracle runs through the aaef793 candidate use the full JDK17 client executable.
Those results must not be presented as reduced-product-JRE certification. The
new fixture candidate instead uses jlink with the unchanged product module list
for every JDBC worker, retaining the full JDK only for build/keytool tooling.
Its success-only platform-evidence JSON records source, driver/worker hashes,
Java version and actual modules. At source8723100, the19c suite passed8 PKCS12
tests plus1 PEM test, and26ai passed7 tests with this reduced runtime. See
[operational scope and exact run/artifact links](ORACLE-OPERATIONS.md).
