#!/usr/bin/env python3
"""Frame times and pictures of KSP on the bench Mac. See README.md.

  bench.py run stock --places places/stock.txt --out <dir> [--repeat 2]
  bench.py start|info|stop <install>
  bench.py cmd <install> <driver command> [key=value ...]
  bench.py state
"""

import argparse
import json
import math
import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mac import INSTALLS, BenchError, Ksp, gpu_use, ksp_pids, others, say, ssh  # noqa: E402

CRAFT = "Jumping Flea"
SUN = 35  # degrees over the horizon, in the place's morning
SMALL = (400, 225)  # so few pixels that the processor is the limit
VESSEL_BEHIND = 40.0  # m behind the camera, out of the picture


def places(path):
    for line in open(path):
        line = line.split("#")[0].split()
        if not line:
            continue
        name, body, lat, lon, heading, pitch, heights = line
        orbit = heights.startswith("orbit:")
        yield {"name": name, "body": body, "lat": float(lat), "lon": float(lon), "heading": float(heading), "pitch": float(pitch),
               "orbit": orbit, "heights": [float(h) for h in heights.removeprefix("orbit:").split(",")]}


def quantile(sorted_values, q):
    return sorted_values[min(len(sorted_values) - 1, int(len(sorted_values) * q))]


def summary(r):
    f = sorted(r["frame_ms"])
    if not f:
        raise BenchError("no frame was recorded")
    # The mean is the machine's pace. Where the processor waits for the GPU,
    # single frames come in turns (3 ms, then 38 ms), and a median says little.
    out = {"frames": len(f), "mean": sum(f) / len(f), "median": quantile(f, 0.5), "p95": quantile(f, 0.95), "p99": quantile(f, 0.99), "worst": f[-1], "collections": sum(r["gc"])}
    for key in ("main_cpu_ms", "process_cpu_ms", "gpu_ms"):
        v = sorted(r[key])
        out[key] = quantile(v, 0.5) if v else None
    return out


class Stock:
    """Brings stock's own vessel to a place."""

    def __init__(self, ksp):
        self.ksp, self.d = ksp, ksp.driver

    def enter(self):
        d = self.d
        d("new_game", name="nova-harness-bench")
        d.until("the space centre", lambda s: s["scene"] == "SPACECENTER" and not s["transitioning"])
        d("launch", craft=CRAFT, crew=False)  # no portraits: each is a camera more
        d.until("the pad", lambda s: s["scene"] == "FLIGHT" and not s["transitioning"] and s["flight_ready"])
        d.unmasked()

    def pause(self, on):
        self.d("pause", on=on)
        # Stock shows its UI again as a pause ends.
        time.sleep(0.5)
        self.d("bench_ui", on=False)

    def bring(self, p):
        d = self.d
        self.pause(False)
        d("bench_camera", on=False)
        d("bench_sun", body=p["body"], latitude=p["lat"], longitude=p["lon"], elevation=SUN)
        time.sleep(1)
        if p["orbit"]:
            d("bench_orbit", body=p["body"], altitude=p["heights"][0], longitude=p["lon"])
        else:
            lat, lon = behind(p)
            d("bench_place", body=p["body"], latitude=lat, longitude=lon, height=5)
        there = lambda s: s["vessel"] and s["vessel"]["body"] == p["body"] and not s["vessel"]["packed"]
        d.until(f"the vessel at {p['name']}", there, 60)
        # Down on the ground, or as good as: a slope may keep it rolling.
        end = time.time() + 15
        while not p["orbit"] and time.time() < end and not d("status")["vessel"]["landed"]:
            time.sleep(0.5)
        time.sleep(2)
        self.pause(True)

    camera = {}

    def coming(self):
        """A number that stands still once the ground is all there, and whether it must be 0."""
        v = self.d("bench_view")
        return (v.get("stock_quads"), v.get("stock_quads_drawn")), False

    def count_afresh(self):
        pass

    def extra(self):
        return {}


def behind(p):
    radius = {"Kerbin": 600e3, "Mun": 200e3, "Duna": 320e3}[p["body"]]
    away = VESSEL_BEHIND / radius
    h = math.radians(p["heading"])
    return (p["lat"] - math.degrees(away * math.cos(h)),
            p["lon"] - math.degrees(away * math.sin(h)) / math.cos(math.radians(p["lat"])))


def settle(world, limit=90):
    """Waits until nothing of the ground is still to come; says how long, or that it did not."""
    began, still, before = time.time(), 0, None
    while time.time() - began < limit:
        time.sleep(1)
        now, must_be_none = world.coming()
        still = still + 1 if (now == 0 if must_be_none else now == before) else 0
        before = now
        if still >= 3:
            return {"settled": True, "after_s": round(time.time() - began, 1)}
    return {"settled": False, "after_s": limit, "still_to_come": before}


def record(ksp, seconds):
    ksp.driver("bench_frames", on=True)
    time.sleep(seconds)
    return ksp.driver("bench_frames", on=False)


def gpu_after(n=3):
    # Beside the record, not in it: asking costs the Mac a little.
    return [gpu_use() for _ in range(n)]


