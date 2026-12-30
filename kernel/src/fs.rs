//! PIFS: a small filesystem that survives losing power at any moment.
//!
//!   sector 0        zeros + a label, so the Pi's firmware finds nothing to boot and falls through to the network
//!   sector 8        directory, copy A (32 KiB: header + up to 340 files, with a sequence number and a checksum)
//!   sector 72       directory, copy B
//!   sector 2048..   file data in 4 KiB blocks, each file in one contiguous run
//!
//! Nothing in use is ever overwritten. A save writes the new data into free blocks, waits for the card, and only then
//! writes the *older* directory copy with the next sequence number. Power lost before that finishes: the checksum of
//! that copy is wrong, and the other copy still describes the old, intact files. So a save happens completely or not at all.
use crate::sd::{self, SECTOR};
use crate::sync::SleepMutex;
use alloc::{string::String, vec::Vec};

const MAGIC: &[u8; 8] = b"PIFS0001";
const DIR_BYTES: usize = 32 * 1024;
const SLOTS: [u64; 2] = [8, 72];
const DATA_START: u64 = 2048;
const BLOCK: usize = 4096;
const HEADER: usize = 64;
const ENTRY: usize = 96;
const NAME: usize = 64;
const MAX_FILES: usize = (DIR_BYTES - HEADER) / ENTRY;
pub const MAX_FILE: usize = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct File { pub name: String, start: u32, pub size: u32, crc: u32 }
impl File { fn blocks(&self) -> u32 { (self.size as usize).div_ceil(BLOCK) as u32 } }

struct Volume { seq: u64, slot: usize, blocks: u32, files: Vec<File> }
static VOL: SleepMutex<Option<Volume>> = SleepMutex::new(None);

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; k += 1; }
        t[i] = c;
        i += 1;
    }
    t
};
fn crc32(d: &[u8]) -> u32 { !d.iter().fold(!0u32, |c, &b| CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8)) }

fn u32at(d: &[u8], o: usize) -> u32 { u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) }

fn encode(v: &Volume) -> Vec<u8> {
    let mut d = alloc::vec![0u8; DIR_BYTES];
    d[..8].copy_from_slice(MAGIC);
    d[8..16].copy_from_slice(&v.seq.to_le_bytes());
    d[16..20].copy_from_slice(&(v.files.len() as u32).to_le_bytes());
    d[20..24].copy_from_slice(&v.blocks.to_le_bytes());
    for (i, f) in v.files.iter().enumerate() {
        let e = &mut d[HEADER + i * ENTRY..][..ENTRY];
        e[..f.name.len()].copy_from_slice(f.name.as_bytes());
        e[NAME..NAME + 4].copy_from_slice(&f.start.to_le_bytes());
        e[NAME + 4..NAME + 8].copy_from_slice(&f.size.to_le_bytes());
        e[NAME + 8..NAME + 12].copy_from_slice(&f.crc.to_le_bytes());
    }
    let c = crc32(&d); // computed with the checksum field zero
    d[24..28].copy_from_slice(&c.to_le_bytes());
    d
}

fn decode(d: &mut [u8], slot: usize) -> Result<Volume, &'static str> {
    if &d[..8] != MAGIC { return Err("no PIFS filesystem"); }
    let c = u32at(d, 24);
    d[24..28].fill(0);
    if crc32(d) != c { return Err("directory checksum is wrong"); }
    let n = u32at(d, 16) as usize;
    let blocks = u32at(d, 20);
    if n > MAX_FILES { return Err("directory is damaged"); }
    let mut files = Vec::new();
    for e in d[HEADER..].chunks(ENTRY).take(n) {
        let len = e[..NAME].iter().position(|&b| b == 0).unwrap_or(NAME);
        let f = File { name: String::from_utf8_lossy(&e[..len]).into_owned(), start: u32at(e, NAME), size: u32at(e, NAME + 4), crc: u32at(e, NAME + 8) };
        if f.start as u64 + f.blocks() as u64 > blocks as u64 { return Err("directory is damaged"); }
        files.push(f);
    }
    Ok(Volume { seq: u64::from_le_bytes(d[8..16].try_into().unwrap()), slot, blocks, files })
}

