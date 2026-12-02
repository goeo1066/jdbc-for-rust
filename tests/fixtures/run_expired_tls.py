#!/usr/bin/env python3
"""Run real pgJDBC expiration verification without changing an existing DB server.

The endpoint implements PostgreSQL's SSLRequest negotiation only. The expected
certificate rejection happens before authentication or any database operation.
Use an expired localhost certificate signed by JDBC_TEST_SSLROOTCERT's CA.
"""
import argparse
import os
import socket
import ssl
import struct
import subprocess
import threading
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cert', type=Path, required=True)
    parser.add_argument('--key', type=Path, required=True)
    args = parser.parse_args()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(args.cert, args.key)
    listener = socket.socket()
    listener.bind(('127.0.0.1', 0))
    listener.listen(1)
    listener.settimeout(30)
    port = listener.getsockname()[1]
    observed = []

    def serve():
        try:
            with listener.accept()[0] as connection:
                connection.settimeout(10)
                request = b''
                while len(request) < 8:
                    part = connection.recv(8 - len(request))
                    if not part:
                        raise RuntimeError('incomplete PostgreSQL SSLRequest')
                    request += part
                if request != struct.pack('!II', 8, 80877103):
                    raise RuntimeError('unexpected negotiation request')
                connection.sendall(b'S')
                try:
                    with context.wrap_socket(connection, server_side=True):
                        observed.append('unexpected-handshake-success')
                except ssl.SSLError:
                    observed.append('client-rejected-certificate')
        except Exception:
            observed.append('fixture-error')
        finally:
            listener.close()

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    environment = os.environ.copy()
    environment['JDBC_TEST_EXPIRED_URL'] = f'jdbc:postgresql://localhost:{port}/tls_fixture'
    result = subprocess.run(['cargo', 'test', '--test', 'tls_expired', '--', '--ignored'], env=environment)
    thread.join(timeout=11)
    if result.returncode or observed != ['client-rejected-certificate']:
        raise SystemExit('Expired-certificate fixture failed; see test outcome')
    print('Expired certificate rejected by pgJDBC before authentication')

if __name__ == '__main__':
    main()
