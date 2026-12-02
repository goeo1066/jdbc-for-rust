# Platform validation evidence

Evidence is recorded by test layer and architecture. A workflow definition is not a passing run. `NOT RUN` never counts as support.

## Current recorded observations — 2026-12-03

Both native jobs passed at immutable commit
`3d1392a7cb98e174ba91c42267fedce4bdc77b9e` in
[run46935225583](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583).

| Test | macOS ARM64 | Windows x64 | Evidence |
|---|---|---|---|
| Verified Temurin17 archive and jlink runtime | PASS | PASS | SHA256-pinned17.0.21.1+2; native runtime package |
| Packaging boundary unit tests | PASS,7 tests | PASS,7 tests | Native CI |
| Rust→Java→pgJDBC functional integration | PASS,7 tests | PASS,7 tests | pgJDBC42.7.15; real PostgreSQL, TLS verify-full |
| SQLite native JDBC integration | PASS,4 tests | PASS,4 tests | Native extraction, Unicode DB filename, cancel/rollback |
| CA, hostname and expired-certificate rejection | PASS | PASS | Actual pgJDBC connection errors, not skipped tests |
| Transport fault and process cleanup | PASS | PASS | Deadline, EOF, malformed frames, force close and reaping |
| Windows worker without console window | Not applicable | PASS | Native GetConsoleWindow fixture, IPC retained |
| Unicode worker/driver and >260-character driver path | PASS | PASS | Real TLS query; Windows relative SQLite cwd preserved |
| Release bundle, empty cwd, no system Java in PATH, SELECT | PASS | PASS | Archive extraction and immutable inventory verified |
| Unicode runtime installation | PASS | UNSUPPORTED, observed failure | Java17 Windows launcher DLL lookup fails; ASCII/space install passes |
| Clean desktop with no Java installed | NOT RUN | NOT RUN | PATH isolation is not a clean desktop installation |
| Platform signing | NOT RUN | NOT RUN | Unsigned developer artifacts only |

## Automatic evidence output

Successful native CI emits `target/platform-evidence/<platform>.json` with native integration, runtime/driver/PG versions, manifest verification, archive extraction, Unicode relocation, empty cwd, and system-Java exclusion outcomes. Reports explicitly preserve `clean_machine_test: not_run` and signing status.

The packaging helper tests check archive traversal, ZIP symlinks, corrupted downloads, mutation detection before execution, missing DB environment failure, and JVM option sanitization. They do not mock the DB and claim SQL support.

## Required next gates

1. Download and launch the exact produced client artifact on each clean target desktop.
2. Complete GUI/IME and credential-store acceptance separately from library evidence.
3. Sign/notarize only when suitable credentials are explicitly configured; do not bypass OS trust controls.

CI triggers are push, pull request, and manual invocation. No daily checks or automatic modification schedules are configured.

### Windows path boundary regression

Native Windows execution exposed that Rust canonical paths use a `\\?\` prefix,
which Java NIO's `Path.of` rejects. Runtime paths now have two separate boundaries:
`java_path` remains a native `PathBuf` passed directly to `CreateProcess`, with
absolute verbatim spelling normalized for the Java launcher. The worker JAR
argument and driver JAR protocol fields use resolved Unicode Java paths. Drive
prefixes become `C:\...`; verbatim UNC prefixes become `\\server\share\...`.
Other device namespaces and trailing-dot/space components are explicitly rejected
rather than silently selecting a different file. Invalid Unicode is not replaced
lossily. Ordinary filesystem and access restrictions still apply.

`tests/platform_paths.rs` performs a real TLS query with a canonical Java
executable and Unicode/space-containing worker and driver JAR paths. The driver
path exceeds 260 characters; Java NIO handles that path independently of launcher
arguments. Java 17's Windows launcher uses an ANSI code page for JAR arguments.
When a worker path contains Unicode or exceeds 259 UTF-16 units, the runtime
passes only the ASCII filename and selects the worker parent through the OS wide
working-directory API. Worker basenames must be ASCII (`jdbc-worker.jar`); Unicode
driver basenames remain supported through UTF-8 JSON. Ordinary ASCII installs
preserve the original working directory. Plain relative SQLite filenames are
made absolute against that original directory; relative SQLite `file:` URIs
are rejected when this fallback is needed. Driver-specific file properties must
be absolute in that case. No unsafe FFI or short-name filesystem dependency is
introduced. The packaged-bundle check also
relocates the entire Java runtime under a Unicode/space path. UNC prefix mapping
has unit coverage; an actual network SMB share is not certified by that test.
Java17 remains responsible for converting long ordinary paths to its own native
Windows representation; unsupported device-path forms are not advertised.

### Alpha Windows runtime installation limitation

Actual native run46934935944 at38c3d13 confirmed that the pinned Java17 launcher
cannot locate java.dll when the runtime itself is installed in a path containing
characters outside the runner ANSI code page. The alpha therefore requires an
ASCII application/runtime installation folder, e.g. `C:\Apps\DBWorkbench` (spaces
are supported). The runtime rejects a non-ASCII executable path before connecting
to a database and explains relocation. Do not rename the Windows account, DB
files, or JDBC driver JARs. Their Unicode paths are separately exercised.

Native packaging now gates a fresh ASCII/space installation with no system Java
and an actual TLS SELECT. A separate Unicode-runtime probe records
`unsupported_observed_failure`; it is not counted as a successful Unicode install.
macOS retains the full Unicode relocation gate. A future wide-aware jpackage
worker launcher needs a separate API design for dynamic heap/frame arguments.