fn valid_name(n: &str) -> Result<(), &'static str> {
    if n.is_empty() || n.len() >= NAME { return Err("bad file name length"); }
    if !n.bytes().all(|b| (0x21..0x7F).contains(&b)) || n.starts_with('/') || n.ends_with('/') || n.contains("//") { return Err("bad character in the file name"); }
    Ok(())
}

/// Read both directory copies and use the newest intact one. Returns a description.
pub fn mount() -> Result<String, &'static str> {
    let mut g = VOL.lock();
    *g = None;
    let mut found: Vec<Result<Volume, &'static str>> = Vec::new();
    for (i, s) in SLOTS.iter().enumerate() {
        let mut d = alloc::vec![0u8; DIR_BYTES];
        sd::read(*s, &mut d)?;
        found.push(decode(&mut d, i));
    }
    let bad = found.iter().any(|f| matches!(f, Err(e) if *e != "no PIFS filesystem"));
    let err = found.iter().find_map(|f| f.as_ref().err().copied());
    let Some(v) = found.into_iter().flatten().max_by_key(|v| v.seq) else { return Err(err.unwrap_or("no PIFS filesystem")) };
    let s = alloc::format!("{} files, version {} of the directory{}", v.files.len(), v.seq,
        if bad { " (the other copy is torn: power was lost during a save)" } else { "" });
    *g = Some(v);
    Ok(s)
}

/// Erase the card and make an empty filesystem.
pub fn format() -> Result<(), &'static str> {
    let c = sd::card().ok_or("no card")?;
    let mut g = VOL.lock();
    *g = None;
    let mut boot = [0u8; SECTOR];
    boot[..32].copy_from_slice(b"PIFS data card, not bootable    ");
    let blank = alloc::vec![0u8; DATA_START as usize * SECTOR - SECTOR];
    sd::write(1, &blank)?; // also wipes the old partition's first sectors
    sd::write(0, &boot)?;
    let blocks = ((c.sectors - DATA_START) / 8).min(1 << 20) as u32; // use up to 4 GiB
    let mut v = Volume { seq: 0, slot: 1, blocks, files: Vec::new() };
    commit(&mut v, Vec::new())?;
    *g = Some(v);
    Ok(())
}

/// The one moment a change becomes real.
fn commit(v: &mut Volume, files: Vec<File>) -> Result<(), &'static str> {
    let next = Volume { seq: v.seq + 1, slot: 1 - v.slot, blocks: v.blocks, files };
    sd::write(SLOTS[next.slot], &encode(&next))?;
    *v = next;
    Ok(())
}

fn free_run(v: &Volume, need: u32) -> Option<u32> {
    let mut used: Vec<(u32, u32)> = v.files.iter().map(|f| (f.start, f.blocks())).collect();
    used.sort_unstable();
    let mut at = 0;
    for (s, n) in used {
        if s >= at && s - at >= need { return Some(at); }
        at = at.max(s + n);
    }
    if v.blocks - at >= need { Some(at) } else { None }
}

pub fn write_file(name: &str, data: &[u8]) -> Result<(), &'static str> {
    valid_name(name)?;
    if data.len() > MAX_FILE { return Err("file too large"); }
    let mut g = VOL.lock();
    let v = g.as_mut().ok_or("no disk")?;
    let mut files = v.files.clone();
    let old = files.iter().position(|f| f.name == name);
    if old.is_none() && files.len() >= MAX_FILES { return Err("directory is full"); }
    let mut f = File { name: String::from(name), start: 0, size: data.len() as u32, crc: crc32(data) };
    f.start = free_run(v, f.blocks()).ok_or("disk is full")?;
    if !data.is_empty() {
        let mut padded = Vec::with_capacity(data.len().next_multiple_of(SECTOR));
        padded.extend_from_slice(data);
        padded.resize(data.len().next_multiple_of(SECTOR), 0);
        sd::write(DATA_START + f.start as u64 * 8, &padded)?;
    }
    match old { Some(i) => files[i] = f, None => files.push(f) }
    commit(v, files)
}

