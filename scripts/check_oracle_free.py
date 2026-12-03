#!/usr/bin/env python3
"""Run Oracle Free in a disposable x86_64 Linux Docker container."""
import hashlib
import json
import platform
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time
from maven_download import download_dependency

sys.dont_write_bytecode = True
from package_runtime import MODULES, clean_java_env

IMAGE = "container-registry.oracle.com/database/free@sha256:51836f712638fff7fd6d9cf8fe2d8cc91b3bd910aaad30292eb9c58935cbce5f"
DRIVER = "https://repo.maven.apache.org/maven2/com/oracle/database/jdbc/ojdbc17/23.26.4.0.0/ojdbc17-23.26.4.0.0.jar"
DIGEST = "2ba32dbf0a3a51f5690416c1225f26a5f9c190589bf9a23c8c1b54b9aaef167e"
ROOT = Path(__file__).resolve().parents[1]


def build_client_runtime(java_home, directory):
    destination = Path(directory) / "client-runtime"
    subprocess.run([str(Path(java_home) / "bin/jlink"), "--add-modules", ",".join(MODULES),
                    "--strip-debug", "--no-header-files", "--no-man-pages",
                    "--output", str(destination)], check=True, timeout=180, env=clean_java_env())
    return destination / "bin/java"


def write_evidence(name, server, image, java, jar):
    data = {
        "source_sha": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "worker_sha256": hashlib.sha256((ROOT / "target/worker/jdbc-worker.jar").read_bytes()).hexdigest(),
        "driver": "ojdbc17 23.26.4.0.0", "driver_sha256": hashlib.sha256(Path(jar).read_bytes()).hexdigest(),
        "server": server, "image": image, "os": platform.system(), "architecture": platform.machine(),
        "java_version": subprocess.run([str(java), "-version"], check=True, capture_output=True, text=True, env=clean_java_env()).stderr.splitlines()[0],
        "configured_modules": MODULES,
        "actual_modules": subprocess.check_output([str(java), "--list-modules"], text=True, env=clean_java_env()).splitlines(),
        "runtime_kind": "product-module-list jlink JRE", "actual_endpoint_suite": "pass",
        "run_id": os.environ.get("GITHUB_RUN_ID"),
    }
    resource = ROOT / "target/platform-evidence/oracle-resource.json"
    if resource.exists():
        data["callable_resource_observation"] = json.loads(resource.read_text())
    output = ROOT / "target/platform-evidence" / f"{name}.json"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(data, indent=2) + "\n")


def main():
    password = "DbAa3" + secrets.token_hex(18)
    env = dict(os.environ, ORACLE_PWD=password)
    if os.environ.get("GITHUB_ACTIONS") == "true":
        print(f"::add-mask::{password}", flush=True)
    name = "jdbc-free-" + secrets.token_hex(8)
    with tempfile.TemporaryDirectory(prefix="jdbc-oracle-") as directory:
        client_java = build_client_runtime(env["JAVA_HOME"], directory)
        jar = Path(directory, "ojdbc17.jar")
        jar.write_bytes(download_dependency(DRIVER))
        if hashlib.sha256(jar.read_bytes()).hexdigest() != DIGEST:
            raise ValueError("Oracle driver checksum mismatch")
        subprocess.run(["docker", "pull", IMAGE], check=True, timeout=600)
        try:
            subprocess.run(["docker", "run", "-d", "--name", name, "-p", "127.0.0.1::1521", "-e", "ORACLE_PWD", IMAGE], env=env, check=True)
            for _ in range(120):
                status = subprocess.check_output(["docker", "inspect", "-f", "{{.State.Health.Status}}", name], text=True).strip()
                if status == "healthy":
                    break
                time.sleep(5)
            else:
                raise RuntimeError("Oracle Free did not become healthy")
            # The temporary application user has only the permissions required by the test.
            sql = f"""whenever sqlerror exit failure
alter session set container=FREEPDB1;
create user jdbc_matrix identified by "{password}";
column matrix_ts new_value default_ts noprint
select default_tablespace matrix_ts from dba_users where username='JDBC_MATRIX';
alter user jdbc_matrix quota 10M on "&default_ts";
grant create session, create table to jdbc_matrix;
-- Test-only self-session statistics for cursor lifecycle evidence.
grant select on sys.v_$mystat to jdbc_matrix;
grant select on sys.v_$statname to jdbc_matrix;
create or replace function jdbc_matrix.JDBC_TEST_SLEEP(seconds number) return number authid definer as
begin
  sys.dbms_session.sleep(least(greatest(seconds, 0), 10));
  return 1;
end;
/
{(ROOT / "tests/fixtures/oracle_calls.sql").read_text()}
select banner_full from v$version;
exit
"""
            result = subprocess.run(["docker", "exec", "-i", name, "sqlplus", "-s", "/ as sysdba"], text=True, input=sql, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            print(result.stdout.replace(password, "[redacted]"))
            result.check_returncode()
            port = subprocess.check_output(["docker", "port", name, "1521/tcp"], text=True).strip().rsplit(":", 1)[1]
            env.update(JDBC_TEST_ORACLE_JAR=str(jar), JDBC_TEST_ORACLE_URL=f"jdbc:oracle:thin:@//127.0.0.1:{port}/FREEPDB1", JDBC_TEST_ORACLE_USER="jdbc_matrix", JDBC_TEST_ORACLE_PASSWORD=password, JDBC_TEST_JAVA=str(client_java), JDBC_TEST_WORKER=str(ROOT / "target/worker/jdbc-worker.jar"))
            subprocess.run(["cargo", "test", "--locked", "--test", "oracle", "--", "--ignored", "--test-threads=1", "--nocapture", "--skip", "oracle_tcps_negative"], env=env, cwd=ROOT, check=True, timeout=600)
            write_evidence("oracle-free-linux-x64", "Oracle26ai Free23.26.4", IMAGE, client_java, jar)
        finally:
            subprocess.run(["docker", "rm", "-f", name], stdout=subprocess.DEVNULL, check=False)


if __name__ == "__main__":
    main()
