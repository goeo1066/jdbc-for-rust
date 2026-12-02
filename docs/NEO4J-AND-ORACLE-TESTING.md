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
The later OracleDDL boundary/state test awaits new endpoint runs.

[Oracle driver/JDK/database matrix](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/JDBC-getting-started.html)
and [Oracle value mapping](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/accessing-and-manipulating-Oracle-data.html)
provide driver selection guidance; Oracle's certification is separate from this
library's endpoint evidence. TCPS, LOBs, timezone vendor codes, PL/SQL and Oracle
cancellation require further dedicated coverage.
