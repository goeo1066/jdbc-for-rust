#!/usr/bin/env python3
"""Test a disposable Oracle Autonomous 19c Free instance over TCPS."""
import hashlib
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess as sp
import sys
import tempfile
import time
from maven_download import download_dependency
sys.dont_write_bytecode = True
from check_oracle_free import DIGEST, DRIVER, ROOT, build_client_runtime, write_evidence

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
        client_java = build_client_runtime(env["JAVA_HOME"], tmp)
        jar = tmp / "ojdbc17.jar"
        jar.write_bytes(download_dependency(DRIVER))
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
            # A dedicated disposable schema runs every JDBC operation; ADMIN only provisions it.
            app_password = "App9a" + secrets.token_hex(12)
            if env.get("GITHUB_ACTIONS") == "true":
                print(f"::add-mask::{app_password}", flush=True)
            setup = f"""whenever sqlerror exit failure
connect admin/{env['ADMIN_PASSWORD']}@myatp_low
create user jdbc_matrix identified by "{app_password}";
grant create session, create table, create procedure to jdbc_matrix;
alter user jdbc_matrix quota 10M on data;
connect jdbc_matrix/{app_password}@myatp_low
create or replace function JDBC_TEST_SLEEP(seconds number) return number authid definer as
begin
  sys.dbms_session.sleep(least(greatest(seconds, 0), 10));
  return 1;
end;
/
{(ROOT / "tests/fixtures/oracle_calls.sql").read_text()}
select JDBC_TEST_SLEEP(0) from dual;
connect admin/{env['ADMIN_PASSWORD']}@myatp_low
revoke create procedure from jdbc_matrix;
exit
"""
            setup_result = sp.run(["docker", "exec", "-i", "-e", f"TNS_ADMIN={WALLET}", name, "sqlplus", "-s", "/nolog"], input=setup, text=True, capture_output=True, timeout=90)
            if setup_result.returncode:
                print(setup_result.stdout.replace(app_password, "[redacted]").replace(env["ADMIN_PASSWORD"], "[redacted]"))
            setup_result.check_returncode()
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
            # The negative store is valid PKCS12 with an unrelated self-signed trust anchor.
            sp.run([java/"keytool", "-genkeypair", "-alias", "unrelated", "-keyalg", "RSA", "-keysize", "2048", "-dname", "CN=unrelated.invalid", "-validity", "1", "-keystore", tmp/"wrong.p12", "-storetype", "PKCS12", "-storepass:env", "JDBC_TEST_ORACLE_TRUST_PASSWORD"], env=env, check=True, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
            env["JDBC_TEST_ORACLE_WRONG_TRUSTSTORE"] = str(tmp/"wrong.p12")
            port=sp.check_output(["docker","port",name,"1522/tcp"],text=True).strip().rsplit(":",1)[1]
            env.update(JDBC_TEST_ORACLE_JAR=str(jar),JDBC_TEST_ORACLE_URL=f"jdbc:oracle:thin:@tcps://localhost:{port}/{service[1]}",JDBC_TEST_ORACLE_USER="JDBC_MATRIX",JDBC_TEST_ORACLE_PASSWORD=app_password,JDBC_TEST_ORACLE_TRUSTSTORE=str(tmp/"test.p12"),JDBC_TEST_JAVA=str(client_java),JDBC_TEST_WORKER=str(ROOT/"target/worker/jdbc-worker.jar"))
            if dn:env["JDBC_TEST_ORACLE_SERVER_DN"]=dn[1]
            # In-band did not fix this endpoint. Keep the driver's default and record
            # the observed sleep behavior rather than claiming cancellation succeeded.
            env["JDBC_TEST_ORACLE_SLEEP_COOPERATIVE"] = "false"
            sp.run(["cargo","test","--locked","--test","oracle","--","--ignored","--test-threads=1","--nocapture"],env=env,cwd=ROOT,check=True,timeout=600)
            # Exercise the same PEM-only profile supported by the desktop app.
            shutil.copyfile(tmp/"ca.crt",tmp/"trust.pem")
            env.pop("JDBC_TEST_ORACLE_TRUSTSTORE")
            env["JDBC_TEST_ORACLE_PEM"]=(tmp/"trust.pem").as_uri()
            sp.run(["cargo","test","--locked","--test","oracle","oracle_exact_types_metadata_and_observer_transactions","--","--ignored"],env=env,cwd=ROOT,check=True,timeout=600)
            write_evidence("oracle-adb19-linux-x64", "Oracle19c ADB Free TCPS PKCS12+PEM", IMAGE, client_java, jar)
        finally:
            sp.run(["docker","rm","-f",name],check=False,stdout=sp.DEVNULL)


if __name__ == "__main__":
    main()
