#!/usr/bin/env python3
"""Run scalar CQL on a disposable loopback-only Cassandra node and the reduced JRE."""
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

from package_runtime import MODULES, download

ROOT = Path(__file__).resolve().parents[1]
IMAGE = "docker.io/library/cassandra@sha256:382facc92234327c9b0396372e068a82e57af3ecc6bc791175abb9f21df70ac9"
VERSION = "5.0.5"
DRIVER = f"https://github.com/ing-bank/cassandra-jdbc-wrapper/releases/download/v{VERSION}/cassandra-jdbc-wrapper-{VERSION}-bundle.jar"
DIGEST = "2b34fa087d0b5fc22f4456fa14e73ac6a17cb4f6a902d8a1844180444adacbaa"


def main():
    name = "jdbc-cassandra-" + secrets.token_hex(8)
    jdk = Path(os.environ["JAVA_HOME"])
    with tempfile.TemporaryDirectory(prefix="cql-jdbc-") as directory:
        tmp = Path(directory)
        jar = download(DRIVER, tmp / "cassandra-bundle.jar", DIGEST)
        subprocess.run([jdk / "bin/jlink", "--add-modules", ",".join(MODULES),
                        "--strip-debug", "--no-header-files", "--no-man-pages",
                        "--output", tmp / "runtime"], check=True, timeout=180)
        subprocess.run(["docker", "pull", IMAGE], check=True, timeout=600)
        try:
            subprocess.run(["docker", "run", "--detach", "--name", name,
                            "-p", "127.0.0.1::9042", "-e", "MAX_HEAP_SIZE=768M",
                            "-e", "HEAP_NEWSIZE=128M", IMAGE], check=True)
            cql = ["docker", "exec", name, "cqlsh", "--request-timeout=10", "-e"]
            for _ in range(100):
                ready = subprocess.run([*cql, "SELECT release_version FROM system.local"],
                                       capture_output=True, text=True, timeout=30)
                if ready.returncode == 0 and "5.0.9" in ready.stdout:
                    break
                time.sleep(3)
            else:
                raise RuntimeError("Cassandra 5.0.9 did not become ready")
            fixture = [
                "CREATE KEYSPACE workbench WITH replication = {'class':'SimpleStrategy','replication_factor':1}",
                "CREATE TABLE workbench.notes (id int PRIMARY KEY, label text, amount bigint, missing text)",
                "INSERT INTO workbench.notes (id, label) VALUES (1, 'fixture')",
            ]
            for statement in fixture:
                subprocess.run([*cql, statement], check=True, timeout=40)
            port = subprocess.check_output(["docker", "port", name, "9042/tcp"], text=True).strip().rsplit(":", 1)[1]
            env = dict(os.environ,
                       JDBC_TEST_CASSANDRA_URL=f"jdbc:cassandra://127.0.0.1:{port}/workbench?localdatacenter=datacenter1",
                       JDBC_TEST_CASSANDRA_JAR=str(jar), JDBC_TEST_JAVA=str(tmp / "runtime/bin/java"),
                       JDBC_TEST_WORKER=str(ROOT / "target/worker/jdbc-worker.jar"))
            subprocess.run(["cargo", "test", "--locked", "--test", "cassandra", "--", "--ignored"],
                           cwd=ROOT, env=env, check=True, timeout=600)
        finally:
            subprocess.run(["docker", "rm", "-f", name], check=False, stdout=subprocess.DEVNULL)
    output = ROOT / "target/platform-evidence/cassandra-linux-x64.json"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps({"server": "Apache Cassandra 5.0.9", "image": IMAGE,
                                 "driver": VERSION, "driver_sha256": DIGEST, "reduced_java_17": "pass",
                                 "scalar_cql": "pass", "manual_transactions": "unsupported",
                                 "production_authentication_and_tls": "not_run"}, indent=2) + "\n")


if __name__ == "__main__":
    main()
