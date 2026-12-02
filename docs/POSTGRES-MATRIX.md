# PostgreSQL version checks

Run the same driver tests against each major release using `scripts/check_postgres_version.py`. Its only database input is a PostgreSQL executable directory. The script creates a new cluster under a temporary directory, binds it to loopback with a generated password, installs disposable test certificates, and stops the cluster on exit. It never connects to an existing database. Use the native CI workflow to validate Windows packaging and platform-specific startup alongside these database-version checks.

Build the worker first with `python scripts/build-worker.py`. For each PostgreSQL installation, run:

```sh
python scripts/check_postgres_version.py --pg-bin /path/to/postgres/bin --java /path/to/jdk/bin/java --report target/evidence/pg-major.json
```

The JSON report records the server version, JDBC source revision and hashes of the worker and driver. The default driver matches the pinned pgJDBC artifact used by native CI. The tests cover typed query results, parameters, result limits, transactions observed from another connection, cancellation, SQL errors, and TLS certificate and hostname verification. A report is written only after the tests pass. PostgreSQL's [version policy](https://www.postgresql.org/support/versioning/) identifies which server majors still receive updates from PostgreSQL.
