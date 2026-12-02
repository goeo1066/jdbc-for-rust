#!/usr/bin/env python3
"""Test a disposable Oracle Autonomous 19c Free instance over TCPS."""
import hashlib
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess as sp
import tempfile
import time
import urllib.request
from check_oracle_free import DIGEST, DRIVER, ROOT

IMAGE = "container-registry.oracle.com/database/adb-free@sha256:ce6c0f382de62571eab7112af026717882ba66f6fea44bfca27f6a178d10ba21"
WALLET = "/u01/app/oracle/wallets/tls_wallet"


def main():
    env = dict(os.environ)
    for key in ("ADMIN_PASSWORD", "WALLET_PASSWORD", "JDBC_TEST_ORACLE_TRUST_PASSWORD"):
        env[key] = "Db9a" + secrets.token_hex(10)
        if env.get("GITHUB_ACTIONS") == "true":
            print(f"::add-mask::{env[key]}", flush=True)
    name = "jdbc-adb19-" + secrets.token_hex(8)
    java = Path(env["JAVA_HOME"], "bin")
    with tempfile.TemporaryDirectory(prefix="adb-jdbc-") as directory:
        tmp = Path(directory)
        jar = tmp / "ojdbc17.jar"
        urllib.request.urlretrieve(DRIVER, jar)
        if hashlib.sha256(jar.read_bytes()).hexdigest() != DIGEST:
            raise ValueError("Oracle driver checksum mismatch")
        sp.run(["docker", "pull", IMAGE], check=True, timeout=900)
        try:
            # Oracle's ADB Free filesystem requires FUSE inside the disposable runner.
            sp.run(["docker", "run", "-d", "--name", name, "--hostname", "localhost", "--cap-add", "SYS_ADMIN", "--device", "/dev/fuse", "-p", "127.0.0.1::1522", "-e", "WORKLOAD_TYPE=ATP", "-e", "ADMIN_PASSWORD", "-e", "WALLET_PASSWORD", IMAGE], env=env, check=True)
            for _ in range(150):
                ready = sp.run(["docker", "exec", name, "test", "-s", WALLET + "/adb_container.cert"])
                if ready.returncode == 0:
                    result = sp.run(["docker","exec","-i","-e",f"TNS_ADMIN={WALLET}",name,"sqlplus","-s","/nolog"], input=f"whenever sqlerror exit failure\nconnect admin/{env['ADMIN_PASSWORD']}@myatp_low\nselect banner_full from v$version;\nexit\n",text=True,capture_output=True)
                    if result.returncode == 0 and "19c" in result.stdout:
                        print("Connected to Oracle Database 19c",flush=True)
                        break
                time.sleep(6)
            else:
                raise RuntimeError("Oracle 19c did not accept an authenticated SQL*Plus connection")
            sp.run(["docker","cp",f"{name}:{WALLET}/adb_container.cert",tmp/"ca.crt"],check=True)
            tns = sp.check_output(["docker","exec",name,"cat",WALLET+"/tnsnames.ora"],text=True)
            alias=re.search(r"(?ims)^\s*myatp_low_tls\s*=\s*(.*?)(?=^\w+\s*=|\Z)",tns)
            if not alias:raise ValueError("TLS alias missing in generated wallet")
            service=re.search(r"(?i)SERVICE_NAME\s*=\s*([^()\s]+)",alias.group(1))
            dn=re.search(r'(?i)ssl_server_cert_dn\s*=\s*"([^"]+)"',alias.group(1))
            if not service:raise ValueError("TLS service missing")
            print("Using the generated TLS service", service[1], "through the container listener on 1522",flush=True)
            sp.run(["openssl","x509","-in",tmp/"ca.crt","-noout","-subject","-issuer"],check=True)
            sp.run([java/"keytool","-importcert","-noprompt","-alias","test-adb","-file",tmp/"ca.crt","-keystore",tmp/"test.p12","-storetype","PKCS12","-storepass:env","JDBC_TEST_ORACLE_TRUST_PASSWORD"],env=env,check=True)
            port=sp.check_output(["docker","port",name,"1522/tcp"],text=True).strip().rsplit(":",1)[1]
            env.update(JDBC_TEST_ORACLE_JAR=str(jar),JDBC_TEST_ORACLE_URL=f"jdbc:oracle:thin:@tcps://localhost:{port}/{service[1]}",JDBC_TEST_ORACLE_USER="ADMIN",JDBC_TEST_ORACLE_PASSWORD=env["ADMIN_PASSWORD"],JDBC_TEST_ORACLE_TRUSTSTORE=str(tmp/"test.p12"),JDBC_TEST_JAVA=str(java/"java"),JDBC_TEST_WORKER=str(ROOT/"target/worker/jdbc-worker.jar"))
            if dn:env["JDBC_TEST_ORACLE_SERVER_DN"]=dn[1]
            sp.run(["cargo","test","--locked","--test","oracle","--","--ignored","--test-threads=1"],env=env,cwd=ROOT,check=True,timeout=600)
            # Exercise the same PEM-only profile supported by the desktop app.
            shutil.copyfile(tmp/"ca.crt",tmp/"trust.pem")
            env.pop("JDBC_TEST_ORACLE_TRUSTSTORE")
            env["JDBC_TEST_ORACLE_PEM"]=(tmp/"trust.pem").as_uri()
            sp.run(["cargo","test","--locked","--test","oracle","oracle_exact_types_metadata_and_observer_transactions","--","--ignored"],env=env,cwd=ROOT,check=True,timeout=600)
        finally:
            sp.run(["docker","rm","-f",name],check=False,stdout=sp.DEVNULL)


if __name__ == "__main__":
    main()
