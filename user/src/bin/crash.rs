#![no_std]
#![no_main]
use user::*;
entry!(main);

use core::arch::asm;
use core::ptr::{null_mut, read_volatile, write_volatile};

#[inline(never)]
fn recurse(n: u64) -> u64 { let a = core::hint::black_box([n; 64]); recurse(n + 1) + a[3] }

fn main(args: &str) -> i32 {
    println!("crash: about to misbehave ({})", args);
    unsafe {
        match args.trim() {
            "kernel" => write_volatile(0x80000 as *mut u64, 0xDEAD),           // overwrite the kernel's own code
            "read" => { read_volatile(0x1000_0000 as *const u64); }             // read the kernel's heap
            "jump" => core::mem::transmute::<u64, fn()>(0x80000)(),             // run kernel code directly
            "device" => write_volatile(0xFE20_1000 as *mut u32, b'!' as u32),   // drive the serial port behind the kernel's back
            "null" => write_volatile(null_mut::<u64>(), 1),
            "stack" => { recurse(0); }
            "irq" => asm!("msr daifset, #2"),                                   // switch interrupts off to keep the CPU
            "udf" => asm!("udf #0"),
            "code" => write_volatile(main as *const () as *mut u32, 0),         // overwrite its own code
            "syscall" => {                                                      // ask the kernel to do the dirty work
                let r = syscall(2, 0x80000, 8, 0, 0);
                let w = syscall(1, 0x1000_0000, 64, 0, 0);
                println!("read into kernel memory -> {}, print kernel memory -> {} (EFAULT is -14)", r, w);
                return if r == -14 && w == -14 { 0 } else { 1 };
            }
            _ => { println!("crash kernel|read|jump|device|null|stack|irq|udf|code|syscall"); return 2; }
        }
    }
    println!("crash: STILL ALIVE, the kernel did not stop me");
    1
}
