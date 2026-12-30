//! Preemptive scheduler for all four cores (design from the Ep 7 x86 kernel, ported and extended with real blocking).
//! Each task has its own kernel stack. Every core's 100 Hz timer interrupt may switch tasks; a preempted task later
//! returns through its own interrupt frame. One global lock protects the task list; it is taken before a switch and
//! released by whichever task resumes, so a half-saved task can never be picked up by another core.
//! A user program is a task that also owns an address space and drops to EL0 on its first run.
use crate::pipe::Io;
use crate::vm::AddressSpace;
use crate::{mmu, smp, sync};
use alloc::{boxed::Box, string::String, vec::Vec};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, Ordering::*};

const STACK_SIZE: usize = 64 * 1024;
const MAX_EXITS: usize = 128;
const EXIT_CHAN: usize = 2;
const STOP_CHAN: usize = 3;
/// wait_or_stop: the program was paused with Ctrl-Z, it hasn't ended.
pub const STOPPED: i64 = -1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State { Ready, Running, Sleeping, Blocked, Dead }

pub struct Task {
    id: usize,
    name: String,
    state: State,
    sp: usize,
    stack: Option<Box<[u8]>>,
    l1: u64,
    pub aspace: Option<AddressSpace>,
    user: (u64, u64, u64, u64), // entry, stack pointer, x0, x1
    idle: bool,
    cpu: usize,
    cpu_mask: u32,
    wake_at: u64,
    chan: usize,
    killed: bool,
    stop: bool,   // Ctrl-Z: parks when it would return to user mode, so never while it holds a kernel lock
    group: usize, // programs started by one command line; Ctrl-C and Ctrl-Z act on all of them
    io: Io,
    ran: u64, // counter ticks spent on a core
    since: u64,
}

pub struct Info { pub id: usize, pub name: String, pub state: State, pub user: bool, pub cpu: usize, pub cpu_mask: u32, pub ms: u64, pub stop: bool }

struct Cpu { current: *mut Task, idle: Option<Box<Task>> }

pub struct Scheduler { tasks: Vec<Box<Task>>, cpus: [Cpu; 4], rr: usize, next_id: usize, exits: Vec<(usize, i32)> }

static mut SCHED: Scheduler = Scheduler {
    tasks: Vec::new(), cpus: [const { Cpu { current: core::ptr::null_mut(), idle: None } }; 4], rr: 0, next_id: 1, exits: Vec::new(),
};
static LOCK: AtomicBool = AtomicBool::new(false);

