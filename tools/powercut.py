#!/usr/bin/env python3
"""Cut the power at random moments while the OS is saving a file, then check the file after each reboot.
  powercut.py qemu CARD.img N        each cut kills the emulator (writes that reached the card file stay)
  powercut.py pi N                   each cut is the smart plug (about 30 s per cut)
A cut passes if the file is one complete version, and at least as new as the last save the OS had confirmed."""
import importlib.util, json, os, random, re, sys, time
spec = importlib.util.spec_from_file_location("ostest", os.path.join(os.path.dirname(os.path.realpath(__file__)), "ostest.py"))
src = open(spec.origin).read().replace("sys.exit(main())", ""); o = type(sys)("ostest"); o.__file__ = spec.origin; exec(compile(src, spec.origin, "exec"), o.__dict__)
where = sys.argv[1]; n = int(sys.argv[-1])
o.IMG = os.environ.get("IMG", o.IMG) # another kernel image
os.makedirs(o.LAB + "/logs", exist_ok=True); out = f"{o.LAB}/logs/powercut_{where}_{int(time.time())}.json"
t = o.Qemu(sys.argv[2]) if where == "qemu" else o.Pi(True, "power-cut test start")
def until(rx, limit):
    t0 = time.time()
    while time.time() - t0 < limit:
        t.pump(); s = o.ANSI.sub("", t.buf); m = re.search(rx, s, re.S)
        if m: return m, s
        time.sleep(0.02)
    print(s[-1500:]); sys.exit(f"timeout waiting for {rx}")
until(r"pi> $", 100); torn = bad = 0; rows = []
for i in range(1, n + 1):
    t.buf = ""; t.send(b"saver\r"); until(r"saved \d+", 20); time.sleep(random.uniform(0.2, 2.0))
    if where == "pi":
        t.note = f"power cut {i}/{n} during a save"; t.pump(); s = t.buf; t.power(); time.sleep(3.0); t.pump(); s += t.buf
    else:
        t.p.kill(); t.p.wait(); t.pump(); s = t.buf; t.start()
    last = int(re.findall(r"saved (\d+)", s)[-1])
    _, s = until(r"pi> $", 100); tear = "copy is torn" in s; torn += tear
    t.buf = ""; t.send(b"saver verify\r"); m, _ = until(r"VERIFY (OK version (\d+)|BROKEN[^\n]*)", 20); until(r"pi> $", 10)
    ok = bool(m[2]) and int(m[2]) >= last; bad += not ok
    rows.append({"cut": i, "confirmed": last, "found": m[2] and int(m[2]), "torn_directory": tear, "ok": ok})
    open(out, "w").write(json.dumps(rows)) # after every cut, so that a stopped run still counts
    print(f"cut {i:>3}: confirmed {last}, after reboot {m[1]}{'  [directory write torn, recovered]' if tear else ''}  {'ok' if ok else 'LOST OR DAMAGED'}", flush=True)
t.stop()
print(f"{n} power cuts: {n - bad} fine, {bad} lost or damaged; {torn} hit the directory write itself"); sys.exit(bad > 0)
