#!/usr/bin/env python3
"""Owns the USB serial adapter (CH340 on the Pi's GPIO14/15 UART) and records everything.

- logs/serial/<date>.log   : one line per received line, prefixed with a local ISO timestamp
- logs/serial/<date>.jsonl : every raw chunk {"t": epoch, "d": text}, for byte-accurate replay in the video
- run/serial.sock          : unix socket; bytes written to it are sent to the Pi (pi-ctl send)
Markers written by pi-ctl go into the same .log file (O_APPEND, one write per line).
"""
import datetime, json, os, socket, sys, threading, time
import serial

LAB = os.path.dirname(os.path.dirname(os.path.realpath(__file__)))
PORT = os.environ.get("PI_SERIAL", "/dev/ttyUSB0")   # better: the fixed name under /dev/serial/by-id/, ttyUSB numbers change when the adapter is plugged in again
BAUD = int(os.environ.get("PI_BAUD", "115200"))
SOCK = os.path.join(LAB, "run", "serial.sock")
LOGDIR = os.path.join(LAB, "logs", "serial")


def now():
    return datetime.datetime.now()


def paths():
    d = now().strftime("%Y-%m-%d")
    return os.path.join(LOGDIR, d + ".log"), os.path.join(LOGDIR, d + ".jsonl")


def open_port():
    while True:
        try:
            return serial.Serial(PORT, BAUD, timeout=0.05)
        except serial.SerialException as e:
            print(f"waiting for {PORT}: {e}", file=sys.stderr)
            time.sleep(2)


ser = open_port()
lock = threading.Lock()


def sock_server():
    os.makedirs(os.path.dirname(SOCK), exist_ok=True)
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(SOCK)
    srv.listen(4)
    while True:
        c, _ = srv.accept()
        # Nothing may end this thread: once the adapter dropped off USB, one write failed, and every key after that was refused.
        try:
            data = b""
            while chunk := c.recv(4096):
                data += chunk
        except OSError:
            continue
        finally:
            c.close()
        sent = "TX"
        try:
            with lock:
                ser.write(data)
        except Exception as e:   # any error: closing the port during a write can fail in several ways
            sent = "TX LOST"   # main() reopens the port; old keys are dropped, never typed late
            print(f"not sent, adapter gone: {e}", file=sys.stderr)
        log_path, _ = paths()
        with open(log_path, "a") as f:
            f.write(f"{now().isoformat(timespec='milliseconds')} >>> {sent} {data!r}\n")


def main():
    global ser
    os.makedirs(LOGDIR, exist_ok=True)
    threading.Thread(target=sock_server, daemon=True).start()
    pending = ""
    while True:
        try:
            b = ser.read(4096)
        except (serial.SerialException, OSError):
            try:
                ser.close()
            except (serial.SerialException, OSError):
                pass
            ser = open_port()
            continue
        if not b:
            if pending and pending_age and time.time() - pending_age > 0.5:
                flush_line(pending)
                pending = ""
            continue
        text = b.decode("utf-8", errors="backslashreplace")
        log_path, raw_path = paths()
        with open(raw_path, "a") as f:
            f.write(json.dumps({"t": round(time.time(), 4), "d": text}) + "\n")
        pending += text
        pending_age_set()
        while "\n" in pending:
            line, pending = pending.split("\n", 1)
            flush_line(line)


pending_age = None


def pending_age_set():
    global pending_age
    pending_age = time.time()


def flush_line(line):
    log_path, _ = paths()
    with open(log_path, "a") as f:
        f.write(f"{now().isoformat(timespec='milliseconds')} | {line.rstrip(chr(13))}\n")


if __name__ == "__main__":
    main()
