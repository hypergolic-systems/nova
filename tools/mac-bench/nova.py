"""Brings Nova's vessel (the server's, which runs on the Mac beside KSP) to a place."""

import json
import time

from mac import BenchError, say

BODIES = {"Kerbin": (1, 600e3), "Mun": (2, 200e3), "Eve": (5, 700e3), "Duna": (6, 320e3)}
RATES = [1, 5, 10, 50, 100, 1000, 10000, 100000]  # stock's, by index


class Nova:
    @staticmethod
    def env(args):
        return {"NOVA_TERRAIN": "nova", "NOVA_DEV_COMMANDS": "1"}

    def __init__(self, ksp):
        self.ksp, self.d = ksp, ksp.driver

    def hook(self, op, **args):
        return self.d("nova", op=op, **args)

    def wait_scene(self, scene, limit=180):
        return self.d.until(scene, lambda s: s["scene"] == scene and not s["transitioning"], limit)

    def enter(self):
        status = self.hook("status")
        if status.get("failure"):
            raise BenchError(f"Nova refuses: {status['failure']}")
        say("Nova: " + json.dumps({k: status.get(k) for k in ("state", "active", "server_pid", "control")}))
        self.hook("new_game", title="nova-harness-bench")
        self.wait_scene("SPACECENTER")
        self.hook("dismiss_dialogs")
        self.stand("the pad", 1, -0.0972, -74.5577)

    def stand(self, name, body, lat=None, lon=None, orbit=None):
        self.hook("request_scene", scene="TRACKSTATION")
        self.wait_scene("TRACKSTATION")
        time.sleep(3)
        self.hook("dismiss_dialogs")
        if orbit:
            self.hook("dev_place", craft="slice", name=name, activate="true", body=body, sma=orbit[0], mna=orbit[1])
        else:
            self.hook("dev_place", craft="slice", name=name, activate="true", body=body, lat=lat, lon=lon, alt=0)
        time.sleep(1)
        self.hook("request_scene", scene="FLIGHT")
        self.d.until(f"the flight at {name}", lambda s: s["scene"] == "FLIGHT" and not s["transitioning"] and s["flight_ready"] and s["vessel"]["name"] == name, 180)
        self.d.unmasked()

    def pause(self, on):
        self.d("pause", on=on)
        time.sleep(0.5)
        self.d("bench_ui", on=False)

    def sun(self, p, elevation):
        """The server has no command for the clock: it is warped there."""
        for _ in range(60):
            away = self.d("bench_sun", body=p["body"], latitude=p["lat"], longitude=p["lon"], elevation=elevation, set=False)
            day = {"Kerbin": 21600, "Mun": 138984, "Eve": 81662, "Duna": 65518}[p["body"]]
            if away < 30 or away > day - day / 60:
                break
            index = max(i for i, r in enumerate(RATES) if r <= max(1, away / 3))
            self.hook("player_warp", index=index)
            time.sleep(1)
        self.hook("player_warp", index=0)
        time.sleep(1)

    def bring(self, p):
        from bench import SMALL, SUN, behind
        self.pause(False)
        self.d("bench_camera", on=False)
        # KSP keeps its loading screen for 400 frames: quick ones.
        self.d("bench_screen", width=SMALL[0], height=SMALL[1])
        self.sun(p, SUN)
        body, radius = BODIES[p["body"]]
        if p["orbit"]:
            # Where over the ground it is matters to no one but the Sun: the camera is held by the place's.
            angle = self.d("bench_angle", body=p["body"])
            self.stand(p["name"], body, orbit=(radius + p["heights"][0], (p["lon"] + angle) * 3.141592653589793 / 180))
        else:
            self.stand(p["name"], body, *behind(p))
        self.d("bench_screen", width=self.ksp.window[0], height=self.ksp.window[1])
        time.sleep(3)
        self.pause(True)

    camera = {"target": False}

    def coming(self):
        return self.hook("planet").get("waiting_for") or 0, True

    def count_afresh(self):
        self.hook("planet", reset="true")

    def switch(self, name, on):
        said = self.hook(name, on="true" if on else "false")
        time.sleep(0.5)
        return said

    def extra(self):
        return {"nova": self.hook("planet")}