def measure(ksp, world, p, above, args, picture, small):
    d = ksp.driver
    d("bench_camera", latitude=p["lat"], longitude=p["lon"], above=above, heading=p["heading"], pitch=p["pitch"], **world.camera)
    ground = settle(world)
    d("bench_ui", on=False)  # a new window size may have brought it back
    busy = others(ksp.pid)
    world.count_afresh()
    raw = record(ksp, args.seconds)
    extra = world.extra()
    row = {"place": p["name"], "above": above, "ground": ground, "machine": busy, "screen": raw["screen"], "vsync": raw["vsync"],
           "target_fps": raw["target_fps"], "focused": raw["focused"], **summary(raw), "gpu_use": gpu_after(), "view": d("bench_view"), "raw": raw}
    row.update(extra)
    if picture:
        ksp.picture(picture)
        row["picture"] = picture
    if small:
        d("bench_screen", width=SMALL[0], height=SMALL[1])
        time.sleep(2)
        settle(world, 30)
        s = record(ksp, max(5, args.seconds / 2))
        row["small"] = {"screen": s["screen"], **summary(s), "gpu_use": gpu_after(2)}
        d("bench_screen", width=ksp.window[0], height=ksp.window[1])
        time.sleep(2)
    return row


# What a flight does: down onto the place, and low and fast over its ground.
# By the wall clock, so that a slow KSP sees the same ground in fewer frames.
MOTIONS = {"down": {"above": 5000, "fall": 160, "least": 20, "pitch": -25, "seconds": 31},
           "pass": {"above": 100, "along": 250, "pitch": -5, "seconds": 20}}


def move(ksp, world, p, name):
    d, m = ksp.driver, dict(MOTIONS[name])
    seconds = m.pop("seconds")
    held = {"latitude": p["lat"], "longitude": p["lon"], "heading": p["heading"], "above": m.pop("above"), "pitch": m.pop("pitch"), **world.camera}
    d("bench_camera", **held)
    ground = settle(world)
    d("bench_ui", on=False)
    busy = others(ksp.pid)
    before = world.extra()
    d("bench_frames", on=True)
    d("bench_camera", **held, **m)
    time.sleep(seconds)
    raw = d("bench_frames", on=False)
    row = {"place": f"{p['name']}-{name}", "above": held["above"], "ground": ground, "machine": busy, "screen": raw["screen"], **summary(raw),
           "gpu_use": gpu_after(1), "view": d("bench_view"), "raw": raw, "before": before}
    row.update(world.extra())
    return row


def limited_by(row):
    """What holds the frame up, from the small window: the GPU if fewer pixels made it much shorter."""
    if "small" not in row:
        return ""
    if row["small"]["mean"] < 0.8 * row["mean"]:
        return "GPU"
    return "CPU" if max(row["gpu_use"]) < 90 else "GPU (not its pixels)"


HEAD = f"{'place':<14}{'above m':>8}{'pass':>5}{'mean':>8}{'median':>8}{'95 %':>7}{'99 %':>7}{'worst':>7}{'main':>7}{'all CPU':>8}{'GPU %':>7}{'small':>7}  limit"


def line(row):
    small = f"{row['small']['mean']:.1f}" if "small" in row else "-"
    main = f"{row['main_cpu_ms']:.1f}" if row["main_cpu_ms"] is not None else "-"
    process = f"{row['process_cpu_ms']:.1f}" if row["process_cpu_ms"] is not None else "-"
    gpu = max((g for g in row["gpu_use"] if g is not None), default=0)
    notes = []
    if not row["ground"]["settled"]:
        notes.append("NOT SETTLED")
    if row["machine"]["others_cpu_sum"] > 40:
        notes.append("others at work: " + ", ".join(f"{n} {c:.0f} %" for c, n in row["machine"]["others_cpu"]))
    if abs(row["view"]["sun_elevation"] - SUN) > 5:
        notes.append(f"Sun at {row['view']['sun_elevation']:.0f}")
    return (f"{row['place']:<14}{row['above']:>8.0f}{row['pass']:>5}{row['mean']:>8.1f}{row['median']:>8.1f}{row['p95']:>7.1f}{row['p99']:>7.1f}{row['worst']:>7.1f}"
            f"{main:>7}{process:>8}{gpu:>7}{small:>7}  {limited_by(row)} {'; '.join(notes)}").rstrip()


