#!/bin/bash
# Build the user programs, pack them into the kernel, and make kernel8.img (raw binary for the Pi 4 firmware).
set -e
cd "$(dirname "$0")"
OC="$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-objcopy"
quiet() { grep -vE '^\s*(Compiling|Finished)' || true; }
T=aarch64-unknown-none-softfloat/release
(cd ../user && cargo build --release 2>&1 | quiet)
{
  echo "pub static PROGRAMS: &[(&str, &[u8])] = &["
  for f in ../user/src/bin/*.rs; do n=$(basename "$f" .rs); [ -f "../user/target/$T/$n" ] || { echo "missing program $n" >&2; exit 1; }
    echo "    (\"$n\", include_bytes!(\"../../user/target/$T/$n\")),"; done
  echo "];"
  # plain files for a new disk: the samples, and anything put into extra/ (test bundles)
  echo "pub static FILES: &[(&str, &[u8])] = &["
  for f in ../samples/*; do echo "    (\"samples/$(basename "$f")\", include_bytes!(\"../../samples/$(basename "$f")\")),"; done
  for f in ../extra/*; do [ -f "$f" ] && echo "    (\"$(basename "$f")\", include_bytes!(\"../../extra/$(basename "$f")\")),"; done
  echo "];"
} > src/programs.rs
cargo build --release 2>&1 | quiet
"$OC" -O binary target/$T/pikernel kernel8.img
echo "kernel8.img $(stat -c %s kernel8.img) bytes sha256=$(sha256sum kernel8.img | cut -c1-16)"
