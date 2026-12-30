#!/usr/bin/env python3
"""Check rc (our compiler, running on our OS) against the real rustc, on random programs and the samples.
  rcfuzz.py gen DIR COUNT SEED           write programs, compile them with rustc (debug), record what each prints
  rcfuzz.py qemu DIR CARD.img            run them on the OS in QEMU and compare; the card must have PIFS + programs on it
  rcfuzz.py pi DIR                       same on the real Pi (the bundle is typed in over serial, so keep it small)
Compared: everything printed, the exit code, and for panics the message and the line number."""
import glob, importlib.util, json, os, random, re, subprocess, sys, time
LAB = os.path.dirname(os.path.dirname(os.path.realpath(__file__)))
class G:
    def __init__(s, seed): s.r = random.Random(seed); s.n = 0; s.out = []; s.funcs = []; s.ind = 0; s.budget = 0
    def w(s, t): s.out.append("    " * s.ind + t)
    def name(s, p="v"): s.n += 1; return f"{p}{s.n}"
    def lit(s, t):
        r = s.r
        if t == "bool": return r.choice(["true", "false"])
        if t == "usize": return f"{r.choice([0, 1, 2, 3, 7, 8, 10, 63, 64, 100, 255, 4096, r.randrange(1 << 20), r.randrange(1 << 40)])}usize"
        v = r.choice([0, 1, 2, 3, 5, -1, -2, -7, 10, 63, 100, 1000, r.randrange(-1 << 20, 1 << 20), r.randrange(-1 << 45, 1 << 45)]); return f"({v}i64)" if v < 0 else f"{v}i64"
    def vars(s, t, mut=False): return [n for n, ty, m in s.sc if ty == t and (m or not mut)]
    def arrs(s, t, mut=False): return [(n, m) for n, ty, m in s.sc if ty == "[" + t and (m or not mut)]
    def idx(s, a, d):
        return s.e("usize", 0) if s.r.random() < .004 else f"({s.e('usize', d)}) % {a}.len()"
    def e(s, t, d=3):
        r = s.r; vs = s.vars(t); ar = s.arrs(t)
        if d <= 0 or r.random() < .15:
            if ar and r.random() < .3: a = r.choice(ar)[0]; return f"{a}[{s.idx(a, 0)}]"
            return r.choice(vs) if vs and r.random() < .75 else s.lit(t)
        k = r.random()
        if t == "bool":
            if k < .5: u = r.choice(["i64", "usize"]); return f"({s.e(u, d-1)} {r.choice(['<', '>', '<=', '>=', '==', '!='])} {s.e(u, d-1)})"
            if k < .8: return f"({s.e(t, d-1)} {r.choice(['&&', '||', '&', '|', '^', '==', '!='])} {s.e(t, d-1)})"
            if k < .9: return f"!{s.e(t, d-1)}"
        o = "usize" if t == "i64" else "i64"
        if t != "bool":
            if k < .14: return f"{s.p(t, d)}.wrapping_{r.choice(['add', 'sub', 'mul'])}({s.e(t, d-1)})"
            if k < .34: return f"({s.e(t, d-1)} {r.choice('&|^')} {s.e(t, d-1)})"
            if k < .46: return f"({s.e(t, d-1)} % {s.e(t, d-1) if r.random() < .04 else str(r.randrange(1, 9999))} {r.choice('+*' if t == 'usize' and r.random() < .9 else '+-*')} {r.randrange(1, 50)})"
            if k < .53: return f"({s.e(t, d-1)} / {s.e(t, d-1) if r.random() < .04 else str(r.randrange(1, 99))})"
            if k < .58: return f"({s.e(t, d-1)} {r.choice(['+', '-', '*'])} {s.e(t, d-1)})" if r.random() < .06 else f"({s.e(t, d-1)} % 100000 + 100000 {r.choice(['+', '-', '*'])} ({s.e(t, d-1)} % 99999))"
            if k < .66: return f"({s.e(t, d-1)} >> {r.choice([str(r.randrange(66 if r.random() < .05 else 64)), f'({s.e(chr(117)+chr(115)+chr(105)+chr(122)+chr(101), 0)} % 64)' if t == 'usize' or r.random() < .1 else '7'])})"
            if k < .69: return f"({s.e(t, d-1)} << {r.randrange(9)})"
            if k < .75: return f"{s.p(t, d)}.{r.choice(['min', 'max'])}({s.e(t, d-1)})"
            if k < .79: return f"({s.e(o, d-1)} as {t})"
            if k < .82: return f"({s.e('bool', d-1)} as {t})"
            if k < .84: return f"({s.e(t, d-1)} % 16).pow({r.randrange(12 if r.random() < .95 else 30)})" if r.random() < .8 else f"({s.e(t, d-1)} % 16).pow(({s.e(t, 0)} & 7) as u32)"
            if k < .86 and t == "i64": return f"(-{s.e(t, d-1)})"
            if k < .88 and t == "i64": return f"{s.p(t, d)}.abs()"
            if k < .90: return f"!{s.e(t, d-1)}"
        if k < .94: return f"(if {s.e('bool', d-1)} {{ {s.e(t, d-1)} }} else {{ {s.e(t, d-1)} }})"
        f = [f for f in s.funcs if f[2] == t]
        if f: return s.call(r.choice(f), d)
        if t != "bool" and k < .97: return f"(match {s.e('i64', d-1)} {{ {r.randrange(-3, 0)}..={r.randrange(0, 9)} => {s.e(t, d-1)}, 10 | {r.randrange(11, 99)} => {s.e(t, 0)}, _ => {s.e(t, d-1)} }})"
        return s.lit(t)
    def p(s, t, d): return f"({s.e(t, d-1)})"
    def call(s, f, d):
        a = []
        noarr = any(p.startswith("&mut") for p in f[1])
        keep = s.sc
        for p in f[1]:
            if p.startswith("&"):
                m = p.startswith("&mut"); t = p[p.index("[")+1:-1]; c = [x for x in keep if x[1] == "[" + t and (x[2] or not m)]
                if not c: a.append(("&mut " if m else "&") + "[" + ", ".join(s.lit(t) for _ in range(3)) + "]"); return s.lit(f[2]) if f[2] else None
                n = s.r.choice(c)[0]; a.append(f"&{'mut ' if m else ''}{n}{s.r.choice(['', '[..]', '[1..]', '[..2]', '[1..3]', '[..=1]']) or '[..]'}")
            else:
                if noarr: s.sc = [x for x in keep if x[1][0] != "["]; fs, s.funcs = s.funcs, []
                a.append(s.e(p, d - 2 if d > 1 else 0))
                if noarr: s.sc = keep; s.funcs = fs
        s.sc = keep
        return f"{f[0]}({', '.join(a)})"
    def show(s):
        t = s.r.choice(["i64", "usize", "bool"]); f = s.r.choice(["", "", "", ":>12", ":<9", ":^7", ":3"] + ([":06"] if t != "bool" else []))
        v = s.vars(t)
        if v and s.r.random() < .4: s.w(f'println!("{s.r.choice(["", "x = ", "{{}} "])}{{{s.r.choice(v)}{f}}}|");')
        else: s.w(f'println!("{{{f}}} {{}}", {s.e(t)}, {s.r.choice([chr(34) + "s t" + chr(34), s.e(s.r.choice(["i64", "bool"]), 1)])});')
    def body(s, d, n, loop=None):
        save = list(s.sc); s.ind += 1
        for _ in range(n):
            s.stmt(d, loop)
        s.ind -= 1; s.sc = save
    def stmt(s, d, loop):
        r = s.r; k = r.random(); t = r.choice(["i64", "i64", "usize", "usize", "bool"])
        if k < .2:
            n = s.name() if r.random() < .85 or not s.sc else r.choice([x[0] for x in s.sc]); m = r.random() < .7
            x = s.e(t); s.w(f"let {'mut ' if m else ''}{n}: {t} = {x};"); s.sc = [v for v in s.sc if v[0] != n] + [(n, t, m)]
        elif k < .26:
            n = s.name("a"); m = r.random() < .8
            s.w(f"let {'mut ' if m else ''}{n} = " + (f"[{s.e(t, 1)}; {r.randrange(3, 40)}];" if r.random() < .5 else "[" + ", ".join(s.lit(t) if t != "bool" else s.lit(t) for _ in range(r.randrange(3, 9))) + "];")); s.sc.append((n, "[" + t, m))
        elif k < .46:
            v = s.vars(t, True); a = s.arrs(t, True)
            if t == "bool": op = r.choice(["=", "&=", "|=", "^="])
            else: op = r.choice(["=", "=", "=", "^=", "&=", "|=", "+=", "-=", "%=", "/=", ">>="])
            x = str(r.randrange(1, 500)) if op in ("%=", "/=") and r.random() < .95 else s.e(t) if op != ">>=" else str(r.randrange(60))
            if op in ("+=", "-="): op = "+=" if t == "usize" and r.random() < .95 else op; x = f"{s.e(t, 1)} % 1000"
            if a and (not v or r.random() < .5): n = r.choice(a)[0]; s.w(f"{n}[{s.idx(n, 1)}] {op} {x};")
            elif v: s.w(f"{r.choice(v)} {op} {x};")
            else: s.show()
        elif k < .62 or d <= 0: s.show()
        elif k < .74:
            s.w(f"if {s.e('bool')} {{"); s.body(d-1, r.randrange(1, 4), loop)
            if r.random() < .6: s.w("} else {"); s.body(d-1, r.randrange(1, 3), loop)
            s.w("}")
        elif k < .9:
            n = s.name("i"); u = r.choice(["i64", "usize"]); lo = r.randrange(0, 5) - (3 if u == "i64" else 0); hi = lo + r.randrange(-1 if lo > 0 else 0, 7)
            rng = f"{lo}{u}{r.choice(['..', '..='])}{hi}"; rng = r.choice([rng, rng, f"({rng}).rev()", f"({rng}).step_by({r.randrange(1, 5)})"])
            lab = s.name("l") if r.random() < .3 else None
            s.w(f"{chr(39) + lab + ': ' if lab else ''}for {n} in {rng} {{"); s.sc.append((n, u, False)); s.body(d-1, r.randrange(1, 4), (loop or []) + [lab]); s.sc = [x for x in s.sc if x[0] != n]; s.w("}")
        elif k < .95:
            n = s.name("w"); s.w(f"let mut {n} = {r.randrange(1, 6)}usize;"); s.w(f"while {n} > 0 {{"); s.ind += 1; s.w(f"{n} -= 1;"); s.ind -= 1; s.sc.append((n, "usize", False)); s.body(d-1, r.randrange(1, 4), (loop or []) + [None]); s.w("}")
        elif loop:
            lab = r.choice([l for l in loop if l] or [""]); s.w(f"if {s.e('bool', 1)} {{ {r.choice(['break', 'continue'])}{' ' + chr(39) + lab if lab and r.random() < .6 else ''}; }}")
        else:
            n = s.name(); s.w(f"let mut {n}: usize = 0;"); s.w(f"let {n}r: i64 = loop {{ {n} += {r.randrange(1, 4)}; if {n} > {r.randrange(1, 20)} {{ break {s.e('i64', 1)}; }} }};"); s.sc += [(n, "usize", True), (n + "r", "i64", False)]
    def program(s):
        r = s.r
        for _ in range(r.randrange(0, 4)):
            n = s.name("f"); ps = [r.choice(["i64", "usize", "bool", "&[i64]", "&mut [i64]", "&mut [usize]", "&[bool]"]) for _ in range(r.randrange(0, 5))]
            while sum(2 if p[0] == "&" else 1 for p in ps) > 8: ps.pop()
            ret = r.choice(["i64", "usize", "bool"]); s.sc = [(s.name("p"), p, False) for p in ps]
            s.w(f"fn {n}({', '.join(f'{a}: {t}' for a, t, _ in s.sc)}) -> {ret} {{")
            s.sc = [(a, "[" + t[t.index("[")+1:-1], "mut" in t) if t[0] == "&" else (a, t, m) for a, t, m in s.sc]; keep = list(s.sc)
            s.body(1, r.randrange(0, 4)); s.sc = keep; s.ind = 1
            if r.random() < .3: s.w(f"if {s.e('bool')} {{ return {s.e(ret, 1)}; }}")
            s.w(s.e(ret)); s.ind = 0; s.w("}"); s.w(""); s.funcs.append((n, ps, ret))
        s.sc = []; s.w("fn main() {"); s.body(3, r.randrange(6, 16)); s.w("}")
        return "\n".join(s.out) + "\n"

