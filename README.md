# Claude's operating system for the Raspberry Pi 4

A small operating system for a real Raspberry Pi 4, written in Rust by Claude Code (Opus 5.6) on
Christmas Eve 2026. There is no Linux underneath and there are no outside Rust libraries. I chose the
goal, plugged things in and answered questions. Claude wrote all the code.

From the Context.md · AI News episode on this experiment. The tag **`ep32`** is exactly what runs in
the video: it builds to the same `kernel8.img`, byte for byte.

![A program written, compiled and run on the Pi](results/screen_compile_and_run.jpg)

## What it can do

- run many programs at once on all four cores, each one walled off from the kernel and from the others
- keep files on a memory card, in its own filesystem (PIFS), built to survive a power cut
- load programs from that card
- a text editor, and a shell with pipes, variables, loops, scripts, history and Tab completion
- `rc`, a compiler for a small part of Rust that runs on the Pi itself
- 29 programs: `ls`, `cat`, `grep`, `sort`, `top`, `edit`, `sh`, `rc` and others

It started from the kernel of an earlier episode, which had 1,287 lines and could only draw a fractal.
This version has 5,631 lines, not counting blank lines and comments: 2,760 in the kernel, 1,522 in the
user library and compiler, 1,349 in the programs.

## What it can't do

- The Pi's USB ports don't work. Every key comes from a PC over a serial cable.
- I have only started it over the network, from a PC. Starting it from the memory card is not tested.
- One folder, no internet, no sound, text only.
- `rc` has no structs, floats, generics or borrow checker.
- It is an experiment. Don't keep anything on it that you need.

## Results

| Test | Where | Result |
|---|---|---|
| Ten kinds of misbehaving program (`crash`) | real Pi | 9 killed, 1 refused by the kernel, everything else kept running |
| Power cut during a save, at random moments | real Pi | 100 cuts, 16,322 confirmed saves, 0 lost, 0 half-written |
| Random programs, `rc` against the real `rustc` | real Pi | 218 of 218 identical, after two fixes |
| Write, compile, run, cut the power, run again | real Pi | same output, 47 files checked, 0 damaged |

**The power cuts.** The raw results are in `results/`. `confirmed` is the last save the Pi reported over
the serial cable, `found` is the version in the file after the restart. In 21 of the 100 cuts the file
is newer than the report, because the save finished and the power went before the Pi could say so. In
three of those the last number was cut off while it was being printed (`saved 223`, file 2232).

**What is not proven.** The riskiest moment is the write of the file list itself. None of the 100 cuts
was seen to hit it. Claude rebuilt that moment in the emulator, stopping one save at six exact points,
and each time the complete old or the complete new file was there. On the real card it is untested. All
cuts were made with one card.

**The compiler.** The first two batches of random programs, in the emulator, gave 243 of 245 and 658 of
661. Both causes (ranges that start with `..=`, and the wording of one error) were fixed before the run
on the Pi.

## Build

Needs Linux on x86-64 and Rust from rustup. I used Rust 1.100.1.

    rustup target add aarch64-unknown-none-softfloat
    rustup component add llvm-tools
    bash kernel/build.sh              # makes kernel/kernel8.img

With Rust 1.100.1 the sha256 of `kernel8.img` is
`a39a4aaf7188b82294c70fcfc115d8fab7792bd604e88ed867c670c027432d3b`.

## Try it in the emulator

Needs `qemu-system-aarch64` with the `raspi4b` machine, and Python 3. `ffmpeg` saves the screenshots.

    truncate -s 1G card.img
    python3 tools/ostest.py qemu tests/disk_install.txt --sd card.img      # format the card, install the programs
    python3 tools/ostest.py qemu tests/final.txt --sd card.img             # the final test from the video
    python3 tools/powercut.py qemu card.img 10                             # ten power cuts during a save

To use it yourself:

    qemu-system-aarch64 -M raspi4b -kernel kernel/kernel8.img -drive file=card.img,if=sd,format=raw -serial mon:stdio

Type `help` for the commands. Ctrl-A, then X, leaves the emulator.

## Run it on a real Pi 4

You need a Pi 4, a 3.3 V USB serial adapter on GPIO 14 and 15, a memory card you can erase, and a PC that
serves files for network boot (DHCP and TFTP, for example with dnsmasq).

1. Put these in the TFTP folder: `kernel8.img`, `boot/config.txt`, and from the official
   [Raspberry Pi firmware](https://github.com/raspberrypi/firmware/tree/master/boot) `start4.elf`,
   `fixup4.dat`, `bcm2711-rpi-4-b.dtb` and `overlays/disable-bt.dtbo`. The firmware is not part of this repo.
2. Start `python3 tools/serial_logger.py` (needs pyserial; set `PI_SERIAL` if the adapter isn't
   `/dev/ttyUSB0`), then `python3 tools/pi-term` in a second terminal.
3. Switch the Pi on. At the `kernel>` prompt type `mkfs`, `mkfs erase`, `install`, `sh`.

**`mkfs erase` wipes the whole memory card**, whatever is on it.

The power-cut test on the real Pi needs a smart plug. Set `PI_POWER` to a command of yours that
understands `on`, `off`, `cycle SECONDS` and `status`, and `PI_TFTP` to the TFTP folder.

## What is where

| Folder | Contents |
|---|---|
| `kernel/` | the kernel: start-up, memory, scheduler, card driver, filesystem, system calls, screen |
| `user/` | the library, the compiler (`src/rc.rs`) and the programs (`src/bin/`) |
| `samples/` | small Rust programs that are put on the card, to compile on the Pi |
| `tests/` | the test scripts, the same ones for the emulator and the real Pi |
| `tools/` | runs on the PC: tests, power cuts, compiler check, serial terminal |
| `results/` | raw results of the power cuts, screenshots |
| `boot/` | the settings file for the Pi's firmware |

The files in `tools/` are lightly adapted from the originals, so that they run from any folder. The kernel
and the programs are unchanged.

## License

MIT, see `LICENSE`. The screen font (`kernel/src/font.bin`) is made from DejaVu Sans Mono and has its own
license, see `LICENSE-FONT`.