global_asm!(r#"
.section .text
.global switch_context
switch_context:                 // x0 = where to save the old stack pointer, x1 = new stack pointer
    sub     sp, sp, #96
    stp     x19, x20, [sp, #0]
    stp     x21, x22, [sp, #16]
    stp     x23, x24, [sp, #32]
    stp     x25, x26, [sp, #48]
    stp     x27, x28, [sp, #64]
    stp     x29, x30, [sp, #80]
    mov     x9, sp
    str     x9, [x0]
    mov     sp, x1
    ldp     x19, x20, [sp, #0]
    ldp     x21, x22, [sp, #16]
    ldp     x23, x24, [sp, #32]
    ldp     x25, x26, [sp, #48]
    ldp     x27, x28, [sp, #64]
    ldp     x29, x30, [sp, #80]
    add     sp, sp, #96
    ret

.global task_trampoline
task_trampoline:                // first code of a new task; its function is in x19
    mov     x0, x19
    bl      task_start

.global enter_user
enter_user:                     // x0 entry, x1 user sp, x2/x3 program arguments, x4 top of this task's kernel stack
    msr     daifset, #2
    msr     elr_el1, x0
    msr     sp_el0, x1
    msr     spsr_el1, xzr       // EL0, interrupts on
    mov     sp, x4
    mov     x0, x2
    mov     x1, x3
    mov     x2, xzr
    mov     x3, xzr
    mov     x4, xzr
    mov     x5, xzr
    mov     x6, xzr
    mov     x7, xzr
    mov     x8, xzr
    mov     x9, xzr
    mov     x10, xzr
    mov     x11, xzr
    mov     x12, xzr
    mov     x13, xzr
    mov     x14, xzr
    mov     x15, xzr
    mov     x16, xzr
    mov     x17, xzr
    mov     x18, xzr
    mov     x19, xzr
    mov     x20, xzr
    mov     x21, xzr
    mov     x22, xzr
    mov     x23, xzr
    mov     x24, xzr
    mov     x25, xzr
    mov     x26, xzr
    mov     x27, xzr
    mov     x28, xzr
    mov     x29, xzr
    mov     x30, xzr
    eret
"#);

extern "C" {
    fn switch_context(old: *mut usize, new: usize);
    fn task_trampoline();
    fn enter_user(entry: u64, sp: u64, a0: u64, a1: u64, kstack: u64) -> !;
}

pub fn cpu_id() -> usize {
    let m: u64;
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) m) };
    (m & 3) as usize
}

fn lock() { while LOCK.swap(true, Acquire) { core::hint::spin_loop(); } }
fn unlock() { LOCK.store(false, Release); }
unsafe fn sched() -> &'static mut Scheduler { &mut *core::ptr::addr_of_mut!(SCHED) }

fn with<R>(f: impl FnOnce(&mut Scheduler) -> R) -> R {
    let on = sync::irq_save();
    lock();
    let r = f(unsafe { sched() });
    unlock();
    sync::irq_restore(on);
    r
}

impl Scheduler {
    fn cur(&mut self) -> &'static mut Task { unsafe { &mut *self.cpus[cpu_id()].current } }
}

fn blank(id: usize, name: &str) -> Task {
    Task { id, name: String::from(name), state: State::Ready, sp: 0, stack: None, l1: mmu::kernel_l1(), aspace: None,
           user: (0, 0, 0, 0), idle: false, cpu: 0, cpu_mask: 0, wake_at: 0, chan: 0, killed: false, stop: false, group: 0, io: Io::default(), ran: 0, since: 0 }
}

/// Turn whatever this core is running now into its idle task. Interrupts must still be off.
pub fn init_cpu() {
    let cpu = cpu_id();
    with(|s| {
        let mut t = Box::new(blank(0, "idle"));
        t.state = State::Running;
        t.idle = true;
        t.cpu = cpu;
        t.since = crate::counter().0;
        s.cpus[cpu].current = &mut *t;
        s.cpus[cpu].idle = Some(t);
    });
}

pub fn idle_loop() -> ! { loop { unsafe { asm!("wfi") } } }

fn spawn_inner(name: &str, f: fn(), user: Option<(AddressSpace, (u64, u64, u64, u64))>, group: usize, io: Io) -> usize {
    let stack = alloc::vec![0u8; STACK_SIZE].into_boxed_slice();
    let sp = stack_top(&stack) - 96;
    unsafe {
        *(sp as *mut usize) = f as usize;                                             // x19
        *((sp + 88) as *mut usize) = task_trampoline as *const () as usize;           // x30
    }
    let mut t = Box::new(blank(0, name));
    t.sp = sp;
    t.stack = Some(stack);
    t.io = io;
    if let Some((a, u)) = user {
        t.l1 = a.l1;
        t.aspace = Some(a);
        t.user = u;
    }
    with(|s| {
        t.id = s.next_id;
        s.next_id += 1;
        let id = t.id;
        t.group = if group == 0 { id } else { group };
        s.tasks.push(t);
        id
    })
}

fn stack_top(s: &[u8]) -> usize { (s.as_ptr() as usize + s.len()) & !15 }

pub fn spawn(name: &str, f: fn()) -> usize { spawn_inner(name, f, None, 0, Io::default()) }

pub fn spawn_user(name: &str, a: AddressSpace, entry: u64, sp: u64, a0: u64, a1: u64, group: usize, io: Io) -> usize {
    spawn_inner(name, user_main, Some((a, (entry, sp, a0, a1))), group, io)
}

fn user_main() {
    let (u, top) = with(|s| { let t = s.cur(); (t.user, stack_top(t.stack.as_ref().unwrap())) });
    unsafe { enter_user(u.0, u.1, u.2, u.3, top as u64) }
}

#[no_mangle]
extern "C" fn task_start(f: usize) -> ! {
    unlock(); // held by whoever switched to us
    unsafe { asm!("msr daifclr, #2") };
    let f: fn() = unsafe { core::mem::transmute(f) };
    f();
    exit(0)
}

/// Pick the next task and switch to it. Lock held, interrupts off. Returns when this task runs again.
unsafe fn switch() {
    let s = sched();
    let cpu = cpu_id();
    let cur = s.cpus[cpu].current;
    let now = crate::counter().0;

    // free finished tasks no core is still standing on
    let on: [*mut Task; 4] = core::array::from_fn(|i| s.cpus[i].current);
    s.tasks.retain(|t| t.state != State::Dead || on.contains(&(&**t as *const Task as *mut Task)));

    let n = s.tasks.len();
    let mut next: *mut Task = core::ptr::null_mut();
    for i in 0..n {
        let k = (s.rr + i) % n;
        let t = &mut *s.tasks[k];
        if t.state == State::Sleeping && now >= t.wake_at { t.state = State::Ready; }
        if next.is_null() && t.state == State::Ready {
            next = t;
            s.rr = k + 1;
        }
    }
    if next.is_null() {
        if (*cur).state == State::Running { return; }
        next = &mut **s.cpus[cpu].idle.as_mut().unwrap();
    }
    if (*cur).state == State::Running { (*cur).state = State::Ready; }
    (*cur).ran += now - (*cur).since;
    (*next).since = now;
    (*next).state = State::Running;
    (*next).cpu = cpu;
    (*next).cpu_mask |= 1 << cpu;
    s.cpus[cpu].current = next;
    smp::SWITCHES[cpu].fetch_add(1, Relaxed);
    if (*next).l1 != (*cur).l1 || (*next).aspace.is_some() { mmu::switch_to((*next).l1); }
    if next != cur { switch_context(&mut (*cur).sp, (*next).sp); }
}

/// Timer interrupt on any core (interrupts off).
pub fn tick() {
    let cpu = cpu_id();
    if unsafe { sched().cpus[cpu].current.is_null() } { return; }
    let busy = with(|s| !s.cur().idle);
    let l = smp::LOAD[cpu].load(Relaxed);
    smp::LOAD[cpu].store((l * 31 + if busy { 1000 + 31 } else { 0 }) / 32, Relaxed);
    lock();
    unsafe { switch() };
    unlock();
}

pub fn yield_now() {
    let on = sync::irq_save();
    lock();
    unsafe { switch() };
    unlock();
    sync::irq_restore(on);
}

pub fn sleep_ms(ms: u64) {
    let (now, f) = crate::counter();
    let on = sync::irq_save();
    lock();
    unsafe {
        let t = sched().cur();
        if !t.killed {
            t.wake_at = now + ms * f / 1000;
            t.state = State::Sleeping;
            switch();
        }
    }
    unlock();
    sync::irq_restore(on);
}

/// Sleep on `chan` until `ready` gives a value. It is checked with the scheduler lock held, and wake() takes the same
/// lock, so a wake-up can't slip in between the check and going to sleep. None = the task was killed meanwhile.
pub fn block_until<R>(chan: usize, mut ready: impl FnMut(&mut Scheduler) -> Option<R>) -> Option<R> {
    let on = sync::irq_save();
    lock();
    let r = loop {
        let s = unsafe { sched() };
        if let Some(r) = ready(s) { break Some(r); }
        let t = s.cur();
        if t.killed { break None; }
        t.chan = chan;
        t.state = State::Blocked;
        unsafe { switch() };
    };
    unlock();
    sync::irq_restore(on);
    r
}

fn wake_locked(s: &mut Scheduler, chan: usize) {
    for t in &mut s.tasks { if t.state == State::Blocked && t.chan == chan { t.state = State::Ready; } }
}
pub fn wake(chan: usize) { with(|s| wake_locked(s, chan)) }

pub fn exit(code: i32) -> ! {
    crate::tty::process_gone(current_id());
    crate::pipe::process_gone(current_id());
    drop(with(|s| core::mem::take(&mut s.cur().io))); // the other end of a pipe notices now
    sync::irq_save();
    lock();
    unsafe {
        let s = sched();
        let t = s.cur();
        if s.exits.len() >= MAX_EXITS { s.exits.remove(0); }
        s.exits.push((t.id, code));
        t.state = State::Dead;
        wake_locked(s, EXIT_CHAN);
        switch();
    }
    unreachable!("a dead task ran again")
}

/// Wait for a task to finish; its exit code, or None if there is no such task (or the caller was killed).
pub fn wait(pid: usize) -> Option<i32> {
    block_until(EXIT_CHAN, |s| {
        if let Some(i) = s.exits.iter().position(|e| e.0 == pid) { return Some(Some(s.exits.remove(i).1)); }
        if s.tasks.iter().any(|t| t.id == pid && t.state != State::Dead) { None } else { Some(None) }
    }).flatten()
}

/// Ask a user program to die; it does so the next time it would return to user mode.
pub fn kill(pid: usize) -> bool {
    with(|s| {
        let Some(t) = s.tasks.iter_mut().find(|t| t.id == pid && t.aspace.is_some() && t.state != State::Dead) else { return false };
        t.killed = true;
        if matches!(t.state, State::Sleeping | State::Blocked) { t.state = State::Ready; }
        true
    })
}
/// Kill, pause or continue every program of a group.
pub fn signal_group(group: usize, what: Signal) -> usize {
    with(|s| {
        let mut n = 0;
        for t in s.tasks.iter_mut().filter(|t| t.group == group && t.aspace.is_some() && t.state != State::Dead) {
            n += 1;
            match what {
                Signal::Kill => { t.killed = true; if matches!(t.state, State::Sleeping | State::Blocked) { t.state = State::Ready; } }
                Signal::Stop => t.stop = true,
                Signal::Continue => { t.stop = false; if t.state == State::Blocked && t.chan == STOP_CHAN { t.state = State::Ready; } }
            }
        }
        if what == Signal::Stop { wake_locked(s, EXIT_CHAN); }
        n
    })
}
#[derive(Clone, Copy, PartialEq)]
pub enum Signal { Kill, Stop, Continue }

/// On the way back to user mode: park here while paused.
pub fn stop_point() {
    if with(|s| s.cur().stop) { block_until(STOP_CHAN, |s| if s.cur().stop { None } else { Some(()) }); }
}

/// Like wait, but also returns (STOPPED) when the program is paused.
pub fn wait_or_stop(pid: usize) -> Option<i64> {
    block_until(EXIT_CHAN, |s| {
        if let Some(i) = s.exits.iter().position(|e| e.0 == pid) { return Some(Some(s.exits.remove(i).1 as i64)); }
        match s.tasks.iter().find(|t| t.id == pid && t.state != State::Dead) { Some(t) if t.stop => Some(Some(STOPPED)), Some(_) => None, None => Some(None) }
    }).flatten()
}
/// Exit code if it has ended; Err(true) if it still runs, Err(false) if unknown.
pub fn try_wait(pid: usize) -> Result<i32, bool> {
    with(|s| match s.exits.iter().position(|e| e.0 == pid) {
        Some(i) => Ok(s.exits.remove(i).1),
        None => Err(s.tasks.iter().any(|t| t.id == pid && t.state != State::Dead)),
    })
}
/// Copies of the caller's input and output, and its group. (Cloned outside the scheduler lock: only the caller changes its own.)
pub fn my_io() -> (Io, usize) { let t = with(|s| s.cur()); (t.io.clone(), t.group) }

pub fn killed() -> bool { with(|s| s.cur().killed) }

pub fn current_id() -> usize { with(|s| s.cur().id) }
pub fn current_name() -> String { with(|s| s.cur().name.clone()) }
/// The calling program's address space (only it touches its own).
pub fn my_aspace() -> Option<&'static mut AddressSpace> { with(|s| s.cur().aspace.as_mut()) }

pub fn list() -> Vec<Info> {
    let (now, f) = crate::counter();
    with(|s| {
        let idle = s.cpus.iter().filter_map(|c| c.idle.as_deref());
        idle.chain(s.tasks.iter().map(|t| &**t)).filter(|t| t.state != State::Dead).map(|t| Info {
            id: t.id, name: t.name.clone(), state: t.state, user: t.aspace.is_some(), cpu: t.cpu, cpu_mask: t.cpu_mask, stop: t.stop,
            ms: (t.ran + if t.state == State::Running { now.saturating_sub(t.since) } else { 0 }) * 1000 / f,
        }).collect()
    })
}
/// (running, total) tasks, idle ones left out.
pub fn counts() -> (usize, usize) {
    with(|s| (s.tasks.iter().filter(|t| t.state == State::Running).count(), s.tasks.iter().filter(|t| t.state != State::Dead).count()))
}
/// (name, pid, is a user program) of what `cpu` runs right now.
pub fn on_cpu(cpu: usize) -> (String, usize, bool) {
    with(|s| match unsafe { s.cpus[cpu].current.as_ref() } {
        Some(t) => (t.name.clone(), t.id, t.aspace.is_some()),
        None => (String::from("offline"), 0, false),
    })
}
