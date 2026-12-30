#!/usr/bin/env python3
"""Run commands on the OS and check the replies. Same script for the emulator and the real Pi.
  ostest.py qemu|pi SCRIPT [--sd card.img] [--no-boot] [--note TEXT] [--shot out.png]
SCRIPT lines:  command => regex expected in the reply   |   #comment   |   @wait SECONDS   |   @raw "bytes\\x1b.."
               @power  (cut the power and boot again)   |   @shot NAME (save an HDMI still)
"""
import argparse, ast, os, re, shutil, socket, subprocess, sys, tempfile, time
LAB = os.path.dirname(os.path.dirname(os.path.realpath(__file__))); sys.path.insert(0, LAB + "/tools")
ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")
IMG = LAB + "/kernel/kernel8.img"
BAD = re.compile(r"KERNEL PANIC|KERNEL EXCEPTION|FAULT HALT")

class Qemu:
    def __init__(s, sd): s.sd = sd; s.p = None; s.start()
    def start(s):
        s.d = tempfile.mkdtemp(prefix="osq", dir=os.environ.get("TMPDIR", "/tmp")); sock = s.d + "/s"; s.mon = s.d + "/m"
        a = ["qemu-system-aarch64", "-M", "raspi4b", "-kernel", IMG, "-display", "none",
             "-serial", f"unix:{sock},server,nowait", "-monitor", f"unix:{s.mon},server,nowait"]
        if s.sd: a += ["-drive", f"file={s.sd},if=sd,format=raw,cache=writethrough"]
        s.p = subprocess.Popen(a, stderr=subprocess.PIPE, text=True)
        for _ in range(100):
            try: s.c = socket.socket(socket.AF_UNIX); s.c.connect(sock); break
            except OSError: time.sleep(0.05)
        else: sys.exit("qemu did not start: " + (s.p.stderr.read() if s.p.poll() is not None else ""))
        s.c.setblocking(False); s.buf = ""
    def pump(s):
        try: s.buf += s.c.recv(65536).decode("latin-1")
        except (BlockingIOError, OSError): pass
    def send(s, b): s.c.setblocking(True); s.c.sendall(b); s.c.setblocking(False)
    def power(s): s.stop(); s.start()
    def shot(s, out):
        m = socket.socket(socket.AF_UNIX); m.connect(s.mon); m.settimeout(10); m.recv(999); m.sendall(f"screendump {s.d}/a.ppm\n".encode()); t1 = time.time() + 0.7
        while time.time() < t1: s.pump(); time.sleep(0.02)
        subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-i", s.d + "/a.ppm", out])
    def stop(s): s.p.kill(); s.p.wait(); shutil.rmtree(s.d, ignore_errors=True)

class Pi:
    """Reads the raw serial stream that serial_logger writes to logs/serial/<date>.jsonl."""
    def __init__(s, boot, note):
        import json, datetime; s.json, s.dt = json, datetime
        s.path = None; s.note = note; s.open(end=True); s.buf = ""
        if boot: s.boot()
    def open(s, end=False):
        p = LAB + "/logs/serial/" + s.dt.datetime.now().strftime("%Y-%m-%d") + ".jsonl"
        if p != s.path and os.path.exists(p):
            s.f = open(p); s.path = p
            if end: s.f.seek(0, 2)
    def boot(s):
        subprocess.Popen([LAB + "/tools/pi-ctl", "boot", IMG, "--expect", "BOOT OK", "--timeout", "120", "--note", s.note], stdout=subprocess.DEVNULL)
    def pump(s):
        s.open()
        if not s.path: return  # a new day: the log appears with the first byte
        while True:
            at = s.f.tell(); l = s.f.readline()
            if not l.endswith("\n"): s.f.seek(at); return
            s.buf += s.json.loads(l)["d"]
    def send(s, b):
        c = socket.socket(socket.AF_UNIX); c.connect(LAB + "/run/serial.sock"); c.sendall(b); c.close()
    def power(s): s.buf = ""; s.boot()
    def shot(s, out):  # needs something that keeps the newest HDMI picture in logs/frames/latest.jpg (a capture card); skipped without it
        time.sleep(1.5)
        if os.path.exists(LAB + "/logs/frames/latest.jpg"): shutil.copy(LAB + "/logs/frames/latest.jpg", out)
    def stop(s): pass