def run(args):
    os.makedirs(args.out, exist_ok=True)
    todo = list(places(args.places))
    idle = {"gpu": gpu_use(), **others(0)}
    say(f"before KSP: GPU {idle['gpu']} %, load {idle['load']}, others {idle['others_cpu']}")
    nova = ssh(f"test -d {INSTALLS}/{args.install}/GameData/Nova && echo yes; true").strip() == "yes"
    ksp = Ksp(args.install, args.window)
    if nova:
        from nova import Nova
        world_of, ksp.env = Nova, Nova.env(args)
    else:
        world_of = Stock
    rows = []
    result = {"install": args.install, "places": args.places, "began": time.strftime("%Y-%m-%d %H:%M:%S"), "idle": idle, "rows": rows}
    try:
        ksp.start()
        world = world_of(ksp)
        world.enter()
        result["info"] = ksp.driver("bench_info")
        print(HEAD, flush=True)
        for n in range(1, args.repeat + 1):
            for p in todo:
                world.bring(p)
                if args.running:
                    world.pause(False)
                for above in p["heights"]:
                    name = f"{args.out}/{args.install}-{p['name']}-{above:.0f}.png"
                    row = measure(ksp, world, p, above, args, name if n == 1 else None, small=n == 1 and not args.no_small)
                    rows_of = [row]
                    if args.without:
                        row["switch"] = world.switch(args.without, True)
                        said = world.switch(args.without, False)
                        rows_of.append(measure(ksp, world, {**p, "name": p["name"] + "-off"}, above, args, name.replace(".png", "-off.png") if n == 1 else None, small=n == 1 and not args.no_small))
                        rows_of[1]["switch"] = said
                        world.switch(args.without, True)
                    for row in rows_of:
                        row["pass"] = n
                        rows.append(row)
                        print(line(row), flush=True)
                    json.dump(result, open(f"{args.out}/{args.install}.json", "w"))
                for name in MOTIONS if args.motion and not p["orbit"] else ():
                    row = move(ksp, world, p, name)
                    row["pass"] = n
                    rows.append(row)
                    print(line(row), flush=True)
        result["log"] = ksp.driver("log", limit=200)
        say(f"KSP logged {result['log']['counts']}")
    finally:
        ksp.stop()
        ssh(f"cp {ksp.log} {ksp.log}.kept; true", check=False)
        json.dump(result, open(f"{args.out}/{args.install}.json", "w"))
    table(result, f"{args.out}/{args.install}.txt")


def table(result, path):
    rows = result["rows"]
    spread = {}
    for r in rows:
        spread.setdefault((r["place"], r["above"]), []).append(r["mean"])
    with open(path, "w") as f:
        f.write(f"{result['install']}, {result['began']}; ms a frame; main, all CPU: processor time a frame; small: mean in a {SMALL[0]}x{SMALL[1]} window\n")
        f.write(json.dumps(result.get("info")) + "\n\n" + HEAD + "\n")
        f.writelines(line(r) + "\n" for r in rows)
        if any(name + "-off" == other for name, _ in spread for other, _ in spread):
            f.write("\nWhat was switched off takes, ms a frame, by the mean of the passes:\n")
            for (name, above), m in spread.items():
                off = spread.get((name + "-off", above))
                if off:
                    f.write(f"{name:<14}{above:>8.0f}  {sum(m) / len(m) - sum(off) / len(off):7.2f}\n")
        f.write("\nMean of each pass, and how far apart they are:\n")
        for (name, above), m in spread.items():
            if len(m) > 1:
                f.write(f"{name:<8}{above:>8.0f}  {' '.join(f'{x:7.1f}' for x in m)}   {100 * (max(m) - min(m)) / min(m):.1f} %\n")
    say(f"written: {path}")


def value(text):
    try:
        return json.loads(text)
    except ValueError:
        return text


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = a.add_subparsers(dest="what", required=True)
    r = sub.add_parser("run")
    r.add_argument("install")
    r.add_argument("--places", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "places/stock.txt"))
    r.add_argument("--out", required=True)
    r.add_argument("--repeat", type=int, default=2)
    r.add_argument("--seconds", type=float, default=15)
    r.add_argument("--no-small", action="store_true", help="leave out the small window")
    r.add_argument("--running", action="store_true", help="leave the clock running: physics, and a craft that stands there")
    r.add_argument("--without", metavar="HOOK", help="measure each view a second time, as <place>-off, with this switched off (`nova op=<HOOK> on=false`): globe_air")
    r.add_argument("--motion", action="store_true", help="also fly down onto each place, and low over it")
    for name in ("start", "info", "stop", "cmd"):
        s = sub.add_parser(name)
        s.add_argument("install")
        if name == "cmd":
            s.add_argument("command")
            s.add_argument("args", nargs="*")
    sub.add_parser("state")
    for s in (r, sub.choices["start"]):
        s.add_argument("--window", type=lambda t: tuple(int(x) for x in re.fullmatch(r"(\d+)x(\d+)", t).groups()), default=(1600, 900))
    args = a.parse_args()
    if args.what == "run":
        run(args)
    elif args.what == "start":
        Ksp(args.install, args.window).start().driver.close()
    elif args.what == "state":
        print("KSP running:", ksp_pids())
        print("GPU %:", gpu_use(), others(0))
    else:
        ksp = Ksp(args.install).attach()
        if args.what == "stop":
            ksp.stop()
            return
        command = "bench_info" if args.what == "info" else args.command
        given = {} if args.what == "info" else {k: value(v) for k, v in (x.split("=", 1) for x in args.args)}
        print(json.dumps(ksp.driver(command, **given), indent=1))
        ksp.driver.close()


# A terminated run gives the Mac back too.
if __name__ == "__main__":
    import signal
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        main()
    except BenchError as e:
        sys.exit(f"mac-bench: {e}")
