"""The bench Mac: ssh, one KSP started and stopped there, its test driver."""

import atexit
import json
import os
import re
import shlex
import socket
import subprocess
import sys
import time

HOST = os.environ.get("MAC_BENCH_HOST") or sys.exit("mac-bench: set MAC_BENCH_HOST to the bench Mac, as ssh takes it: user@address")
ROOT = subprocess.run(["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", HOST, 'echo "$HOME/ksp-bench"'],
                      capture_output=True, text=True, stdin=subprocess.DEVNULL).stdout.strip() or sys.exit(f"mac-bench: no ssh to {HOST}")
INSTALLS = ROOT + "/installs.noindex"  # the name keeps Spotlight out
DRIVER_PORT = 47690
SSH = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ControlMaster=auto",
       "-o", "ControlPath=/tmp/mac-bench-%C", "-o", "ControlPersist=60"]

# The same for every install. Whatever is not here is as in the copied
# settings.cfg (the owner's).
SETTINGS = {
    "FULLSCREEN": "False", "SYNC_VBL": "0", "FRAMERATE_LIMIT": "1000",
    "QUALITY_PRESET": "5", "ANTI_ALIASING": "2", "TEXTURE_QUALITY": "0", "LIGHT_QUALITY": "8", "SHADOWS_QUALITY": "4",
    "TERRAIN_SHADER_QUALITY": "3", "PLANET_SCATTER": "False", "UI_SCALE": "1",
    "SIMULATE_IN_BACKGROUND": "True", "MASTER_VOLUME": "0", "AUTOSAVE_INTERVAL": "100000", "AUTOSAVE_SHORT_INTERVAL": "100000",
    "SHOW_WHATSNEW_DIALOG": "False", "CALL_HOME_PROMPT": "False", "SEND_PROGRESS_DATA": "False", "CHECK_FOR_UPDATES": "False",
}
TERRAIN_DETAIL = "High"


class BenchError(Exception):
    pass


def say(text):
    print(time.strftime("%H:%M:%S ") + text, file=sys.stderr, flush=True)


def ssh(command, check=True, timeout=120, stdin=None):
    r = subprocess.run(["ssh", *SSH, HOST, command], capture_output=True, text=True, timeout=timeout, input=stdin,
                       **({} if stdin is not None else {"stdin": subprocess.DEVNULL}))
    if check and r.returncode != 0:
        raise BenchError(f"on the Mac, exit {r.returncode}: {command[:200]}\n{r.stderr.strip()[-2000:]}")
    return r.stdout


def fetch(remote, local):
    subprocess.run(["scp", "-q", *SSH, f"{HOST}:{remote}", local], check=True, stdin=subprocess.DEVNULL)


def send(local, remote):
    subprocess.run(["rsync", "-a", "--delete", "-e", "ssh " + " ".join(SSH), local, f"{HOST}:{remote}"], check=True, stdin=subprocess.DEVNULL)


def ksp_pids():
    """Every KSP on the Mac, ours or not: (pid, path)."""
    out = ssh("ps -Axo pid=,comm=")
    return [(int(l.split(None, 1)[0]), l.split(None, 1)[1]) for l in out.splitlines() if l.rstrip().endswith("KSP.app/Contents/MacOS/KSP")]


def others(pid):
    """What else is at work on the Mac: CPU by process over two seconds, and the GPU's use."""
    # top's first sample is since boot; the second is of the two seconds.
    out = ssh("top -l 2 -s 2 -n 25 -o cpu -stats pid,cpu,command", timeout=60)
    second = out.rsplit("PID", 1)[1].splitlines()[1:]
    busy = []
    for line in second:
        m = re.match(r"\s*(\d+)\*?\s+([\d.]+)\s+(.*)", line)
        if m and int(m[1]) != pid and float(m[2]) >= 2.0 and m[3].strip() != "top":
            busy.append((float(m[2]), m[3].strip()))
    return {"load": ssh("sysctl -n vm.loadavg").strip(" {}\n"), "others_cpu": busy, "others_cpu_sum": round(sum(b[0] for b in busy), 1)}


def gpu_use():
    m = re.search(r'"Device Utilization %"=(\d+)', ssh("ioreg -r -d 1 -c IOAccelerator"))
    return int(m[1]) if m else None


