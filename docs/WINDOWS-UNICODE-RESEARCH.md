# Windows Unicode launcher research (not production support)

## 1. Goal and verification

Preserve the accepted alpha ASCII installation behavior while investigating full
Unicode runtime installation without 8.3 names, drive mappings, system locale
changes or registry changes. A candidate must run actual JDBC TLS SELECT1, custom
frame size, query timeout with SQLState57014, graceful close, bounded forced
exit/reaping, ASCII compatibility, no extra console, and unchanged secret handling.
Final SDK/package integration and orphan checks remain required after a first
successful worker-level probe. A partial probe is not release acceptance.

## 2. Candidate design

A native Windows-only workflow first executes the existing full baseline CI. It
then copies that verified runtime into isolated ASCII/space and Korean/emoji
folders and compares:

- Unmodified JDK-provided `jpackage --type app-image`, same reduced runtime and
  worker JAR. This may spawn a native launcher child and changes JVM/app argument
  handling, so dynamic heap/frame settings and kill behavior need extra review.
- The original jlink `java.exe` with only its embedded application manifest
  extended using Windows SDK mt.exe with `activeCodePage=UTF-8`. This changes the
  executable resource, not the JVM code or user system configuration. Retain
  original and modified SHA256, original manifest and updated manifest. Do not
  claim the modified file retains vendor Authenticode trust. A shipping candidate
  needs explicit provenance, license review, our own signing policy, and repeated
  verification whenever the pinned JDK changes. Minimum Windows1903 is required.

Both tests send credentials only through framed stdin, suppress worker stderr,
use CREATE_NO_WINDOW and bound startup/operation/exit waits. Sources and production
API remain unchanged in the first probe. The application still uses the approved
ASCII-only alpha until a reviewed integration candidate passes every gate.

## 3. Primary references and reconciliation

- [Oracle JDK17 jpackage options](https://docs.oracle.com/en/java/javase/17/docs/specs/man/jpackage.html): platform-native app-image and supplied runtime inputs.
- [OpenJDK17 Windows launcher](https://github.com/openjdk/jdk17u/blob/master/src/jdk.jpackage/windows/native/applauncher/WinLauncher.cpp): wide DLL loading and restart job-object behavior require actual process testing.
- [OpenJDK17 JVM launcher](https://github.com/openjdk/jdk17u/blob/master/src/jdk.jpackage/share/native/applauncher/JvmLauncher.cpp): arguments still pass through toACP, so wide entry points alone are insufficient evidence.
- [Microsoft process UTF-8 code page](https://learn.microsoft.com/en-us/windows/apps/design/globalizing/use-utf8-code-page): application-scoped manifest option supported from Windows1903, without a system-locale change.
- [Microsoft mt.exe](https://learn.microsoft.com/en-us/windows/win32/sbscs/mt-exe): manifest extraction and resource update mechanisms.

The first-stage1 requirement is not weakened if either prototype fails. Existing
alpha limitation evidence and all production gates remain independent.
