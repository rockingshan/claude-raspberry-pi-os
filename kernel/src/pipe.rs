//! Pipes: a program's output becomes another program's input. The writer sleeps while the buffer is full, the reader
//! while it is empty; when the last writer is gone the reader sees the end, when the last reader is gone the writer dies.
use crate::sync::Mutex;
use crate::task;
use alloc::{collections::VecDeque, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const CAP: usize = 16 * 1024;
struct Inner { buf: VecDeque<u8>, writers: usize, readers: usize }
pub struct Pipe(Mutex<Inner>);
pub struct ReadEnd(Arc<Pipe>);
pub struct WriteEnd(Arc<Pipe>);
/// What a program reads from and writes to; None = the terminal.
#[derive(Default, Clone)]
pub struct Io { pub input: Option<ReadEnd>, pub output: Option<WriteEnd> }

fn chan(p: &Arc<Pipe>) -> usize { Arc::as_ptr(p) as usize }

pub fn new() -> (ReadEnd, WriteEnd) {
    let p = Arc::new(Pipe(Mutex::new(Inner { buf: VecDeque::with_capacity(CAP), writers: 1, readers: 1 })));
    (ReadEnd(p.clone()), WriteEnd(p))
}
impl Clone for ReadEnd { fn clone(&self) -> Self { self.0.0.lock().readers += 1; ReadEnd(self.0.clone()) } }
impl Clone for WriteEnd { fn clone(&self) -> Self { self.0.0.lock().writers += 1; WriteEnd(self.0.clone()) } }
// Dropping wakes sleepers, which takes the scheduler lock: never drop an end while holding it.
impl Drop for ReadEnd { fn drop(&mut self) { self.0.0.lock().readers -= 1; task::wake(chan(&self.0)); } }
impl Drop for WriteEnd { fn drop(&mut self) { self.0.0.lock().writers -= 1; task::wake(chan(&self.0)); } }

impl ReadEnd {
    /// 0 = the end (or the caller was killed).
    pub fn read(&self, out: &mut [u8]) -> usize {
        let n = task::block_until(chan(&self.0), |_| {
            let mut p = self.0.0.lock();
            if p.buf.is_empty() { return if p.writers == 0 { Some(0) } else { None }; }
            let n = p.buf.len().min(out.len());
            for (o, b) in out.iter_mut().zip(p.buf.drain(..n)) { *o = b; }
            Some(n)
        }).unwrap_or(0);
        if n > 0 { task::wake(chan(&self.0)); }
        n
    }
}
impl WriteEnd {
    /// false = nobody will ever read this.
    pub fn write(&self, mut d: &[u8]) -> bool {
        while !d.is_empty() {
            let r = task::block_until(chan(&self.0), |_| {
                let mut p = self.0.0.lock();
                if p.readers == 0 { return Some(0); }
                let n = CAP.saturating_sub(p.buf.len()).min(d.len());
                if n == 0 { return None; }
                p.buf.extend(&d[..n]);
                Some(n)
            });
            match r { Some(0) | None => return false, Some(n) => { d = &d[n..]; task::wake(chan(&self.0)); } }
        }
        true
    }
}

// Pipe handles a program (the shell) holds while it connects others.
struct Handle { id: usize, owner: usize, r: Option<ReadEnd>, w: Option<WriteEnd> }
static HANDLES: Mutex<Vec<Handle>> = Mutex::new(Vec::new());
static NEXT: AtomicUsize = AtomicUsize::new(1);

pub fn open(owner: usize) -> Option<usize> {
    let (r, w) = new();
    let id = NEXT.fetch_add(1, Relaxed);
    let mut h = HANDLES.lock();
    if h.iter().filter(|h| h.owner == owner).count() >= 32 { drop(h); return None; }
    h.push(Handle { id, owner, r: Some(r), w: Some(w) });
    Some(id)
}
fn with<R>(id: usize, owner: usize, f: impl FnOnce(&mut Handle) -> Option<R>) -> Option<R> {
    HANDLES.lock().iter_mut().find(|h| h.id == id && h.owner == owner).and_then(f)
}
pub fn reader(id: usize, owner: usize) -> Option<ReadEnd> { with(id, owner, |h| h.r.clone()) }
pub fn writer(id: usize, owner: usize) -> Option<WriteEnd> { with(id, owner, |h| h.w.clone()) }
/// Put data in regardless of the buffer size (for `< file`).
pub fn fill(id: usize, owner: usize, d: &[u8]) -> bool {
    with(id, owner, |h| { let w = h.w.as_ref()?; w.0.0.lock().buf.extend(d); Some(()) }).is_some()
}
/// ends: 1 = write end, 2 = read end.
pub fn close(id: usize, owner: usize, ends: u64) {
    let dropped = with(id, owner, |h| Some((if ends & 1 != 0 { h.w.take() } else { None }, if ends & 2 != 0 { h.r.take() } else { None })));
    drop(dropped);
    HANDLES.lock().retain(|h| h.r.is_some() || h.w.is_some());
}
pub fn process_gone(owner: usize) {
    let mut gone = Vec::new();
    { let mut h = HANDLES.lock(); let mut i = 0; while i < h.len() { if h[i].owner == owner { gone.push(h.swap_remove(i)); } else { i += 1; } } }
    drop(gone);
}