pub fn remove(name: &str) -> Result<(), &'static str> {
    let mut g = VOL.lock();
    let v = g.as_mut().ok_or("no disk")?;
    let mut files = v.files.clone();
    files.remove(files.iter().position(|f| f.name == name).ok_or("no such file")?);
    commit(v, files)
}

pub fn read_file(name: &str) -> Result<Vec<u8>, &'static str> {
    let g = VOL.lock();
    let f = g.as_ref().ok_or("no disk")?.files.iter().find(|f| f.name == name).ok_or("no such file")?;
    let mut d = alloc::vec![0u8; (f.size as usize).next_multiple_of(SECTOR)];
    if !d.is_empty() { sd::read(DATA_START + f.start as u64 * 8, &mut d)?; }
    d.truncate(f.size as usize);
    if crc32(&d) != f.crc { return Err("file is damaged (checksum)"); }
    Ok(d)
}

pub fn list() -> Vec<File> {
    let mut l = VOL.lock().as_ref().map(|v| v.files.clone()).unwrap_or_default();
    l.sort_by(|a, b| a.name.cmp(&b.name));
    l
}

/// (used, total) KiB and the directory version
pub fn usage() -> Option<(u64, u64, u64)> {
    VOL.lock().as_ref().map(|v| (v.files.iter().map(|f| f.blocks() as u64 * 4).sum(), v.blocks as u64 * 4, v.seq))
}

/// Say what is on the card right now, before anyone erases it.
pub fn describe() -> Result<String, &'static str> {
    let mut b = [0u8; SECTOR];
    sd::read(0, &mut b)?;
    if &b[..4] == b"PIFS" { return Ok(String::from("a PIFS card")); }
    if b[510] != 0x55 || b[511] != 0xAA { return Ok(String::from(if b.iter().all(|&x| x == 0) { "blank" } else { "unknown data" })); }
    let mut s = String::from("a partition table:");
    for e in b[446..510].chunks(16).filter(|e| e[4] != 0) {
        let kind = match e[4] { 0x0B | 0x0C | 0x0E | 0x06 => "FAT", 0x83 => "Linux", 0xEE => "GPT", _ => "other" };
        s.push_str(&alloc::format!(" [{} {} MiB]", kind, u32at(e, 12) / 2048));
        if kind == "FAT" { s.push_str(&fat_root(u32at(e, 8) as u64)?); }
    }
    Ok(s)
}

/// Names in the top folder of a FAT32 partition (read only).
fn fat_root(part: u64) -> Result<String, &'static str> {
    let mut b = [0u8; SECTOR];
    sd::read(part, &mut b)?;
    if &b[82..87] != b"FAT32" { return Ok(String::from(" (not FAT32, contents unknown)")); }
    let spc = b[13] as u64;
    let root = part + u16::from_le_bytes([b[14], b[15]]) as u64 + b[16] as u64 * u32at(&b, 36) as u64 + (u32at(&b, 44) as u64 - 2) * spc;
    let mut d = alloc::vec![0u8; spc as usize * SECTOR];
    sd::read(root, &mut d)?;
    let names: Vec<String> = d.chunks(32).take_while(|e| e[0] != 0).filter(|e| e[0] != 0xE5 && e[11] & 0x08 == 0)
        .map(|e| String::from_utf8_lossy(&e[..11]).into_owned()).collect();
    Ok(if names.is_empty() { String::from(" (empty)") } else { alloc::format!(" ({} files or folders: {})", names.len(), names.join(", ")) })
}