def main():
    ap = argparse.ArgumentParser(); ap.add_argument("where", choices=["qemu", "pi"]); ap.add_argument("script")
    ap.add_argument("--sd"); ap.add_argument("--no-boot", action="store_true"); ap.add_argument("--note", default="ostest")
    ap.add_argument("--shots", default=LAB + "/logs/frames"); ap.add_argument("-q", action="store_true"); a = ap.parse_args()
    os.makedirs(a.shots, exist_ok=True)
    t = Qemu(a.sd) if a.where == "qemu" else Pi(not a.no_boot, a.note)
    def expect(rx, limit, cmd=False):
        # cmd: the prompt coming back without a match means the command is over, so fail right away
        t0 = time.time(); rx = re.compile(rx, re.S); over = None
        while True:
            t.pump(); s = ANSI.sub("", t.buf)
            m = rx.search(s)
            if m: return True, s
            if BAD.search(s): time.sleep(1); t.pump(); return False, ANSI.sub("", t.buf)
            if cmd and re.search(PROMPT, s) and s.count("\n") > 0:
                over = over or time.time()
                if time.time() - over > 1: return False, s
            else: over = None
            if time.time() - t0 > limit: return False, s
            time.sleep(0.03)
    PROMPT = r"(kernel> |pi> )$"
    if a.no_boot: t.send(b"\r")
    ok, s = expect(PROMPT, (8 if a.no_boot else 100) if a.where == "pi" else 20); fails = 0
    i = s.find("pikernel  Rust"); print(s[max(i, 0):], flush=True)
    if not ok and not (a.where == "pi" and a.no_boot): print("\n!! no prompt"); t.stop(); return 1
    for line in open(a.script).read().splitlines():
        if not line.strip() or line[0] == "#": continue
        limit = 30
        if m := re.match(r"\[(\d+)s\] ", line): limit = int(m[1]); line = line[m.end():]
        if line.startswith("@wait "):
            t1 = time.time() + float(line[6:])
            while time.time() < t1: t.pump(); time.sleep(0.02)
            continue
        if line.startswith("@shot "): t.shot(f"{a.shots}/{line[6:].strip()}"); continue
        if line.startswith("@power"):
            t.power(); ok, s = expect(PROMPT, 100 if a.where == "pi" else 20); i = s.find("pikernel  Rust"); print("\n~~ power cut ~~\n" + s[max(i, 0):], flush=True)
            if not ok: print("!! no prompt after power cut"); fails += 1; break
            continue
        cmd, _, want = line.partition(" => ")
        t.pump(); t.buf = ""; began = time.time()
        if cmd.startswith("@type "):  # at human speed, for the footage
            import random
            for ch in ast.literal_eval("b" + cmd[6:].strip()):
                t.send(bytes([ch])); t1 = time.time() + random.uniform(.03, .09) + (.25 if ch == 13 else 0)
                while time.time() < t1: t.pump(); time.sleep(.005)
        elif cmd.startswith("@raw "): t.send(ast.literal_eval("b" + cmd[5:].strip()))
        else: t.send(cmd.encode() + b"\r")
        if want: ok, s = expect(want, limit, not cmd.startswith(('@raw', '@type')))
        else: ok, s = (True, "") if cmd.startswith(("@raw", "@type")) else expect(r"\n[^\n]*(kernel|pi)> $", limit)
        if want and ok and not cmd.startswith(("@raw", "@type")) and not want.endswith("$"): expect(PROMPT, 5); s = ANSI.sub("", t.buf)
        if not a.q or not ok: print(s, end="", flush=True)
        if time.time() - began > 1.5: print(f"\n   ({time.time() - began:.1f} s: {cmd[:50]})", flush=True)
        if not ok: fails += 1; print(f"\n!! FAIL: {cmd!r} did not give {want!r}", flush=True)
        if BAD.search(s) and not re.search(r"EXCEPTION|PANIC", want): break
    t.stop(); print(f"\n{'ALL PASS' if not fails else str(fails) + ' FAILED'} ({a.where})"); return 1 if fails else 0
sys.exit(main())
