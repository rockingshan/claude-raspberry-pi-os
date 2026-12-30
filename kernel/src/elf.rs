//! ELF64 loader (ported from Ep 7): statically linked AArch64 executables. Every offset and size from the file is
//! checked; a malformed file is an error, never a kernel fault.
use crate::frame::PAGE;
use crate::vm::{AddressSpace, HEAP_BASE, STACK_PAGES, STACK_TOP, USER_BASE};

fn rd<const N: usize>(d: &[u8], off: usize) -> Result<[u8; N], &'static str> {
    let end = off.checked_add(N).ok_or("bad ELF")?;
    d.get(off..end).ok_or("truncated ELF")?.try_into().map_err(|_| "bad ELF")
}
fn u16at(d: &[u8], o: usize) -> Result<u16, &'static str> { Ok(u16::from_le_bytes(rd(d, o)?)) }
fn u32at(d: &[u8], o: usize) -> Result<u32, &'static str> { Ok(u32::from_le_bytes(rd(d, o)?)) }
fn u64at(d: &[u8], o: usize) -> Result<u64, &'static str> { Ok(u64::from_le_bytes(rd(d, o)?)) }

/// Load `image` and a stack holding `args`. Returns (entry, stack pointer, args pointer, args length).
pub fn load(image: &[u8], args: &[u8], a: &mut AddressSpace) -> Result<(u64, u64, u64, u64), &'static str> {
    if image.get(0..4) != Some(b"\x7fELF") { return Err("not a program (no ELF header)"); }
    if rd::<2>(image, 4)? != [2, 1] { return Err("not a 64-bit little-endian program"); }
    if u16at(image, 16)? != 2 { return Err("not a statically linked program"); }
    if u16at(image, 18)? != 0xB7 { return Err("built for another processor, not AArch64"); }
    let entry = u64at(image, 24)?;
    let phoff = u64at(image, 32)? as usize;
    let (phsize, phnum) = (u16at(image, 54)? as usize, u16at(image, 56)? as usize);
    if phsize < 56 || phnum > 32 { return Err("unsupported program header table"); }

    let mut loaded = false;
    for i in 0..phnum {
        let ph = phoff.checked_add(i * phsize).ok_or("bad ELF")?;
        if u32at(image, ph)? != 1 { continue; } // PT_LOAD
        let flags = u32at(image, ph + 4)?;
        let (exec, write) = (flags & 1 != 0, flags & 2 != 0);
        let offset = u64at(image, ph + 8)? as usize;
        let vaddr = u64at(image, ph + 16)?;
        let filesz = u64at(image, ph + 32)? as usize;
        let memsz = u64at(image, ph + 40)?;
        if memsz == 0 { continue; }
        if (memsz as usize) < filesz { return Err("segment smaller than its file data"); }
        let vend = vaddr.checked_add(memsz).ok_or("bad segment")?;
        if vaddr < USER_BASE || vend > HEAP_BASE { return Err("segment outside the program address range"); }
        let src = image.get(offset..offset.checked_add(filesz).ok_or("bad segment")?).ok_or("segment data beyond end of file")?;
        if write && exec { return Err("writable + executable segments are not allowed"); }
        let mut page = vaddr & !(PAGE - 1);
        while page < vend {
            let frame = a.map_new(page, write, exec)?;
            let lo = page.max(vaddr);
            let hi = (page + PAGE).min(vaddr + filesz as u64);
            if hi > lo {
                let s = (lo - vaddr) as usize;
                let n = (hi - lo) as usize;
                unsafe { core::ptr::copy_nonoverlapping(src[s..s + n].as_ptr(), (frame + (lo - page)) as *mut u8, n) };
            }
            if exec { crate::mmu::sync_code(frame as usize, PAGE as usize); }
            page += PAGE;
        }
        loaded = true;
    }
    if !loaded { return Err("no loadable segments"); }
    if entry < USER_BASE || entry >= HEAP_BASE { return Err("entry point outside the program address range"); }

    if args.len() > 1024 { return Err("arguments too long"); }
    let mut top = 0;
    for i in 1..=STACK_PAGES {
        let f = a.map_new(STACK_TOP - i * PAGE, true, false)?;
        if i == 1 { top = f; }
    }
    let at = PAGE - 1024;
    unsafe { core::ptr::copy_nonoverlapping(args.as_ptr(), (top + at) as *mut u8, args.len()) };
    let p = STACK_TOP - 1024;
    Ok((entry, p - 16, p, args.len() as u64))
}

/// Make a new process out of a program image.
pub fn spawn(name: &str, image: &[u8], args: &[u8], group: usize, io: crate::pipe::Io) -> Result<usize, &'static str> {
    let mut a = AddressSpace::new().ok_or("out of memory")?;
    let (entry, sp, p, n) = load(image, args, &mut a)?; // on error `a` is dropped and its pages go back
    Ok(crate::task::spawn_user(name, a, entry, sp, p, n, group, io))
}
