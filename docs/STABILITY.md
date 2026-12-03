# PostgreSQL endurance result

One frozen Rust executable and worker ran for 13,200 seconds on Apple Silicon macOS against a disposable PostgreSQL 19.0 server, using pgJDBC 42.7.13 and Temurin 17.0.21.1+2. The release uses a later worker and driver in its separate compatibility matrix. The source and both binary hashes are recorded in the [machine-readable result](evidence/postgres-soak-13200.json).

| Measurement | Observed |
|---|---:|
| Completed iterations | 88,936 |
| Unexpected errors | 0 |
| Explicit query cancellations | 4,446 |
| Largest observed cancellation latency | 605 ms |
| Worker recycling operations | 889 |
| Resource samples | 1,271 |
| Maximum child processes | 2 |
| Peak Rust supervisor RSS | 7.1 MiB |
| Peak combined child RSS | 429.5 MiB |

Each iteration exercised real typed values, bounded result pages, visibility across two sessions and recovery after an intentionally invalid SQL statement. Every twentieth iteration cancelled a PostgreSQL sleep. Every hundredth iteration recycled a worker, alternating graceful closure with termination during a query. Median combined worker RSS by successive half-hour windows was 358.9, 353.1, 353.5, 356.9, 352.2, 358.6, 361.7 and 361.2 MiB. The final window covers ten minutes.

A separate observer sampled the isolated server during the closing portion of the test. After the workload exited successfully, its table was gone and no session was idle in a transaction. One other client backend was visible in that immediate sample. A later check of the same database at about 00:56 UTC on December 3 found zero other client backends. The observer did not attribute each individual socket or count the driver's internal statement objects.

Reproduce the workload on a disposable PostgreSQL fixture with the connection settings in [the validation guide](VALIDATION.md).

```sh
cargo run --locked --bin jdbc-soak -- --duration-seconds 13200
```
