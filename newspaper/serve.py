"""Gives the newspaper to the tablet over Wi-Fi, and makes a new one when it asks.

Started by ./newspaper/serve; `--install` keeps it running from every login.
Standard library only; the paper itself is made by ./newspaper/refresh.

A tablet calls "folio-paper?" on UDP; the answer tells it where this computer
is. It then gets /<token> over TCP on the same port. Only that one file is
given, and only to who knows the token (sent to the tablet over USB).
"""

import hashlib
import json
import os
import socket
import subprocess
import sys
import threading
import time
import tomllib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE / "out"
FRESH_ASKED = 10 * 60  # a tap within ten minutes gets the same paper
FRESH_DAILY = 6 * 3600
MAKING = threading.Lock()


def paper():
    return OUT / tomllib.loads((HERE / "paper.toml").read_text())["paper"]["file"]


def make(older_than):
    """A new paper if the one there is too old. If that fails, the old one does."""
    with MAKING:
        file = paper()
        changed = max(f.stat().st_mtime for f in (HERE / "paper.toml", HERE / "paper.typ", HERE / "paper.py"))
        if file.exists() and time.time() - file.stat().st_mtime < older_than and file.stat().st_mtime > changed:
            return
        print("making a new paper", flush=True)
        try:
            subprocess.run([str(HERE / "refresh"), "--no-send"], timeout=90, check=True)
        except (subprocess.SubprocessError, OSError) as why:
            print(f"no new paper: {why}", flush=True)


class Give(BaseHTTPRequestHandler):
    timeout = 20

    def do_GET(self):
        path, _, ask = self.path.partition("?")
        if path != "/" + self.server.token:
            return self.send_error(404)
        make(FRESH_ASKED if ask == "now" else FRESH_DAILY)
        try:
            data = paper().read_bytes()
        except OSError:
            return self.send_error(503)
        tag = hashlib.sha256(data).hexdigest()[:32]
        if self.headers.get("If-None-Match") == tag:
            self.send_response(304)
            return self.end_headers()
        self.send_response(200)
        self.send_header("Content-Type", "application/pdf")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("ETag", tag)
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, what, *words):  # never the token
        print(time.strftime("%d %b %H:%M"), self.client_address[0], words[1] if len(words) > 1 else "", flush=True)


def answer(port):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("", port))
    while True:
        said, who = s.recvfrom(64)
        if said == b"folio-paper?":
            s.sendto(b"folio-paper!", who)


def service(install):
    name = "local.folio.newspaper"
    plist = Path.home() / "Library/LaunchAgents" / f"{name}.plist"
    me = f"gui/{os.getuid()}"
    subprocess.run(["launchctl", "bootout", f"{me}/{name}"], capture_output=True)
    if not install:
        plist.unlink(missing_ok=True)
        return print("The newspaper service is gone.")
    import plistlib
    plist.parent.mkdir(exist_ok=True)
    plist.write_bytes(plistlib.dumps({
        "Label": name, "ProgramArguments": [str(HERE / "serve")], "RunAtLoad": True, "KeepAlive": True,
        "ThrottleInterval": 30, "ProcessType": "Background",
        "EnvironmentVariables": {"PATH": os.environ["PATH"]},
        "StandardOutPath": str(OUT / "serve.log"), "StandardErrorPath": str(OUT / "serve.log")}))
    subprocess.run(["launchctl", "bootstrap", me, str(plist)], check=True)
    print(f"The newspaper service runs, now and from every login. Log: {OUT / 'serve.log'}")


def main():
    if sys.argv[1:] in (["--install"], ["--uninstall"]):
        return service(sys.argv[1] == "--install")
    if sys.argv[1:]:
        sys.exit("usage: ./newspaper/serve [--install | --uninstall]")
    try:
        to = json.loads((OUT / "tablet.json").read_text())
    except OSError:
        sys.exit("First run ./newspaper/refresh once with the tablet on USB.")
    server = ThreadingHTTPServer(("", to["port"]), Give)
    server.token = to["token"]
    threading.Thread(target=answer, args=(to["port"],), daemon=True).start()
    print(f"The newspaper waits on port {to['port']}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
