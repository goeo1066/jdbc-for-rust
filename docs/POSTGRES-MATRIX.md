# PostgreSQL version checks

Run the same driver tests against each major release using `scripts/check_postgres_version.py`. Its only database input is a PostgreSQL executable directory. The script creates a new cluster under a temporary directory, binds it to loopback with a generated password, installs disposable test certificates, and stops the cluster on exit. It never connects to an existing database. Use the native CI workflow to validate Windows packaging and platform-specific startup alongside these database-version checks.

Build the worker first with `python scripts/build-worker.py`. For each PostgreSQL installation, run:

```sh
python scripts/check_postgres_version.py --pg-bin /path/to/postgres/bin --java /path/to/jdk/bin/java --report target/evidence/pg-major.json
```

The JSON report records the server version, JDBC source revision and hashes of the worker and driver. The default driver matches the pinned pgJDBC artifact used by native CI. The tests cover typed query results, parameters, result limits, transactions observed from another connection, cancellation, SQL errors, and TLS certificate and hostname verification. A report is written only after the tests pass. PostgreSQL's [version policy](https://www.postgresql.org/support/versioning/) identifies which server majors still receive updates from PostgreSQL.

The completed ten-version final-candidate evidence is in
[POSTGRES-VERSIONS.md](POSTGRES-VERSIONS.md). Do not treat a version policy or an
installed binary as a passed test. For repeatable verification, pin both inputs:

```sh
python scripts/check_postgres_version.py --pg-bin /path/to/postgres/bin --java /path/to/java --worker /path/to/frozen/jdbc-worker.jar --driver /path/to/postgresql.jar --expected-source FULL_COMMIT_SHA --expected-worker-sha256 WORKER_SHA256 --report target/evidence/postgres.json
```

Expected-source mode requires a clean checkout. Reports include host, Java
version, source/driver/worker hashes and elapsed time. The script reuses native
CI's pg_control helper (file-backed output avoids Windows inherited-pipe hangs)
and workspace temporary-directory ACL handling. This script cleanup is separate
from the frozen ten-version run, which used the earlier script at0bf1846.

Refactored-script validation: PostgreSQL19.0 ran seven JDBC tests and one TLS
test successfully in110.75s at source`80b162e5182102e573823c67ca7a693dece6912a` with
the earlier frozen worker checksum. Expected-source and expected-worker guards
passed, the checkout stayed clean and the disposable cluster stopped. This is
a separate script regression, not a replacement identity for the ten-version
0bf1846 evidence. Windows-specific execution of this refactored helper remains
separate from reusing native CI's tested ACL/control implementation.
