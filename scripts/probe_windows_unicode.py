#!/usr/bin/env python3
"""Isolated research: no production support claim or system configuration changes."""
import hashlib
import json
import os
from pathlib import Path
import queue
import re
import shutil
import struct
import subprocess
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
STATE = ROOT / 'target' / 'unicode-probe'
MAX_FRAME = 65536


def call(argv, **kwargs):
    return subprocess.run(list(map(str, argv)), check=True, timeout=180, **kwargs)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def clean_env():
    result = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'USERPROFILE') if k in os.environ}
    empty = STATE / 'no-system-java'
    empty.mkdir(exist_ok=True)
    result['PATH'] = str(empty)
    return result


def patch_manifest(executable, mt):
    original = STATE / 'original.manifest'
    modified = STATE / 'utf8.manifest'
    before = sha(executable)
    call([mt, '-nologo', f'-inputresource:{executable};#1', f'-out:{original}'], capture_output=True)
    content = original.read_text(encoding='utf-8-sig')
    element = '<activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>'
    content, count = re.subn(r'(</(?:[A-Za-z0-9_]+:)?windowsSettings>)', element + r'\1', content, count=1)
    if count != 1:
        raise RuntimeError('Original Java manifest has no windowsSettings node')
    modified.write_text(content, encoding='utf-8')
    call([mt, '-nologo', '-manifest', modified, f'-outputresource:{executable};#1'], capture_output=True)
    return {'before_sha256': before, 'after_sha256': sha(executable), 'manifest_sha256': sha(modified), 'vendor_signature': 'modified executable; no vendor signature claim'}


class Wire:
    def __init__(self, command):
        self.process = subprocess.Popen(list(map(str, command)), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=clean_env(), cwd=STATE, creationflags=subprocess.CREATE_NO_WINDOW)
        self.responses = queue.Queue()
        self.next_id = 0
        def reader():
            try:
                while True:
                    header = self.process.stdout.read(4)
                    if len(header) != 4:
                        raise RuntimeError('worker EOF')
                    size = struct.unpack('>I', header)[0]
                    if not 0 < size <= MAX_FRAME:
                        raise RuntimeError('frame budget')
                    data = self.process.stdout.read(size)
                    if len(data) != size:
                        raise RuntimeError('truncated frame')
                    self.responses.put(json.loads(data))
            except Exception as error:
                self.responses.put(error)
        threading.Thread(target=reader, daemon=True).start()

    def receive(self, timeout=15):
        value = self.responses.get(timeout=timeout)
        if isinstance(value, Exception):
            raise RuntimeError(str(value))
        return value

    def request(self, op, body):
        self.next_id += 1
        data = json.dumps({'version': 1, 'id': str(self.next_id), 'op': op, 'body': body}, ensure_ascii=False).encode()
        self.process.stdin.write(struct.pack('>I', len(data)) + data)
        self.process.stdin.flush()
        return self.receive()

    def kill(self):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(timeout=10)


def exercise(command):
    worker = Wire(command)
    try:
        hello = worker.receive()
        assert hello['kind'] == 'hello' and hello['max_frame_bytes'] == MAX_FRAME
        properties = {name: os.environ[key] for name, key in [('user', 'JDBC_TEST_USER'), ('password', 'JDBC_TEST_PASSWORD')]}
        properties.update(sslmode='verify-full', sslrootcert=os.environ['JDBC_TEST_SSLROOTCERT'])
        reply = worker.request('connect', {'driver_jars': [os.environ['JDBC_TEST_DRIVER_JAR']], 'driver_class': 'org.postgresql.Driver', 'url': os.environ['JDBC_TEST_URL'], 'properties': properties, 'connect_timeout_ms': 10000})
        assert reply.get('ok') is True, 'connect failed (diagnostics withheld)'
        options = dict(page_rows=10, row_limit=10, fetch_size=10, query_timeout_ms=1000, max_cell_bytes=4096, max_page_bytes=16384)
        reply = worker.request('execute', {'sql': 'SELECT 1', 'parameters': [], **options})
        assert reply.get('ok') is True, 'SELECT failed (diagnostics withheld)'
        body = reply['body']
        assert body['page']['rows'][0][0]['value'] == 1
        if body['page'].get('has_more'):
            assert worker.request('close_result', {'result_id': body['result_id']}).get('ok') is True
        options['query_timeout_ms'] = 100
        started = time.monotonic()
        timed = worker.request('execute', {'sql': 'SELECT pg_sleep(5)', 'parameters': [], **options})
        assert timed.get('ok') is False and timed['error']['kind'] == 'timeout' and timed['error']['sql_state'] == '57014' and time.monotonic() - started < 3, 'deadline not enforced'
        assert worker.request('close', {'policy': 'rollback_pending'}).get('ok') is True
        worker.process.stdin.close()
        worker.process.wait(timeout=10)
        assert worker.process.returncode == 0
        return {'select_one': 'pass', 'custom_frame_65536': 'pass', 'query_deadline': 'pass', 'graceful_exit': 'pass'}
    finally:
        worker.kill()