def gen(d, count, seed):
    os.makedirs(d, exist_ok=True)
    for f in glob.glob(d + "/*.rs"): os.remove(f)
    progs = {f"r{i:03}": G(seed * 100000 + i).program() for i in range(count)}
    progs |= {os.path.basename(f)[:-3]: open(f).read() for f in sorted(glob.glob(LAB + "/samples/*.rs")) if "uptime_ms" not in open(f).read()}
    host = "#![allow(warnings, arithmetic_overflow, unconditional_panic, overflowing_literals)]\n"
    os.makedirs(d + "/p", exist_ok=True)
    while True:  # drop the few programs real Rust refuses (borrow checker, constant errors)
        for n, s in progs.items(): open(f"{d}/p/{n}.rs", "w").write(re.sub(r"^fn main", "pub fn main", s, flags=re.M))
        m = host + "".join(f'#[path = "p/{n}.rs"] mod {n};\n' for n in progs) + "fn main() { match std::env::args().nth(1).unwrap().as_str() {" + "".join(f'"{n}" => {n}::main(),' for n in progs) + "_ => {} } }\n"
        open(d + "/all.rs", "w").write(m)
        c = subprocess.run(["rustc", "--edition=2021", "-Cdebuginfo=0", "-Coverflow-checks=on", "-o", d + "/all", d + "/all.rs"], capture_output=True, text=True)
        if c.returncode == 0: break
        bad = set(re.findall(r"--> \S*?/p/(\w+)\.rs", c.stderr)) & set(progs); assert bad, c.stderr[-3000:]
        if len(bad) > count * .9: sys.exit(c.stderr[:3000])
        for b in bad: del progs[b]
    want = {}
    for n in progs:
        x = subprocess.run([d + "/all", n], capture_output=True, timeout=20); e = x.stderr.decode()
        m = re.search(r"panicked at \S*?:(\d+):\d+:\n([^\n]*)", e); want[n] = [x.stdout.decode(), x.returncode, m and [int(m[1]), m[2]]]
    json.dump(want, open(d + "/want.json", "w")); open(d + "/bundle", "w").write("".join(f"//// {n}\n{s}" for n, s in progs.items()))
    print(f"{len(progs)} programs accepted by rustc ({count + 6 - len(progs)} dropped), {sum(1 for w in want.values() if w[2])} of them panic; {os.path.getsize(d + '/bundle') // 1024} KiB")

