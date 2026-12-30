//! Spinlock that also masks IRQs while held, so an interrupt handler can't deadlock against the code it
//! interrupted. Ported from the Ep 7 x86 kernel (cli/sti -> DAIF). Needs the MMU on: the atomic swap is an
//! exclusive load/store pair, which never succeeds on Device memory on the real Cortex-A72 (rung 4).
use core::arch::asm;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

pub struct Mutex<T> {
    locked: AtomicBool,
    data: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Mutex<T> {}
unsafe impl<T: Send> Send for Mutex<T> {}

pub struct Guard<'a, T> {
    m: &'a Mutex<T>,
    irq_were_on: bool,
}

pub fn irq_save() -> bool {
    let daif: u64;
    unsafe {
        asm!("mrs {}, daif", out(reg) daif);
        asm!("msr daifset, #2");
    }
    daif & (1 << 7) == 0
}

pub fn irq_restore(were_on: bool) {
    if were_on {
        unsafe { asm!("msr daifclr, #2") };
    }
}

impl<T> Mutex<T> {
    pub const fn new(v: T) -> Self {
        Mutex { locked: AtomicBool::new(false), data: UnsafeCell::new(v) }
    }

    pub fn lock(&self) -> Guard<'_, T> {
        let irq_were_on = irq_save();
        while self.locked.swap(true, Ordering::Acquire) {
            core::hint::spin_loop();
        }
        Guard { m: self, irq_were_on }
    }

    /// Only for the crash path, where the holder will never run again.
    pub unsafe fn force_unlock(&self) { self.locked.store(false, Ordering::Release); }
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T { unsafe { &*self.m.data.get() } }
}
impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T { unsafe { &mut *self.m.data.get() } }
}
impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.m.locked.store(false, Ordering::Release);
        irq_restore(self.irq_were_on);
    }
}

/// A lock for slow things like the disk: waiters give their core away, and interrupts stay on while it is held.
/// Only for tasks, never for interrupt handlers.
pub struct SleepMutex<T> { locked: AtomicBool, data: UnsafeCell<T> }
unsafe impl<T: Send> Sync for SleepMutex<T> {}
pub struct SleepGuard<'a, T>(&'a SleepMutex<T>);

impl<T> SleepMutex<T> {
    pub const fn new(v: T) -> Self { SleepMutex { locked: AtomicBool::new(false), data: UnsafeCell::new(v) } }
    pub fn lock(&self) -> SleepGuard<'_, T> {
        while self.locked.swap(true, Ordering::Acquire) { crate::task::yield_now(); }
        SleepGuard(self)
    }
}
impl<T> Deref for SleepGuard<'_, T> { type Target = T; fn deref(&self) -> &T { unsafe { &*self.0.data.get() } } }
impl<T> DerefMut for SleepGuard<'_, T> { fn deref_mut(&mut self) -> &mut T { unsafe { &mut *self.0.data.get() } } }
impl<T> Drop for SleepGuard<'_, T> { fn drop(&mut self) { self.0.locked.store(false, Ordering::Release); } }
