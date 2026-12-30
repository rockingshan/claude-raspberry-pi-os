//! Entry point. The Pi 4 firmware loads kernel8.img at 0x80000 and jumps here on core 0
//! (cores 1-3 wait in the firmware's spin table). x0 holds the device tree address.
//! We arrive in EL2 (hypervisor level) and drop to EL1, where the kernel runs.
core::arch::global_asm!(
    r#"
.section .text.boot
.global _start
_start:
    mrs     x5, mpidr_el1
    and     x5, x5, #3
    cbz     x5, 2f
1:  wfe                         // any other core: park (SMP comes later)
    b       1b
2:  mov     x19, x0             // keep the DTB pointer
    ldr     x5, =__stack_top
    adr     x7, el1_entry
    b       drop_to_el1

// Cores 1-3 start here once core 0 writes this address into the firmware's spin table.
.global secondary_entry
secondary_entry:
    mrs     x20, mpidr_el1
    and     x20, x20, #3
    ldr     x5, =__stack_top
    sub     x5, x5, x20, lsl #16      // 64 KiB stack per core
    adr     x7, secondary_el1
    b       drop_to_el1
secondary_el1:
    mov     sp, x5
    mov     x0, x20
    bl      secondary_main
1:  wfe
    b       1b

// x5 = stack top, x7 = where to continue in EL1
drop_to_el1:
    mrs     x6, CurrentEL
    lsr     x6, x6, #2
    cmp     x6, #2
    b.ne    8f
    adr     x6, el2_vectors          // diagnostic: catch anything that lands in EL2
    msr     vbar_el2, x6
    mov     x6, #(1 << 31)      // HCR_EL2.RW: EL1 is AArch64
    msr     hcr_el2, x6
    mrs     x6, cnthctl_el2
    orr     x6, x6, #3          // EL1 may use the physical timer and counter
    msr     cnthctl_el2, x6
    msr     cntvoff_el2, xzr
    msr     cpacr_el1, xzr      // FP/SIMD off: kernel and programs are integer-only, so no FP state to switch
    ldr     x6, =0x30d00800     // SCTLR_EL1: RES1 bits, MMU and caches off
    msr     sctlr_el1, x6
    msr     sp_el1, x5
    mov     x6, #0x3c5          // SPSR: EL1h, interrupts masked
    msr     spsr_el2, x6
    msr     elr_el2, x7
    eret
8:  br      x7
el1_entry:
    mov     sp, x5
    ldr     x5, =__bss_start
    ldr     x6, =__bss_end
3:  cmp     x5, x6
    b.hs    4f
    str     xzr, [x5], #8
    b       3b
4:  mov     x0, x19
    bl      kernel_main
5:  wfe
    b       5b

// Diagnostic EL2 vectors: print "[EL2 vector N ESR=xxxxxxxx]" on the PL011 and stop.
.macro EL2V n
    .balign 0x80
    mov     x9, #\n
    b       el2_report
.endm
.balign 0x800
el2_vectors:
    EL2V 0
    EL2V 1
    EL2V 2
    EL2V 3
    EL2V 4
    EL2V 5
    EL2V 6
    EL2V 7
    EL2V 8
    EL2V 9
    EL2V 10
    EL2V 11
    EL2V 12
    EL2V 13
    EL2V 14
    EL2V 15
el2_report:
    ldr     x10, =0xFE201000
    adr     x11, el2_msg
6:  ldrb    w12, [x11], #1
    cbz     w12, 7f
    bl      el2_putc
    b       6b
7:  add     w12, w9, #'A'           // vector index as a letter: A=0 ... F=5 (IRQ, current EL, SPx)
    bl      el2_putc
    mov     w12, #' '
    bl      el2_putc
    mrs     x13, esr_el2
    mov     x14, #28
8:  lsr     x15, x13, x14
    and     x15, x15, #0xF
    cmp     x15, #10
    add     x16, x15, #'0'
    add     x17, x15, #('a' - 10)
    csel    x12, x16, x17, lo
    bl      el2_putc
    subs    x14, x14, #4
    b.pl    8b
    mov     w12, #']'
    bl      el2_putc
9:  wfe
    b       9b
el2_putc:
    ldr     w15, [x10, #0x18]
    tbnz    w15, #5, el2_putc
    str     w12, [x10]
    ret
el2_msg:
    .asciz "\r\n[EL2 vector "
    .balign 4
"#
);
