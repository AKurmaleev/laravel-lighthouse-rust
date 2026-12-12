"""Independent finite Linux proof harness, not the implementation under test."""
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

if sys.platform != 'linux':
    raise SystemExit('Linux proof only')
root = Path.cwd()
evidence = root / 'process-proof'
temporary = root / 'process-proof-tmp'
if evidence.exists() or temporary.exists():
    raise SystemExit('Proof destinations must be absent')
evidence.mkdir()
temporary.mkdir()
result = {'command': [sys.executable, '-B', '.github/ci/test_reverb_interop.py'],
          'source': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in
                     map(Path, ['.github/ci/reverb-interop.py', '.github/ci/test_reverb_interop.py',
                                '.github/ci/process_tree_fixture.py'])}, 'cleanup_errors': []}
child = None
libc = ctypes.CDLL(None, use_errno=True)
if libc.prctl(36, 1, 0, 0, 0):
    raise OSError(ctypes.get_errno(), 'proof subreaper')

def interrupted(signum, frame):
    raise InterruptedError('Proof interrupted')
signal.signal(signal.SIGTERM, interrupted)

def members(group):
    rows = []
    for path in Path('/proc').glob('[0-9]*/stat'):
        try:
            fields = path.read_text().rsplit(')', 1)[1].split()
            if int(fields[2]) == group and int(fields[3]) == group:
                rows.append({'pid': int(path.parent.name), 'start': fields[19], 'state': fields[0]})
        except FileNotFoundError:
            pass
    return rows

try:
    with (evidence / 'test.log').open('wb') as output:
        child = subprocess.Popen(result['command'], stdin=subprocess.DEVNULL,
                                 stdout=output, stderr=subprocess.STDOUT, start_new_session=True,
                                 env=dict(os.environ, TMPDIR=str(temporary)), shell=False)
        fields = Path('/proc', str(child.pid), 'stat').read_text().rsplit(')', 1)[1].split()
        result['owned_group'] = {'pid': child.pid, 'start': fields[19], 'session': child.pid}
        deadline = time.monotonic() + 60
        while os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is None:
            if time.monotonic() >= deadline:
                result['watchdog_timeout'] = True
                break
            time.sleep(.05)
finally:
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, signal.SIG_IGN)
    if child is not None:
        # Never poll/reap the leader until the final group signal: its identity remains reserved.
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                fields = Path('/proc', str(child.pid), 'stat').read_text().rsplit(')', 1)[1].split()
                if fields[19] != result['owned_group']['start'] or os.getpgid(child.pid) != child.pid or os.getsid(child.pid) != child.pid:
                    raise RuntimeError('Group anchor changed')
                os.killpg(child.pid, sig)
            except OSError as error:
                result['cleanup_errors'].append(repr(error))
            time.sleep(.1)
        result['remaining_before_reap'] = members(child.pid)
        try:
            result['exit'] = child.wait(timeout=3)
        except (OSError, subprocess.TimeoutExpired) as error:
            result['cleanup_errors'].append(repr(error))
        result['live_after_kill'] = [p for p in result['remaining_before_reap'] if p['state'] != 'Z']
    # A broken implementation may have created nested sessions. Only synchronized
    # fixture records in this exclusive directory authorize these pidfd operations.
    fixtures = []
    for record in temporary.rglob('*.json'):
        item = json.loads(record.read_text())
        if set(('pid', 'start', 'role')).issubset(item):
            fixtures.append(item)
    for item in fixtures:
        try:
            descriptor = os.pidfd_open(item['pid'])
            try:
                fields = Path('/proc', str(item['pid']), 'stat').read_text().rsplit(')', 1)[1].split()
                if fields[19] == item['start']:
                    signal.pidfd_send_signal(descriptor, signal.SIGKILL)
            finally:
                os.close(descriptor)
        except (FileNotFoundError, ProcessLookupError):
            pass
    deadline = time.monotonic() + 3
    while fixtures and time.monotonic() < deadline:
        remaining = []
        for item in fixtures:
            try:
                os.waitpid(item['pid'], os.WNOHANG)
            except ChildProcessError:
                pass
            try:
                fields = Path('/proc', str(item['pid']), 'stat').read_text().rsplit(')', 1)[1].split()
                if fields[19] == item['start']:
                    remaining.append(item)
            except FileNotFoundError:
                pass
        fixtures = remaining
        time.sleep(.02)
    result['fixture_remaining'] = fixtures
    if fixtures:
        result['cleanup_errors'].append('Recorded fixture identities remain')
    try:
        shutil.rmtree(temporary)
    except OSError as error:
        result['cleanup_errors'].append(repr(error))
    result['temporary_absent'] = not temporary.exists()
    (evidence / 'result.json').write_text(json.dumps(result, indent=2))
print(json.dumps(result), flush=True)
if result.get('watchdog_timeout') or result.get('live_after_kill') or result['cleanup_errors']:
    raise SystemExit(124)
raise SystemExit(result['exit'])
