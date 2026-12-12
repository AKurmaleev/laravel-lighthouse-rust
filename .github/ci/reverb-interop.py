"""Finite host-native Reverb/Pusher qualification; no Docker or shared services."""
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[2]


def checked(args, env, timeout=600):
    result = subprocess.run(args, cwd=ROOT, env=env, check=False, timeout=timeout,
                            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    print(result.stdout, flush=True)
    if result.returncode:
        raise RuntimeError(f"{args} exited {result.returncode}")
    return result.stdout


def cleanup_server(server, reader):
    """Attempt every owned cleanup step; callers must fail on returned errors."""
    errors = []
    if server is None:
        return errors
    try:
        if server.poll() is None:
            server.terminate()
    except OSError as error:
        errors.append(f"terminate: {error}")
    try:
        server.wait(timeout=10)
    except subprocess.TimeoutExpired:
        try:
            server.kill()
        except OSError as error:
            errors.append(f"kill: {error}")
        try:
            server.wait(timeout=10)
        except (OSError, subprocess.TimeoutExpired) as error:
            errors.append(f"wait: {error}")
    except OSError as error:
        errors.append(f"wait: {error}")
    if reader is not None:
        try:
            reader.join(timeout=5)
            if reader.is_alive():
                errors.append("server output reader did not terminate")
        except RuntimeError as error:
            errors.append(f"reader join: {error}")
    if server.stdout is not None:
        try:
            server.stdout.close()
        except OSError as error:
            errors.append(f"stdout close: {error}")
    return errors


def main():
    env = dict(os.environ)
    # The caller owns target/home caches; this runner owns only this empty app directory.
    with tempfile.TemporaryDirectory(prefix="lighthouse-reverb-") as directory:
        build = checked(["cargo", "build", "--locked", "--example", "reverb_fixture",
                         "--message-format=json"], env)
        artifacts = []
        for line in build.splitlines():
            try:
                item = json.loads(line)
            except json.JSONDecodeError:
                continue
            if item.get("reason") == "compiler-artifact" and item.get("target", {}).get("name") == "reverb_fixture" and item.get("executable"):
                artifacts.append(item["executable"])
        if len(set(artifacts)) != 1:
            raise RuntimeError("Expected exactly one Cargo-reported fixture executable")
        server_env = dict(env, APP_BASE_PATH=directory, APP_ENV="local", CACHE_STORE="memory",
                          SESSION_DRIVER="memory", QUEUE_CONNECTION="sync", BROADCAST_CONNECTION="discard",
                          DB_CONNECTION="sqlite", DB_DATABASE=":memory:", OTEL_SDK_DISABLED="true",
                          REVERB_APP_ID="p3", REVERB_APP_KEY="test-key",
                          REVERB_APP_SECRET="test-signing-material", NO_COLOR="1")
        server = None
        reader = None
        pending = queue.Queue(maxsize=256)
        try:
            server = subprocess.Popen([artifacts[0], "reverb:start", "--host=127.0.0.1", "--port=0"],
                                      cwd=directory, env=server_env, stdin=subprocess.DEVNULL,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                      text=True, encoding="utf-8", errors="replace", shell=False)
            print(json.dumps({"owned_server_pid": server.pid, "cwd": directory,
                              "cleanup_owner": "reverb-interop.py finally"}), flush=True)

            def collect():
                for line in server.stdout:
                    print("REVERB " + line, end="", flush=True)
                    try:
                        pending.put_nowait(line)
                    except queue.Full:
                        pass  # Diagnostics already captured; bounded readiness queue only.

            reader = threading.Thread(target=collect, daemon=True)
            reader.start()
            deadline = time.monotonic() + 30
            endpoint = None
            while time.monotonic() < deadline:
                if server.poll() is not None:
                    raise RuntimeError(f"Reverb exited during startup: {server.returncode}")
                try:
                    line = pending.get(timeout=.2)
                except queue.Empty:
                    continue
                found = re.search(r"ws://127\.0\.0\.1:(\d+)", line)
                if found:
                    endpoint = "http://127.0.0.1:" + found.group(1)
                    break
            if endpoint is None:
                raise TimeoutError("Native Reverb readiness exceeded 30 seconds")
            print(json.dumps({"owned_endpoint": endpoint}), flush=True)
            checked(["cargo", "test", "--locked", "--test", "subscriptions_native",
                     "real_native_reverb_delivers_queued_subscription", "--", "--ignored", "--exact",
                     "--test-threads=1"], dict(env, LIGHTHOUSE_REVERB_TEST_ENDPOINT=endpoint))
        finally:
            errors = cleanup_server(server, reader)
            if server is not None:
                print(json.dumps({"server_pid": server.pid, "waited": server.returncode is not None,
                                  "cleanup_errors": errors}), flush=True)
            if errors:
                raise RuntimeError("; ".join(errors))


if __name__ == "__main__":
    main()
