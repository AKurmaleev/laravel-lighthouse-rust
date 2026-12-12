"""Independent finite Linux proof harness, not the implementation under test."""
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
result = {'command': [sys.executable, '-B', '.github/ci/test_reverb_interop.py',
                      'ProcessTreeTests.test_timeout_cleans_tree_before_later_main_cleanup'],
          'source': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in
                     map(Path, ['.github/ci/reverb-interop.py', '.github/ci/test_reverb_interop.py',
                                '.github/ci/process_tree_fixture.py'])}, 'cleanup_errors': []}
child = None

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
        deadline = time.monotonic() + 30
        while os.waitid(os.P_PID, child.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is None:
            if time.monotonic() >= deadline:
                result['watchdog_timeout'] = True
                break
            time.sleep(.05)
finally:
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
