//! EL1 exception vectors: every interrupt, fault and system call saves the registers and lands in `exception_handler`.
//! A fault in a user program ends that program. A fault in the kernel stops the machine with a report
//! (ESR = cause, ELR = where, FAR = faulting address).
use core::arch::{asm, global_asm};

#[repr(C)]
pub struct Frame {
    pub x: [u64; 31],
    pub elr: u64,
    pub spsr: u64,
    pub esr: u64,
    pub far: u64,
    pub sp_el0: u64,
}

global_asm!(
    r#"
.macro VENTRY kind
    .balign 0x80
    sub     sp, sp, #288
    stp     x0, x1, [sp, #0]
    mov     x0, #\kind
    b       save_rest
.endm

.section .text
.balign 0x800
.global exception_vectors
exception_vectors:
    VENTRY 0  // current EL, SP_EL0: sync
    VENTRY 1  //   irq
    VENTRY 2  //   fiq
    VENTRY 3  //   serror
    VENTRY 4  // current EL, SP_ELx: sync
    VENTRY 5  //   irq
    VENTRY 6  //   fiq
    VENTRY 7  //   serror
    VENTRY 8  // lower EL, AArch64: sync
    VENTRY 9  //   irq
    VENTRY 10 //   fiq
    VENTRY 11 //   serror
    VENTRY 12 // lower EL, AArch32
    VENTRY 13
    VENTRY 14
    VENTRY 15

save_rest:
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30, [sp, #240]
    mrs     x1, elr_el1
    mrs     x2, spsr_el1
    stp     x1, x2, [sp, #248]
    mrs     x1, esr_el1
    mrs     x2, far_el1
    stp     x1, x2, [sp, #264]
    mrs     x1, sp_el0
    str     x1, [sp, #280]
    // the stp x0,x1 at entry stored the original x0/x1; kind is in x0 now
    mov     x1, sp
    bl      exception_handler
    ldp     x1, x2, [sp, #248]
    msr     elr_el1, x1
    msr     spsr_el1, x2
    ldr     x1, [sp, #280]
    msr     sp_el0, x1
    ldp     x0, x1, [sp, #0]
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    ldp     x16, x17, [sp, #128]
    ldp     x18, x19, [sp, #144]
    ldp     x20, x21, [sp, #160]
    ldp     x22, x23, [sp, #176]
    ldp     x24, x25, [sp, #192]
    ldp     x26, x27, [sp, #208]
    ldp     x28, x29, [sp, #224]
    ldr     x30, [sp, #240]
    add     sp, sp, #288
    eret
"#
);

pub fn init() {
    extern "C" { static exception_vectors: u8; }
    unsafe {
        asm!("msr vbar_el1, {}", "isb", in(reg) &exception_vectors as *const u8 as u64);
    }
}

const KINDS: [&str; 16] = [
    "sync (EL1, SP0)", "IRQ (EL1, SP0)", "FIQ (EL1, SP0)", "SError (EL1, SP0)",
    "sync (EL1)", "IRQ (EL1)", "FIQ (EL1)", "SError (EL1)",
    "sync (EL0)", "IRQ (EL0)", "FIQ (EL0)", "SError (EL0)",
    "sync (AArch32)", "IRQ (AArch32)", "FIQ (AArch32)", "SError (AArch32)",
];

fn ec_name(ec: u64) -> &'static str {
    match ec {
        0x00 => "unknown / undefined instruction",
        0x01 => "trapped WFI/WFE",
        0x15 => "SVC (system call)",
        0x20 | 0x21 => "instruction abort",
        0x22 => "PC alignment fault",
        0x24 | 0x25 => "data abort",
        0x26 => "SP alignment fault",
        0x2F => "SError",
        0x3C => "BRK (breakpoint)",
        _ => "other",
    }
}

fn dfsc_name(iss: u64) -> &'static str {
    match iss & 0x3F {
        0x04..=0x07 => "translation fault",
        0x09..=0x0B => "access flag fault",
        0x0D..=0x0F => "permission fault",
        0x10 => "synchronous external abort",
        0x21 => "alignment fault",
        _ => "",
    }
}

const FROM_USER: core::ops::RangeInclusive<u64> = 8..=15;

#[no_mangle]
extern "C" fn exception_handler(kind: u64, f: &mut Frame) {
    let ec = f.esr >> 26;
    if kind == 5 || kind == 9 {
        crate::irq::handle();
    } else if kind == 8 && ec == 0x15 {
        unsafe { asm!("msr daifclr, #2") }; // system calls can be interrupted and can sleep
        crate::syscall::handle(f);
        unsafe { asm!("msr daifset, #2") };
    } else if FROM_USER.contains(&kind) {
        unsafe { asm!("msr daifclr, #2") };
        user_fault(f);
    } else {
        kernel_fault(kind, f);
    }
    if FROM_USER.contains(&kind) { crate::task::stop_point(); }
    if FROM_USER.contains(&kind) && crate::task::killed() {
        crate::task::exit(130);
    }
}

/// A program did something it may not do. Report it, end it, carry on.
fn user_fault(f: &Frame) -> ! {
    let ec = f.esr >> 26;
    let iss = f.esr & 0x1FF_FFFF;
    let mut b = [0u8; 160];
    let what = match ec {
        0x24 => crate::fmt_into(&mut b, format_args!("tried to {} {:#x} ({}): {}", if iss & 0x40 != 0 { "write" } else { "read" }, f.far, region(f.far), dfsc_name(iss))),
        0x20 => crate::fmt_into(&mut b, format_args!("tried to execute {:#x} ({}): {}", f.far, region(f.far), dfsc_name(iss))),
        0x18 => "tried to use a privileged register",
        0x07 => "tried to use floating point, which this OS doesn't offer",
        _ => ec_name(ec),
    };
    println!("\x1b[31m[kernel] killed {} (pid {}): {}\x1b[0m", crate::task::current_name(), crate::task::current_id(), what);
    println!("\x1b[90m         at instruction {:#x}, ESR {:#010x}. Everything else keeps running.\x1b[0m", f.elr, f.esr);
    crate::task::exit(139)
}

fn region(a: u64) -> &'static str {
    use crate::vm::*;
    match a {
        0..=0xFFF => "null pointer",
        0x1000..=0xFFFF_FFFF => "kernel memory",
        _ if a >= STACK_TOP - (STACK_PAGES + 4) * 4096 && a < STACK_TOP - STACK_PAGES * 4096 => "below its stack: overflow",
        USER_BASE..=0x1_3FFF_FFFF => "its own address range",
        _ => "outside its memory",
    }
}

fn kernel_fault(kind: u64, f: &Frame) -> ! {
    let ec = f.esr >> 26;
    let iss = f.esr & 0x1FF_FFFF;
    crate::uart::emergency();
    println!("\n*** KERNEL EXCEPTION on core {}: {} ***", crate::task::cpu_id(), KINDS[kind as usize & 15]);
    println!("  ESR_EL1 {:#010x}  EC {:#04x} = {}  {}", f.esr, ec, ec_name(ec), if (0x20..=0x25).contains(&ec) { dfsc_name(iss) } else { "" });
    println!("  ELR_EL1 {:#018x}  (instruction)", f.elr);
    println!("  FAR_EL1 {:#018x}  (address)", f.far);
    println!("  SPSR    {:#010x}", f.spsr);
    for i in (0..30).step_by(3) {
        println!("  x{:<2} {:#018x}  x{:<2} {:#018x}  x{:<2} {:#018x}", i, f.x[i], i + 1, f.x[i + 1], i + 2, f.x[i + 2]);
    }
    println!("  x30 {:#018x}  sp {:#018x}", f.x[30], f as *const Frame as u64 + 288);
    println!("FAULT HALT");
    crate::display::emergency_flush();
    loop { unsafe { asm!("wfe") } }
}
