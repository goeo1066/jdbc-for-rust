# Native Java 17 runtime bundles

The Rust crate does not download or install a JRE during `cargo build`. Packaging is an explicit operation. Each bundle contains a Java 17 runtime image, the Java worker and Gson dependency, licenses, a Rust smoke executable, and a SHA-256 file manifest. JDBC drivers are user supplied and are not included in these runtime packages.

## Supported build hosts

| Build host | Runtime target | CI runner |
|---|---|---|
| Apple Silicon macOS | `aarch64-apple-darwin` | `macos-15` |
| Windows x64 with MSVC | `x86_64-pc-windows-msvc` | `windows-2025` |

Build natively. Neither cross-compilation nor a Linux JDBC test substitutes for native process, filesystem, and bundle execution. CI uses Rust 1.100.0 and Python 3.13; the helper scripts require Python 3.12+ for safe archive extraction.

## Reproduce packaging

```sh
python scripts/package_runtime.py fetch-jdk --cache target/toolchains
# Use the absolute JDK home printed above as <jdk-home>.
# Build the worker with this JDK on PATH / JAVA_HOME:
python scripts/build-worker.py
cargo build --locked --release --bin jdbc-smoke
python scripts/package_runtime.py build \
  --java-home '<jdk-home>' \
  --worker-dir target/worker \
  --smoke-binary target/release/jdbc-smoke \
  --output target/packages/macos-aarch64
```

On Windows the smoke binary ends in `.exe`; the script selects `java.exe` and `jlink.exe` automatically. Output directories must not already exist. The helper will not recursively overwrite an existing package. A failed new build removes only the output directory created by that invocation.

`--allow-unverified-jdk` is available for a local developer experiment. Such a bundle is marked `release_eligible_runtime: false`; do not describe it as a verified release JRE. Even a verified JRE does not establish full application release eligibility or signing.

## Provenance frozen 2026-12-03

Temurin **17.0.21.1+2** was the current Java 17 release returned by the official Adoptium API at verification. The API checksums were independently compared with the `.sha256.txt` files on the corresponding official GitHub release.

| Archive | SHA-256 |
|---|---|
| `OpenJDK17U-jdk_aarch64_mac_hotspot_17.0.21.1_2.tar.gz` | `2a88ccb044a8fb00957be93245da6357c11b55717511509d147cbcc5d93b2109` |
| `OpenJDK17U-jdk_x64_windows_hotspot_17.0.21.1_2.zip` | `eafba0944f777abdc74d5aad16049c9b5a1275b6ce99e2939ba9f7f3e6f08c87` |

