"""Run the release benchmark with a managed gx10 tunnel and minute progress."""

import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

from harness.tunnel import Tunnel

ROOT = Path(__file__).resolve().parents[1]


def progress(directory, started):
    records = []
    for path in directory.glob("*.partial"):
        if path.stat().st_mtime < started:
            continue
        for line in path.read_text().splitlines():
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if "task" in item:
                records.append(item)
    passed = sum(item.get("passed", False) for item in records)
    print(
        f"Progress: {len(records)} completed, {passed} passed, {len(records) - passed} failed; {int(time.time() - started)}s elapsed",
        flush=True,
    )


def stay_awake():
    """Keep macOS awake while this process lives. A sleeping computer runs the
    benchmark in seconds-long slices and drops the tunnel on every nap; on
    battery with the lid closed nothing prevents that, so it is said."""
    if sys.platform != "darwin" or not shutil.which("caffeinate"):
        return None
    power = subprocess.run(
        ["pmset", "-g", "batt"], capture_output=True, text=True
    ).stdout
    if "Battery Power" in power:
        print(
            "Warning: on battery. Keep the lid open and the computer plugged in: "
            "a run the computer sleeps through is discarded and started again.",
            flush=True,
        )
    return subprocess.Popen(["caffeinate", "-i", "-m", "-s", "-w", str(os.getpid())])


def stop_children(process):
    """Rust checks create their own process groups; stop only our descendant tree."""
    rows = subprocess.check_output(["ps", "-axo", "pid=,ppid="], text=True).splitlines()
    parents = {int(row.split()[0]): int(row.split()[1]) for row in rows}
    owned = {process.pid}
    while True:
        children = {pid for pid, parent in parents.items() if parent in owned}
        if children <= owned:
            break
        owned |= children
    for pid in sorted(owned - {process.pid}, reverse=True) + [process.pid]:
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", nargs="?", default="daily")
    parser.add_argument("--label", default="baseline")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--parallel", type=int, default=1)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--ssh-host", default="gx10")
    parser.add_argument("--local-port", type=int, default=18000)
    parser.add_argument("--remote-port", type=int, default=8000)
    parser.add_argument("--model", default="inkling-2-mini")
    parser.add_argument("--out", type=Path, default=ROOT / "bench/results/baseline")
    parser.add_argument("--only", help="only the tasks whose id contains this")
    parser.add_argument(
        "--agent",
        help="another agent on the same tasks and model, e.g. opencode:lean (default: this build of kleene)",
    )
    parser.add_argument(
        "--option",
        action="append",
        default=[],
        metavar="KEY=VALUE",
        help="an agent option, e.g. temperature=0.3 or structured=false; repeatable",
    )
    args = parser.parse_args()
    if args.parallel < 1 or args.runs < 1:
        parser.error("parallel and runs must be positive")
    binary, bench = (
        ROOT / "target/release" / name for name in ("kleene", "kleene-bench")
    )
    if not all(path.is_file() for path in (binary, bench)):
        parser.error(
            "Build release binaries first: cargo build --release --locked -p kleene -p kleene-bench"
        )
    args.out.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "RUSTC_WRAPPER": "", "KLEENE_MODEL": args.model}
    # A Gradle wrapper runs the system `java`, which on macOS is a stub that
    # finds no runtime unless one is registered; Homebrew's own launchers set
    # JAVA_HOME themselves, so only wrapper builds (Kotlin) fail without it.
    # The fixtures build on JDK 17 (their Gradle cannot read a newer version
    # number), so that one is taken first where it is installed.
    for formula in ("openjdk@17", "openjdk"):
        brew_jdk = Path(f"/opt/homebrew/opt/{formula}/libexec/openjdk.jdk/Contents/Home")
        if "JAVA_HOME" not in env and brew_jdk.is_dir():
            env["JAVA_HOME"] = str(brew_jdk)
    # Test repositories never need the user's commit signing agent.
    count = int(env.get("GIT_CONFIG_COUNT", "0"))
    env.update(
        {
            "GIT_CONFIG_COUNT": str(count + 1),
            f"GIT_CONFIG_KEY_{count}": "commit.gpgsign",
            f"GIT_CONFIG_VALUE_{count}": "false",
        }
    )
    awake = stay_awake()
    with Tunnel(
        args.ssh_host,
        args.local_port,
        args.remote_port,
        args.model,
        log_path=args.out / "tunnel.log",
    ) as tunnel:
        env["KLEENE_BASE_URL"] = tunnel.endpoint
        command = [
            str(bench),
            "run",
            args.suite,
            "--agent",
            args.agent or ",".join([f"kleene-process:binary={binary}", *args.option]),
            "--runs",
            str(args.runs),
            "--parallel",
            str(args.parallel),
            "--seed",
            str(args.seed),
            "--label",
            args.label,
            "--out",
            str(args.out),
        ]
        if args.only:
            command += ["--only", args.only]
        process = subprocess.Popen(command, cwd=ROOT, env=env, start_new_session=True)
        started = time.time()
        next_progress = time.monotonic() + 60
        try:
            while process.poll() is None:
                tunnel.check()
                if time.monotonic() >= next_progress:
                    progress(args.out, started)
                    next_progress = time.monotonic() + 60
                time.sleep(0.5)
            return process.returncode
        except BaseException:
            if process.poll() is None:
                stop_children(process)
            raise
        finally:
            if awake is not None:
                awake.terminate()


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        raise SystemExit(130)
    except (RuntimeError, OSError) as error:
        raise SystemExit(str(error))
