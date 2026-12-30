//! SD card driver for the Pi 4's EMMC2 controller (a standard SDHCI block, but it only takes 32-bit register writes).
//! Polled, 4-bit bus. While the card is busy the waiting task gives its core away.
use crate::sync::SleepMutex;
use crate::task;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// The Pi 4's card slot is wired to EMMC2. QEMU's Pi 4 plugs its card into the older EMMC block instead; same registers.
const CONTROLLERS: [(usize, u32, &str); 2] = [(0xFE34_0000, 12, "EMMC2"), (0xFE30_0000, 1, "EMMC")]; // address, clock id
static BASE: AtomicUsize = AtomicUsize::new(CONTROLLERS[0].0);
const BLKSIZECNT: usize = 0x04;
const ARG: usize = 0x08;
const CMDTM: usize = 0x0C;
const RESP: usize = 0x10;
const DATA: usize = 0x20;
const STATUS: usize = 0x24;
const CONTROL0: usize = 0x28;
const CONTROL1: usize = 0x2C;
const INT: usize = 0x30;
const INT_MASK: usize = 0x34;
const INT_EN: usize = 0x38;
const CAPS: usize = 0x40;

// CMDTM bits
const MULTI: u32 = 1 << 5 | 1 << 2 | 1 << 1; // multi-block, auto CMD12, block count on
const READ: u32 = 1 << 4;
const DATA_CMD: u32 = 1 << 21;
const R0: u32 = 0;
const R2: u32 = 1 << 16 | 1 << 19;              // 136 bits + CRC
const R3: u32 = 2 << 16;                        // 48 bits, no checks
const R1: u32 = 2 << 16 | 1 << 19 | 1 << 20;    // 48 bits + CRC + index
const R1B: u32 = 3 << 16 | 1 << 19 | 1 << 20;   // same, then busy

const CMD_DONE: u32 = 1;
const XFER_DONE: u32 = 2;
const WRITE_READY: u32 = 1 << 4;
const READ_READY: u32 = 1 << 5;
const ERRORS: u32 = 0xFFFF_8000;

pub const SECTOR: usize = 512;
const MAX_BLOCKS: usize = 1024; // per command

#[derive(Clone, Copy, Default)]
pub struct Card { rca: u32, sdhc: bool, pub sectors: u64, pub name: [u8; 5], pub khz: u32, pub on: &'static str }

static CARD: SleepMutex<Option<Card>> = SleepMutex::new(None);

fn rd(r: usize) -> u32 { unsafe { read_volatile((BASE.load(Relaxed) + r) as *const u32) } }
fn wr(r: usize, v: u32) { unsafe { write_volatile((BASE.load(Relaxed) + r) as *mut u32, v) } }

fn wait_for(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = crate::micros() + ms * 1000;
    let mut n = 0u32;
    while !f() {
        if crate::micros() > end { return f(); }
        n += 1;
        if n > 200 { task::yield_now(); }
    }
    true
}

fn wait_int(bit: u32, ms: u64) -> Result<(), &'static str> {
    wait_for(ms, || rd(INT) & (bit | ERRORS) != 0);
    let i = rd(INT);
    if i & ERRORS != 0 {
        wr(INT, i);
        let e = i & 0xFFFF_0000;
        reset_lines();
        return Err(if e & (1 << 16) != 0 { "no answer from the card" } else if e & (1 << 20) != 0 { "data timeout" }
            else if e & 0x6E_0000 != 0 { "transfer error (CRC)" } else { "controller error" });
    }
    if i & bit == 0 { reset_lines(); return Err("controller timeout"); }
    wr(INT, bit);
    Ok(())
}

fn reset_lines() {
    wr(CONTROL1, rd(CONTROL1) | 1 << 25 | 1 << 26);
    wait_for(100, || rd(CONTROL1) & (3 << 25) == 0);
}

fn cmd(index: u32, arg: u32, flags: u32) -> Result<u32, &'static str> {
    let data = flags & DATA_CMD != 0 || flags & R1B == R1B;
    if !wait_for(500, || rd(STATUS) & (1 | if data { 2 } else { 0 }) == 0) { reset_lines(); return Err("bus stuck"); }
    wr(INT, 0xFFFF_FFFF);
    wr(ARG, arg);
    wr(CMDTM, index << 24 | flags);
    wait_int(CMD_DONE, 1000)?;
    if flags & DATA_CMD == 0 && flags & R1B == R1B { wait_int(XFER_DONE, 1000)?; }
    Ok(rd(RESP))
}

fn acmd(rca: u32, index: u32, arg: u32, flags: u32) -> Result<u32, &'static str> {
    cmd(55, rca, R1)?;
    cmd(index, arg, flags)
}

fn set_clock(base: u32, hz: u32) -> Result<u32, &'static str> {
    wr(CONTROL1, rd(CONTROL1) & !4); // stop the card clock while changing it
    let n = base.div_ceil(2 * hz).clamp(1, 1023);
    wr(CONTROL1, 0xE << 16 | (n & 0xFF) << 8 | (n >> 8) << 6 | 1);
    if !wait_for(100, || rd(CONTROL1) & 2 != 0) { return Err("clock not stable"); }
    wr(CONTROL1, rd(CONTROL1) | 4);
    task::sleep_ms(2);
    Ok(base / (2 * n))
}

/// Find and start the card. Reads only.
pub fn init() -> Result<Card, &'static str> {
    let mut slot = CARD.lock();
    *slot = None;
    let mut first = None;
    for (base, clock, name) in CONTROLLERS {
        BASE.store(base, Relaxed);
        match start(clock, name) {
            Ok(c) => { *slot = Some(c); return Ok(c); }
            Err(e) => { first.get_or_insert(e); }
        }
    }
    Err(first.unwrap())
}

