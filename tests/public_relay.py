"""Opt-in public relay smoke test with temporary IDs and a loopback responder.

No SSH access, production state, or user configuration is required. The selected
public relay sees the network address and temporary IDs for the route check,
the receiver and the client. The data path can switch to direct UDP after
setup. This test checks connectivity and permissions regardless of the path.
"""
import argparse
import json
import os
from pathlib import Path
import socketserver
import subprocess
import tempfile
import threading
import time


class Responder(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(5)
        with self.request.makefile("rb") as reader:
            if reader.read(4) == b"ping":
                self.request.sendall(b"pong")


def run(binary, region, base):
    config = base / "config.toml"
    config.write_text("relay_url = 'https://local.invalid/'\n")
    env = dict(PATH=os.defpath, HOME=str(base), SSHI_CONFIG=str(config), TMPDIR=str(base))

    def isolated(label):
        return dict(env, XDG_CONFIG_HOME=str(base / label / "config"), XDG_STATE_HOME=str(base / label / "state"))

    rx, tx = isolated("rx"), isolated("tx")

    def cli(side, *args, data=b"", denied=False):
        result = subprocess.run([binary, *args], env=side, input=data, capture_output=True, timeout=55)
        if denied:
            assert result.returncode and b"not allowed" in result.stderr, "expected an explicit refusal"
        elif result.returncode:
            raise RuntimeError(f"{args[0]} failed on the test network (exit {result.returncode})")
        return result.stdout.strip()

    relays = {item["id"]: item["url"] for item in json.loads(cli(rx, "config", "relays", "--json"))}
    if region == "public":
        region = "public-eu"
    if region not in relays:
        raise ValueError("Choose a region from sshi config relays")
    url = relays[region]
    show = ("config", "show", "--json")
    original = json.loads(cli(rx, *show))
    assert original["relay_source"] == "system"
    # Register only with the explicitly selected region. Exercise the EU shortcut.
    cli(tx, "relay", "public" if region == "public-eu" else region)
    selected = json.loads(cli(tx, *show))
    assert selected["relay_url"] == url and selected["relay_source"] == "user"
    assert selected["relay_public"] and selected["relay_token_source"] == "unset"
    assert not (base / "tx/state/sshi/endpoint.key").exists(), "check created a persistent identity"
    receiver = cli(rx, "id").decode()
    guest = cli(tx, "id").decode()
    cli(tx, "profile", "save", "--name", "demo", "--user", "guest", "--endpoint", receiver, "--relay", region)
    profile = ("profile", "run", "--name", "demo", "--")
    active = json.loads(cli(tx, *profile, *show))
    assert active["relay_url"] == url and active["relay_source"] == "profile"
    proxy = ("__proxy", receiver)
    log = base / "receiver.log"
    with socketserver.TCPServer(("127.0.0.1", 0), Responder) as server, log.open("wb") as out:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        target = f"127.0.0.1:{server.server_address[1]}"
        serve = [binary, "public", "--region", region.removeprefix("public-"), "serve", "--target", target]
        process = subprocess.Popen(serve, env=rx,
                                   stdin=subprocess.DEVNULL, stdout=out, stderr=out)
        try:
            deadline = time.monotonic() + 20
            ready = f"Ready: {receiver} via {url} -> {target}".encode()
            while ready not in log.read_bytes():
                if process.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("receiver did not register on the public relay")
                time.sleep(0.05)
            print(region, "receiver ready", flush=True)
            assert json.loads(cli(rx, *show)) == original, "public serve changed the receiver's default"
            cli(tx, *profile, *proxy, denied=True)
            link = cli(rx, "invite", guest, "--share", "--user", "guest", "--relay", region)
            assert json.loads(cli(tx, "invitation", "inspect", data=link)) == {
                "relay": url, "endpoint": receiver, "user": "guest",
            }
            cli(tx, "invitation", "redeem", data=link)
            cli(tx, "invitation", "redeem", data=link)
            before = log.read_bytes().count(b"Shared iroh connection from ")
            assert cli(tx, *proxy, data=b"ping") == b"pong"
            assert cli(tx, *profile, *proxy, data=b"ping") == b"pong"
            assert log.read_bytes().count(b"Shared iroh connection from ") - before == 1, "tunnel was reopened"
            cli(rx, "revoke-invite", guest)
            cli(tx, *profile, *proxy, denied=True)
            assert json.loads(cli(tx, *show)) == selected
            assert json.loads(cli(rx, *show)) == original
            print(region, "saved route, temporary receiver, deny, redeem twice, default/profile round trips and revoke passed")
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            server.shutdown()
            thread.join()
            # Let the separate, idle client broker exit before removing its state.
            deadline = time.monotonic() + 6
            while (base / "tx/state/sshi/proxy.sock").exists() and time.monotonic() < deadline:
                time.sleep(0.05)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--public", required=True, metavar="REGION")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="sshi-public-", dir="/tmp") as work:
        run(args.binary.resolve(), args.public, Path(work))