def measured(name, command):
    try:
        return {'status': 'pass', **exercise(command)}
    except Exception as error:
        return {'status': 'fail', 'error_class': type(error).__name__, 'probe_error': str(error)[:200], 'note': 'worker diagnostics intentionally withheld'}


def main():
    if os.name != 'nt':
        raise RuntimeError('native Windows required')
    STATE.mkdir(parents=True, exist_ok=False)
    jdk = Path(os.environ['JDBC_TEST_JAVA']).parent.parent
    bundle = ROOT / 'target' / 'packages' / 'windows-x86_64'
    if not bundle.is_dir():
        bundle = ROOT / 'target' / 'packages' / 'x86_64-pc-windows-msvc'
    original = STATE / 'ASCII app with spaces'
    shutil.copytree(bundle, original)
    mt = sorted(Path(os.environ.get('ProgramFiles(x86)', r'C:\Program Files (x86)')).glob('Windows Kits/10/bin/*/x64/mt.exe'))[-1]
    report = {'research_only': True, 'system_configuration_changed': False, 'baseline_bundle_bytes': sum(p.stat().st_size for p in original.rglob('*') if p.is_file())}
    report['baseline_java_worker_bytes'] = sum(p.stat().st_size for folder in ('runtime', 'worker') for p in (original/folder).rglob('*') if p.is_file())
    report['manifest_patch'] = patch_manifest(original / 'runtime/bin/java.exe', mt)
    acp_source = STATE/'acp.rs'
    acp_source.write_text('#[link(name="kernel32")] unsafe extern "system" { fn GetACP() -> u32; } fn main() { println!("{}", unsafe { GetACP() }); }')
    acp = STATE/'acp.exe'
    call(['rustc', '--edition=2024', acp_source, '-o', acp], capture_output=True)
    report['original_process_acp'] = subprocess.check_output([acp], text=True).strip()
    call([mt, '-nologo', '-manifest', STATE/'utf8.manifest', f'-outputresource:{acp};#1'], capture_output=True)
    report['manifest_process_acp'] = subprocess.check_output([acp], text=True).strip()

    unicode_copy = STATE / '한글 사용자 폴더' / 'JDBC app with spaces'
    shutil.copytree(original, unicode_copy)
    emoji_copy = STATE / 'emoji 😀 installation' / 'JDBC app with spaces'
    shutil.copytree(original, emoji_copy)
    output = ROOT/'target/platform-evidence/windows-unicode-research.json'
    def checkpoint():
        output.write_text(json.dumps(report, indent=2)+'\n')
    checkpoint()
    print('Native process ACP:', report['original_process_acp'], '=>', report['manifest_process_acp'], flush=True)
    for name, path in [('manifest_ascii', original), ('manifest_unicode', unicode_copy), ('manifest_emoji', emoji_copy)]:
        diagnostic = subprocess.run([str(path/'runtime/bin/java.exe'), '-XshowSettings:properties', '-version'], env=clean_env(), cwd=STATE, stdin=subprocess.DEVNULL, capture_output=True, timeout=20, creationflags=subprocess.CREATE_NO_WINDOW)
        report[name+'_launcher_only'] = {'exit_code': diagnostic.returncode, 'diagnostics_without_credentials': diagnostic.stderr.decode('utf-8', errors='replace')[-4000:]}
        report[name] = measured(name, [path/'runtime/bin/java.exe', '-Xmx64m', '-jar', path/'worker/jdbc-worker.jar', str(MAX_FRAME)])
        checkpoint()
    image_dir = STATE / 'jpackage-output'
    call([jdk/'bin/jpackage.exe', '--type', 'app-image', '--name', 'JdbcWorker', '--input', ROOT/'target/worker', '--main-jar', 'jdbc-worker.jar', '--main-class', 'JdbcWorker', '--runtime-image', bundle/'runtime', '--java-options', '-Xmx64m', '--win-console', '--dest', image_dir], capture_output=True)
    image = STATE / '한글 jpackage'
    shutil.copytree(image_dir/'JdbcWorker', image)
    diagnostic = subprocess.run([str(image/'JdbcWorker.exe'), str(MAX_FRAME)], env=clean_env(), cwd=STATE, stdin=subprocess.DEVNULL, capture_output=True, timeout=20, creationflags=subprocess.CREATE_NO_WINDOW)
    report['jpackage_launcher_only'] = {'exit_code': diagnostic.returncode, 'diagnostics_without_credentials': diagnostic.stderr.decode('utf-8', errors='replace')[-2000:]}
    report['jpackage_unicode'] = measured('jpackage_unicode', [image/'JdbcWorker.exe', str(MAX_FRAME)])
    report['jpackage_bytes'] = sum(p.stat().st_size for p in image.rglob('*') if p.is_file())
    output = ROOT/'target/platform-evidence/windows-unicode-research.json'
    output.write_text(json.dumps(report, indent=2)+'\n')
    print(json.dumps(report, indent=2))
    if report['manifest_unicode']['status'] != 'pass' and report['jpackage_unicode']['status'] != 'pass':
        raise RuntimeError('Neither Unicode launcher candidate passed actual JDBC tests')

if __name__ == '__main__':
    main()