fn start(clock: u32, on: &'static str) -> Result<Card, &'static str> {
    wr(CONTROL1, rd(CONTROL1) | 1 << 24);
    if !wait_for(200, || rd(CONTROL1) & (1 << 24) == 0) { return Err("controller does not reset"); }
    wr(CONTROL0, 0xF << 8); // card power on, 3.3 V
    let base = crate::mailbox::property(0x30002, &[clock]).map(|r| r[1]).filter(|&r| r > 1_000_000)
        .unwrap_or(((rd(CAPS) >> 8 & 0xFF) * 1_000_000).max(50_000_000));
    set_clock(base, 400_000)?;
    wr(INT_EN, 0);
    wr(INT_MASK, 0xFFFF_FFFF & !(1 << 8));
    task::sleep_ms(5);

    let mut c = Card { on, ..Default::default() };
    cmd(0, 0, R0)?;
    let v2 = matches!(cmd(8, 0x1AA, R1), Ok(r) if r & 0xFFF == 0x1AA);
    let mut ocr = 0;
    for _ in 0..200 {
        ocr = acmd(0, 41, 0x00FF_8000 | if v2 { 1 << 30 } else { 0 }, R3)?;
        if ocr >> 31 == 1 { break; }
        task::sleep_ms(10);
    }
    if ocr >> 31 == 0 { return Err("card never became ready"); }
    c.sdhc = ocr & (1 << 30) != 0;
    cmd(2, 0, R2)?;
    // CID/CSD arrive shifted right by 8 bits (the controller drops the CRC byte)
    let r = [rd(RESP), rd(RESP + 4), rd(RESP + 8), rd(RESP + 12)];
    let cid: u128 = (r[3] as u128) << 96 | (r[2] as u128) << 64 | (r[1] as u128) << 32 | r[0] as u128;
    for i in 0..5 { c.name[i] = (cid >> (88 - 8 * i)) as u8; }
    c.rca = cmd(3, 0, R1)? & 0xFFFF_0000;
    cmd(9, c.rca, R2)?;
    let r = [rd(RESP), rd(RESP + 4), rd(RESP + 8), rd(RESP + 12)];
    let csd: u128 = ((r[3] as u128) << 96 | (r[2] as u128) << 64 | (r[1] as u128) << 32 | r[0] as u128) << 8;
    let bits = |hi: u32, lo: u32| (csd >> lo) as u64 & ((1u64 << (hi - lo + 1)) - 1);
    c.sectors = if bits(127, 126) == 1 { (bits(69, 48) + 1) * 1024 } else { (bits(73, 62) + 1) << (bits(49, 47) + 2) << bits(83, 80) >> 9 };
    cmd(7, c.rca, R1B)?;
    acmd(c.rca, 6, 2, R1)?; // 4 data lines
    wr(CONTROL0, rd(CONTROL0) | 2);
    if !c.sdhc { cmd(16, 512, R1)?; }
    c.khz = set_clock(base, 25_000_000)? / 1000;
    Ok(c)
}

fn transfer(c: &Card, lba: u64, n: usize, write: bool, mut word: impl FnMut(usize)) -> Result<(), &'static str> {
    if lba + n as u64 > c.sectors { return Err("beyond the end of the card"); }
    let addr = if c.sdhc { lba as u32 } else { (lba * 512) as u32 };
    wr(BLKSIZECNT, (n as u32) << 16 | 512);
    let (index, dir) = match (write, n > 1) { (false, false) => (17, READ), (false, true) => (18, READ | MULTI), (true, false) => (24, 0), (true, true) => (25, MULTI) };
    cmd(index, addr, R1 | DATA_CMD | dir)?;
    for b in 0..n {
        wait_int(if write { WRITE_READY } else { READ_READY }, 1000)?;
        for w in 0..128 { word(b * 128 + w); }
    }
    wait_int(XFER_DONE, 2000)?;
    if write {
        // the card says "ready, transfer state" once everything is really stored
        if !wait_for(2000, || matches!(cmd(13, c.rca, R1), Ok(s) if s & (1 << 8) != 0 && s >> 9 & 15 == 4)) { return Err("card stayed busy after a write"); }
    }
    Ok(())
}

fn retry(mut f: impl FnMut() -> Result<(), &'static str>) -> Result<(), &'static str> {
    let mut e = "";
    for i in 0..3 {
        match f() { Ok(()) => return Ok(()), Err(x) => { e = x; klog!("sd: {} (try {})", x, i + 1); task::sleep_ms(5); } }
    }
    Err(e)
}

pub fn read(lba: u64, buf: &mut [u8]) -> Result<(), &'static str> {
    let g = CARD.lock();
    let c = g.as_ref().ok_or("no card")?;
    for (i, part) in buf.chunks_mut(MAX_BLOCKS * SECTOR).enumerate() {
        retry(|| transfer(c, lba + (i * MAX_BLOCKS) as u64, part.len() / SECTOR, false, |w| {
            part[w * 4..w * 4 + 4].copy_from_slice(&rd(DATA).to_le_bytes());
        }))?;
    }
    Ok(())
}

pub fn write(lba: u64, buf: &[u8]) -> Result<(), &'static str> {
    let g = CARD.lock();
    let c = g.as_ref().ok_or("no card")?;
    for (i, part) in buf.chunks(MAX_BLOCKS * SECTOR).enumerate() {
        retry(|| transfer(c, lba + (i * MAX_BLOCKS) as u64, part.len() / SECTOR, true, |w| {
            wr(DATA, u32::from_le_bytes(part[w * 4..w * 4 + 4].try_into().unwrap()));
        }))?;
    }
    Ok(())
}

pub fn card() -> Option<Card> { *CARD.lock() }