class Driver:
    """The test driver in the running KSP, through an ssh tunnel."""

    def __init__(self):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.tunnel = subprocess.Popen(["ssh", "-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes", "-N",
                                        "-L", f"127.0.0.1:{self.port}:127.0.0.1:{DRIVER_PORT}", HOST],
                                       stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        atexit.register(self.close)  # so many left open and the Mac takes no more
        self.file = None

    def _open(self):
        for tries in range(40):  # the tunnel takes a moment
            try:
                s = socket.create_connection(("127.0.0.1", self.port), timeout=120)
                break
            except ConnectionRefusedError:
                if tries == 39:
                    raise
                time.sleep(0.25)
        self.file = s.makefile("rw", encoding="utf-8", newline="\n")

    def __call__(self, cmd, **args):
        if self.file is None:
            self._open()
        try:
            self.file.write(json.dumps({"id": 1, "cmd": cmd, "args": args}) + "\n")
            self.file.flush()
            line = self.file.readline()
        except OSError as e:
            self.file = None
            raise ConnectionError(str(e))
        if not line:
            self.file = None
            raise ConnectionError("KSP closed the connection")
        answer = json.loads(line)
        if not answer["ok"]:
            raise BenchError(f"{cmd}: {answer['error']}")
        return answer["result"]

    def until(self, what, test, limit=120, every=0.5):
        """Waits until `test(status)` holds; gives the status."""
        end = time.time() + limit
        status = None
        while time.time() < end:
            try:
                status = self("status")
                if test(status):
                    return status
            except (ConnectionError, OSError):
                self.file = None
            time.sleep(every)
        raise BenchError(f"gave up after {limit} s waiting for {what}; last status: {json.dumps(status)[:600]}")

    def unmasked(self, limit=120):
        """Waits until stock's loading screen is gone from the flight."""
        end = time.time() + limit
        while self("bench_view")["loading_mask"]:
            if time.time() > end:
                raise BenchError(f"the loading screen stayed for {limit} s")
            time.sleep(0.5)

    def close(self):
        self.tunnel.terminate()


class Ksp:
    """One KSP of a bench install, from start to stop."""

    def __init__(self, install, window=(1600, 900), env=None):
        self.dir = f"{INSTALLS}/{install}"
        self.exe = self.dir + "/KSP.app/Contents/MacOS/KSP"
        self.log = f"{ROOT}/logs/{install}-player.log"
        self.window, self.env, self.pid, self.driver = window, env or {}, None, None

    def write_settings(self):
        text = ssh(f"cat {self.dir}/settings.cfg")
        wanted = dict(SETTINGS, SCREEN_RESOLUTION_WIDTH=str(self.window[0]), SCREEN_RESOLUTION_HEIGHT=str(self.window[1]))
        for key, value in wanted.items():
            text, n = re.subn(rf"(?m)^{key} = .*$", f"{key} = {value}", text)
            if n != 1:
                raise BenchError(f"settings.cfg has {n} lines for {key}")
        text, n = re.subn(r"(TERRAIN\s*\{\s*preset = )\w+", rf"\g<1>{TERRAIN_DETAIL}", text)
        if n != 1:
            raise BenchError("settings.cfg has no terrain preset")
        ssh(f"cat > {self.dir}/settings.cfg", stdin=text)

    def start(self):
        running = ksp_pids()
        if running:
            raise BenchError(f"a KSP runs on the Mac already: {running}")
        ssh(f"test -x '{self.exe}' && mkdir -p {ROOT}/logs {ROOT}/pictures")
        self.write_settings()
        env = dict(self.env, NOVA_TESTDRIVER_PORT=str(DRIVER_PORT))
        flags = " ".join("--env " + shlex.quote(f"{k}={v}") for k, v in env.items())
        ssh(f"open -n {flags} '{self.dir}/KSP.app' --args -logFile {self.log}")
        for _ in range(30):
            mine = [p for p, path in ksp_pids() if path == self.exe]
            if mine:
                break
            time.sleep(0.5)
        else:
            raise BenchError("KSP did not start")
        self.pid = mine[0]
        # Display and machine awake for as long as this KSP lives, no longer.
        ssh(f"nohup caffeinate -dimsu -w {self.pid} > /dev/null 2>&1 < /dev/null &")
        self.driver = Driver()
        say(f"KSP is pid {self.pid}")
        began = time.time()
        self.driver.until("the main menu", lambda s: self.alive() and s["scene"] == "MAINMENU" and not s["transitioning"], 420, 2)
        say(f"main menu after {time.time() - began:.0f} s")
        return self

    def attach(self):
        mine = [p for p, path in ksp_pids() if path == self.exe]
        if not mine:
            raise BenchError("this install's KSP does not run")
        self.pid, self.driver = mine[0], Driver()
        return self

    def alive(self):
        if self.pid not in [p for p, _ in ksp_pids()]:
            raise BenchError(f"KSP ended by itself; its log is {self.log} on the Mac")
        return True

    def picture(self, local):
        remote = f"{ROOT}/pictures/{os.path.basename(local)}"
        self.driver("bench_picture", file=remote)
        ssh(f"for i in $(seq 100); do test -f '{remote}' && exit 0; sleep 0.2; done; exit 1")
        fetch(remote, local)

    def stop(self):
        if self.driver:
            try:
                self.driver("quit")
            except (ConnectionError, BenchError, OSError):
                pass
            self.driver.close()
        if self.pid:
            # By pid, and only if it is still ours.
            ssh(f"for i in $(seq 40); do ps -p {self.pid} -o comm= | grep -q ksp-bench || exit 0; sleep 0.5; done; kill {self.pid}; sleep 3; "
                f"ps -p {self.pid} -o comm= | grep -q ksp-bench && kill -9 {self.pid}; true")
            say(f"KSP {self.pid} stopped")