Sources: [Adoptium Mac API](https://api.adoptium.net/v3/assets/latest/17/hotspot?architecture=aarch64&image_type=jdk&os=mac&vendor=eclipse), [Windows API](https://api.adoptium.net/v3/assets/latest/17/hotspot?architecture=x64&image_type=jdk&os=windows&vendor=eclipse), [fixed release](https://github.com/adoptium/temurin17-binaries/releases/tag/jdk-17.0.21.1%2B2).

The APIs above are the provenance of the decision, **not mutable download selectors used by CI**. Code pins the exact release URLs and checksums. Updating them requires a reviewed change, fresh native tests, and updated evidence; there is no scheduled maintenance workflow.

pgJDBC **42.7.15** is the CI driver baseline. It was downloaded independently from [Maven Central](https://repo.maven.apache.org/maven2/org/postgresql/postgresql/42.7.15/) and [pgJDBC's official download](https://jdbc.postgresql.org/download/postgresql-42.7.15.jar); the files matched byte-for-byte. Maven publishes SHA-1 (`b914f940d45e3a661e9faab38b0091f432b65c27`), which was also checked. The SHA-256 pin recorded from the matching official files is `9776fca62dfc84f312d5c1aff9791f6f3cf56d518a8eca4a3a8dca7a95ef8881`. This is disclosed rather than claiming Maven supplied a SHA-256 file.

## Runtime contents and modules

```text
bundle/
  bin/jdbc-smoke[.exe]
  runtime/bin/java[.exe]
  runtime/lib/...
  runtime/legal/...
  worker/jdbc-worker.jar
  worker/lib/gson-<version>.jar
  worker/THIRD_PARTY_NOTICES...
  licenses/
  manifest.json
```

`jlink` roots: `java.sql`, `java.naming`, `java.logging`, `java.management`, `java.security.jgss`, `jdk.crypto.ec`, `jdk.charsets`. Dependencies such as `java.base`, `java.xml`, and `java.transaction.xa` are included by jlink. This module profile targets the tested PostgreSQL path; it does not promise arbitrary JDBC drivers work. New driver paths must validate their module requirements.

The package preserves the jlink `legal` directory and Java distribution notices, plus the project's MIT license and worker notices. Temurin's distribution is GPLv2 with Classpath Exception; consult the actual licenses included in the downloaded distribution and retain required notices/source references. [Temurin licensing FAQ](https://adoptium.net/docs/faq/). Applications distributing this bundle must also carry their own dependencies' notices.

`manifest.json` records the Cargo package `version`, OS/architecture, source commit, Java version/vendor, pinned source archive, module roots, signing status, and all staged file hashes. Hashes detect accidental modifications; this unsigned manifest is not a publisher signature or an authenticity trust root.

## Verify without system Java

Provide these environment variables only to the **test executable** (never to a production worker command line):

- `JDBC_TEST_URL`, `JDBC_TEST_USER`, `JDBC_TEST_PASSWORD`
- `JDBC_TEST_DRIVER_JAR` (absolute path)

Then run:

```sh
python scripts/verify_bundle.py target/packages/macos-aarch64 \
  --report target/platform-evidence/local-bundle.json
```

The verifier checks the complete manifest, copies the bundle into a fresh path containing Korean and spaces, starts from an unrelated empty cwd, clears Java injection/home variables, and restricts PATH to a deliberately failing fake `java`. It supplies explicit bundled `JDBC_TEST_JAVA` and `JDBC_TEST_WORKER` paths to the Rust `jdbc-smoke` executable and requires a real database query to succeed. Missing credentials are a failure, not a skip. Driver-supplied stderr is not blindly printed because it may contain sensitive data.

Native CI also creates the ZIP, extracts it into a fresh directory, then performs this verification against the extracted artifact. ZIP modes are restored on Unix. A clean-machine installation test and distribution signing are separately reported as not performed; hiding Java from PATH does not establish either.

## Full native CI locally

```sh
python scripts/ci_native.py --pg-bin '<PostgreSQL bin directory>'
```

The script downloads the pinned JDK and driver, uses only a disposable `initdb` cluster on a free loopback port, generates a test CA/server certificate, enables TLS, runs Rust tests with ignored integration tests included, builds the release smoke binary, creates the runtime bundle, verifies relocation, and stops its own PostgreSQL cluster in `finally`. It never starts or edits an existing user database/service.

The database password is random per invocation; the temporary password file is removed after `initdb`. CI masks the password before child output. Private keys, DB files, and credentials are never uploaded. Only `target/platform-evidence` and the bundle ZIP are upload paths. Actual diagnostic strings must remain redacted by the runtime too.

## Signing and public distribution

Current generated bundles are labelled **unsigned developer artifacts**. They are not notarized macOS apps or signed Windows installers. The future client package owns `.app`/installer identity, nested Java signing, update policy, and clean-host installation tests. Do not equate a published source repository or successful archive upload with end-user release completion.

## Prerelease publication gate

A preview tag must be exactly `v` plus `[package].version` in the tagged
`Cargo.toml`. The publishing workflow waits for a successful native run at that
exact commit, downloads both archives from that single run, and checks each
embedded manifest against the tag, source commit, native target, verified runtime
flag and complete file inventory. A missing platform, stale package version,
mixed commit or modified file stops publication. `SHA256SUMS` remains the SHA-256
of the original, unchanged ZIP files. The gate does not make unsigned binaries
signed or claim that manual GUI/clean-machine tests ran.

Versions and tags are prepared on the reviewed release branch; rebuilding a
previous version's archive without recording the new version is not acceptable.

### macOS shared-install permissions

Only the new bundle staging tree is normalized: directories and runtime/smoke
executables are0755, ordinary files (including worker JARs and manifest) are0644.
Internal jlink legal-notice file links are materialized within staging before
archiving; links outside staging are rejected. Original JDKs, private build files
and credentials are never chmodded. Native CI checks archived child permissions
after ZIP extraction as well as file hashes and actual JDBC execution. The caller
controls permissions of the destination directory itself. Windows ACLs are unchanged.
