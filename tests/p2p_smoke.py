"""Test direct SSHI transport and compatibility using an isolated local relay.

python3 tests/p2p_smoke.py target/release/sshi --legacy /path/to/sshi-0.5.3

Both peers run on this host. This tests UDP path selection and relay fallback.
NAT traversal between networks needs a separate test. No sshd or Internet is needed.
"""
import argparse
import contextlib
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time

from mac_relay_smoke import background, free_ports, listening, wait


@contextlib.contextmanager
def proxy(binary, env, peer):
    # Use bounded socket I/O instead of pipes so the same stream can stay
    # open across the transport check and the shutdown of the relay.
    local, stdio = socket.socketpair()
    with local, stdio, subprocess.Popen(
        [binary, "__proxy", peer], env=env, stdin=stdio, stdout=stdio,
        stderr=subprocess.DEVNULL,
    ) as process:
        stdio.close()
        try:
            yield local
        finally:
            local.close()
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=4)


def transfer(sender, receiver, size):
    payload = os.urandom(size)
    deadline = time.monotonic() + 15
    received = bytearray()
    # Keep each write small enough to drain before sending the next chunk.
    for offset in range(0, size, 16384):
        chunk = payload[offset:offset + 16384]
        sender.settimeout(max(0.001, deadline - time.monotonic()))
        sender.sendall(chunk)
        while len(received) < offset + len(chunk):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("data transfer timed out")
            receiver.settimeout(remaining)
            block = receiver.recv(offset + len(chunk) - len(received))
            if not block:
                raise RuntimeError("unexpected EOF on the existing SSHI stream")
            received.extend(block)
    if received != payload:
        raise RuntimeError("received data differs from the test payload")


def run(base, relay_bin, client, receiver, direct, check_transport):
    relay_port, _ = free_ports()
    relay_cfg = base / "relay.toml"
    relay_cfg.write_text(f'http_bind_addr = "127.0.0.1:{relay_port}"\nenable_metrics = false\n')
    config = base / "config.toml"
    config.write_text(f'relay_url = "http://127.0.0.1:{relay_port}/"\n')
    env = dict(PATH=os.defpath, HOME=str(base), TMPDIR=str(base), SSHI_CONFIG=str(config))
    tx = dict(env, XDG_CONFIG_HOME=str(base / "tx-config"), XDG_STATE_HOME=str(base / "tx"))
    rx = dict(env, XDG_CONFIG_HOME=str(base / "rx-config"), XDG_STATE_HOME=str(base / "rx"))
    guest = subprocess.check_output([client, "id"], env=tx, timeout=5).decode().strip()
    peer = subprocess.check_output([receiver, "id"], env=rx, timeout=5).decode().strip()

    with contextlib.ExitStack() as jobs, socket.create_server(("127.0.0.1", 0)) as listener:
        log = base / "relay.log"
        relay = jobs.enter_context(background([relay_bin, "--dev", "--config-path", relay_cfg], env, log))
        wait("local relay", lambda: listening(relay_port), relay, log)
        target = f"127.0.0.1:{listener.getsockname()[1]}"
        log = base / "receiver.log"
        serve = [receiver, "serve", "--allow-client", guest, "--target", target]
        service = jobs.enter_context(background(serve, rx, log))
        wait("receiver", lambda: f"Ready: {peer}" in log.read_text(), service, log)

        def transport():
            result = subprocess.check_output([client, "--transport", peer], env=tx, timeout=5)
            return result.decode().strip()

        try:
            listener.settimeout(20)
            with proxy(client, tx, peer) as local, listener.accept()[0] as remote:
                transfer(local, remote, 64)
                transfer(remote, local, 64)
                if check_transport:
                    expected = "direct" if direct else "relay"
                    wait(f"selected path {expected}", lambda: transport() == expected, service, log)
                if direct:
                    relay.terminate()
                    relay.wait(timeout=5)
                    if listening(relay_port):
                        raise RuntimeError("test relay still accepts connections")
                # Generate fresh bytes only after the route is established.
                transfer(local, remote, 1024 * 1024)
                transfer(remote, local, 1024 * 1024)
                if check_transport and transport() != expected:
                    raise RuntimeError("unexpected path after bidirectional transfer")
        finally:
            wait("client broker shutdown", lambda: not (base / "tx/sshi/proxy.sock").exists(), timeout=8)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--legacy", type=Path, help="Previous relay-only SSHI executable")
    parser.add_argument("--relay-bin", type=Path, default=shutil.which("iroh-relay"))
    args = parser.parse_args()
    if not args.relay_bin:
        parser.error("install iroh-relay 1.5 or pass --relay-bin")
    new = args.binary.resolve()
    cases = [("new to new, direct after stopping relay", new, new)]
    if args.legacy:
        old = args.legacy.resolve()
        if new.samefile(old):
            parser.error("--legacy must point to a different SSHI binary")
        cases.extend([("new to legacy, relay", new, old), ("legacy to new, relay", old, new)])
    if all(name in ("lo", "lo0") for _, name in socket.if_nameindex()):
        print("Only loopback interfaces found. Direct transport here does not verify LAN routing.")
    for label, client, receiver in cases:
        with tempfile.TemporaryDirectory(prefix="sshi-p2p-", dir="/tmp") as work:
            run(Path(work), args.relay_bin.resolve(), client, receiver,
                direct=client == receiver, check_transport=client == new)
        print(f"{label}: 1 MiB verified in each direction", flush=True)


if __name__ == "__main__":
    main()