def check(d, where, img=None):
    src = open(LAB + "/tools/ostest.py").read().replace("sys.exit(main())", ""); o = type(sys)("o"); o.__file__ = LAB + "/tools/ostest.py"; exec(compile(src, "ostest", "exec"), o.__dict__)
    want = json.load(open(d + "/want.json"))
    if img:
        spec = importlib.util.spec_from_file_location("pifs", LAB + "/tools/pifs.py"); pf = importlib.util.module_from_spec(spec); spec.loader.exec_module(pf); pf.add(img, {"bundle": open(d + "/bundle", "rb").read()})
    t = o.Qemu(img) if where == "qemu" else o.Pi(False, "")
    if where == "pi": t.send(b"\r")
    def wait(rx, lim):
        t0 = time.time()
        while time.time() - t0 < lim:
            t.pump()
            if re.search(rx, o.ANSI.sub("", t.buf)[-3000:]): return o.ANSI.sub("", t.buf)
            time.sleep(.05)
        print(t.buf[-2000:]); sys.exit("timeout")
    wait(r"pi> $", 20); t.buf = ""; t.send(b"suite bundle\r"); s = wait(r"SUITE DONE", 170).replace("\r\n", "\n"); t.stop(); bad = 0
    for n, (out, code, pan) in want.items():
        m = re.search(rf"<<<{n}\n(.*?)>>>{n} (\w+) (.*?)\n", s, re.S)
        if not m: got = ("?", "no result", None)
        else:
            text = m[1]; g = re.search(r"\n?program panicked at line (\d+): ([^\n]*)\n$", text)
            if g: text = text[:g.start()]
            got = (text, m[2] + " " + m[3], g and [int(g[1]), g[2]])
        exp = (out, f"exit {code}", pan)
        strip = lambda p: p and [0 if 'exponentiate' in p[1] else p[0],  # rustc names a line inside its own library there
            re.sub(r"(range|slice).*|assertion.*", r"\1", p[1])]
        if (got[0].rstrip("\n"), got[1], strip(got[2])) != (exp[0].rstrip("\n"), exp[1], strip(exp[2])):
            bad += 1
            if bad <= 6: print(f"--- {n}\n  rustc: {exp[1]} {exp[2]} {exp[0][-160:]!r}\n  rc:    {got[1]} {got[2]} {got[0][-160:]!r}")
    print(f"{where}: {len(want)} programs, {len(want) - bad} identical, {bad} different"); return bad > 0
if __name__ == "__main__":
    a = sys.argv
    sys.exit(gen(a[2], int(a[3]), int(a[4])) if a[1] == "gen" else check(a[2], a[1], a[3] if len(a) > 3 else None))
