#!/usr/bin/env python3
"""Test one locally installed PostgreSQL major using a temporary loopback cluster."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
from ci_native import PGJDBC_SHA256, PGJDBC_URL, PGJDBC_VERSION, tls_fixture
from package_runtime import download

ROOT = Path(__file__).resolve().parents[1]


def run(pg_bin, java, worker, driver, output):
    os.umask(0o077)
    version = subprocess.check_output([pg_bin / "postgres", "--version"], text=True).strip()
    head = subprocess.check_output(["git","rev-parse","HEAD"], cwd=ROOT,text=True).strip()
    with tempfile.TemporaryDirectory(prefix="jdbc-pg-") as temp:
        work=Path(temp)
        data=work / "data"
        password=secrets.token_urlsafe(36)
        pwfile=work / "password"
        pwfile.write_text(password+"\n")
        private = dict(os.environ)
        subprocess.run([pg_bin/"initdb", "-D", data, "-U", "jdbc_matrix", "--no-locale", "--encoding=UTF8", "--auth-local=trust", "--auth-host=scram-sha-256", "--pwfile", pwfile],check=True,stdout=subprocess.DEVNULL)
        pwfile.unlink()
        tls=tls_fixture(work)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1",0))
            port=reservation.getsockname()[1]
        def literal(path):
            return str(path).replace("\\","/").replace("'","''")
        with (data/"postgresql.conf").open("a") as f:
            f.write(f"\nlisten_addresses='127.0.0.1'\nport={port}\nunix_socket_directories=''\nssl=on\nssl_cert_file='{literal(tls/'server.crt')}'\nssl_key_file='{literal(tls/'server.key')}'\nlog_min_error_statement=panic\n")
        control=[pg_bin/"pg_ctl","-D",data,"-w","-t","60"]
        subprocess.run([*control,"-l",work/"server.log","start"],stdout=subprocess.DEVNULL,check=True,timeout=75)
        try:
            url=f"jdbc:postgresql://localhost:{port}/postgres"
            private.update(JDBC_TEST_URL=url,JDBC_TEST_MISMATCH_URL=url.replace("localhost","127.0.0.1"),
                JDBC_TEST_USER="jdbc_matrix",JDBC_TEST_PASSWORD=password,JDBC_TEST_DRIVER_JAR=str(driver),
                JDBC_TEST_JAVA=str(java),JDBC_TEST_WORKER=str(worker),JDBC_TEST_SSLROOTCERT=str(tls/"ca.crt"),
                JDBC_TEST_UNTRUSTED_CA=str(tls/"other-ca.crt"))
            subprocess.run(["cargo","test","--locked","--test","postgres","--test","tls","--","--ignored","--test-threads=1"],cwd=ROOT,env=private,check=True,timeout=900)
        finally:
            subprocess.run([*control,"-m","fast","stop"],stdout=subprocess.DEVNULL,check=True,timeout=75)
    report={"postgres":version,"jdbc_source":head,"postgres_suite":"pass","tls_suite":"pass",
            "driver_sha256":hashlib.sha256(driver.read_bytes()).hexdigest(),
            "worker_sha256":hashlib.sha256(worker.read_bytes()).hexdigest()}
    if output:
        output.parent.mkdir(parents=True,exist_ok=True)
        output.write_text(json.dumps(report,indent=2)+"\n",encoding="utf-8")
    print(json.dumps(report))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--pg-bin",type=Path,required=True,help="bin directory of the PostgreSQL version under test")
    p.add_argument("--java",type=Path,required=True)
    p.add_argument("--worker",type=Path,default=ROOT/"target/worker/jdbc-worker.jar")
    p.add_argument("--driver",type=Path,help="override the pinned pgJDBC JAR")
    p.add_argument("--report",type=Path)
    a=p.parse_args()
    jar=a.driver or download(PGJDBC_URL, ROOT/"target/drivers"/f"postgresql-{PGJDBC_VERSION}.jar", PGJDBC_SHA256)
    run(a.pg_bin.resolve(),a.java.resolve(),a.worker.resolve(),jar.resolve(),a.report)
