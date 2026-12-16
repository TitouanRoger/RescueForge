use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

const BS: usize = 4096;
const BPG: u32 = 32768;
const IPG: u32 = 8192;
const INODE: usize = 128;
const ITABLE: u32 = IPG * INODE as u32 / BS as u32;
const FIRST_INO: u32 = 11;
const CONF: &[u8] = b"/ union\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flavour {
    Casper,
    Debian,
    Cow,
}

impl Flavour {
    pub fn label(self) -> &'static str {
        match self {
            Flavour::Casper => "casper-rw",
            Flavour::Debian => "persistence",
            Flavour::Cow => "vtoycow",
        }
    }
}

pub fn flavour(tool_id: &str) -> Option<Flavour> {
    match tool_id {
        "ubuntu-lts" | "lubuntu" | "linuxmint-xfce" | "linuxmint-cinnamon" | "popos-intel" | "popos-nvidia" | "zorin" => Some(Flavour::Casper),
        "debian-live" | "kali" | "parrot-home" | "parrot-security" | "parrot-spin-htb" => Some(Flavour::Debian),
        "fedora-workstation" | "archlinux" | "antix" | "systemrescue" | "alpine" => Some(Flavour::Cow),
        _ => None,
    }
}

pub fn backend_rel(tool_id: &str) -> String {
    format!("ventoy/persistence/{}.dat", tool_id)
}

fn has_backup(g: u32) -> bool {
    if g <= 1 {
        return true;
    }
    [3u32, 5, 7].iter().any(|&b| {
        let mut p = b;
        while p < g {
            p *= b;
        }
        p == g
    })
}

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

fn dir_block(entries: &[(u32, &str)]) -> Vec<u8> {
    let mut b = vec![0u8; BS];
    let mut off = 0;
    for (i, (ino, name)) in entries.iter().enumerate() {
        let len = if i + 1 == entries.len() { BS - off } else { (8 + name.len() + 3) & !3 };
        put32(&mut b, off, *ino);
        put16(&mut b, off + 4, len as u16);
        b[off + 6] = name.len() as u8;
        b[off + 8..off + 8 + name.len()].copy_from_slice(name.as_bytes());
        off += len;
    }
    b
}

fn inode(mode: u16, links: u16, size: u32, block: u32, now: u32) -> [u8; INODE] {
    let mut b = [0u8; INODE];
    put16(&mut b, 0, mode);
    put32(&mut b, 4, size);
    for o in [8, 12, 16] {
        put32(&mut b, o, now);
    }
    put16(&mut b, 26, links);
    put32(&mut b, 28, (BS / 512) as u32);
    put32(&mut b, 40, block);
    b
}

pub struct Image {
    pub blocks: u64,
    map: BTreeMap<u64, Vec<u8>>,
}

pub fn build(size_bytes: u64, label: &str, conf: bool, now: u32) -> Image {
    let mut total = (size_bytes / BS as u64) as u32;
    let mut groups = total.div_ceil(BPG);
    let gdt_blocks = |g: u32| (g * 32).div_ceil(BS as u32);
    let overhead = |g: u32, n: u32| if has_backup(g) { 1 + gdt_blocks(n) } else { 0 } + 2 + ITABLE;
    if groups > 1 && total - (groups - 1) * BPG < overhead(groups - 1, groups) + 50 {
        groups -= 1;
        total = groups * BPG;
    }
    let gdt = gdt_blocks(groups);
    let in_group = |g: u32| if g + 1 == groups { total - g * BPG } else { BPG };
    let layout = |g: u32| {
        let start = g * BPG;
        let off = start + if has_backup(g) { 1 + gdt } else { 0 };
        (off, off + 1, off + 2, off + 2 + ITABLE)
    };
    let (_, _, _, data0) = layout(0);
    let (root_blk, lf_blk, conf_blk) = (data0, data0 + 1, data0 + 2);
    let extra = if conf { 3 } else { 2 };
    let used_inodes0 = if conf { FIRST_INO + 1 } else { FIRST_INO };

    let used_blocks = |g: u32| {
        let (_, _, _, data) = layout(g);
        data - g * BPG + if g == 0 { extra } else { 0 }
    };
    let free_blocks: Vec<u32> = (0..groups).map(|g| in_group(g) - used_blocks(g)).collect();
    let free_inodes: Vec<u32> = (0..groups).map(|g| if g == 0 { IPG - used_inodes0 } else { IPG }).collect();

    let mut uuid = [0u8; 16];
    uuid.copy_from_slice(&Sha256::digest(format!("{label}{now}{size_bytes}").as_bytes())[..16]);

    let mut sb = [0u8; 1024];
    put32(&mut sb, 0, IPG * groups);
    put32(&mut sb, 4, total);
    put32(&mut sb, 12, free_blocks.iter().sum());
    put32(&mut sb, 16, free_inodes.iter().sum());
    put32(&mut sb, 24, 2);
    put32(&mut sb, 28, 2);
    put32(&mut sb, 32, BPG);
    put32(&mut sb, 36, BPG);
    put32(&mut sb, 40, IPG);
    put32(&mut sb, 48, now);
    put16(&mut sb, 54, 0xFFFF);
    put16(&mut sb, 56, 0xEF53);
    put16(&mut sb, 58, 1);
    put16(&mut sb, 60, 1);
    put32(&mut sb, 64, now);
    put32(&mut sb, 76, 1);
    put32(&mut sb, 84, FIRST_INO);
    put16(&mut sb, 88, INODE as u16);
    put32(&mut sb, 100, 1);
    sb[104..120].copy_from_slice(&uuid);
    let name = label.as_bytes();
    sb[120..120 + name.len().min(16)].copy_from_slice(&name[..name.len().min(16)]);

    let mut gd = vec![0u8; gdt as usize * BS];
    for g in 0..groups {
        let (bb, ib, it, _) = layout(g);
        let o = g as usize * 32;
        put32(&mut gd, o, bb);
        put32(&mut gd, o + 4, ib);
        put32(&mut gd, o + 8, it);
        put16(&mut gd, o + 12, free_blocks[g as usize] as u16);
        put16(&mut gd, o + 14, free_inodes[g as usize] as u16);
        put16(&mut gd, o + 16, if g == 0 { 2 } else { 0 });
    }

    let mut map: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
    for g in 0..groups {
        let start = g * BPG;
        let (bb, ib, _, _) = layout(g);
        if has_backup(g) {
            let mut s = sb;
            put16(&mut s, 90, g as u16);
            let mut blk = vec![0u8; BS];
            if g == 0 {
                blk[1024..2048].copy_from_slice(&s);
            } else {
                blk[..1024].copy_from_slice(&s);
            }
            map.insert(start as u64, blk);
            for i in 0..gdt as usize {
                map.insert((start + 1) as u64 + i as u64, gd[i * BS..(i + 1) * BS].to_vec());
            }
        }
        let mut bm = vec![0u8; BS];
        let used = used_blocks(g);
        for bit in 0..BPG {
            if bit < used || bit >= in_group(g) {
                bm[(bit / 8) as usize] |= 1 << (bit % 8);
            }
        }
        map.insert(bb as u64, bm);
        let mut im = vec![0xFFu8; BS];
        let used_i = if g == 0 { used_inodes0 } else { 0 };
        for i in 0..IPG / 8 {
            im[i as usize] = 0;
        }
        for bit in 0..used_i {
            im[(bit / 8) as usize] |= 1 << (bit % 8);
        }
        map.insert(ib as u64, im);
    }

    let (_, _, it0, _) = layout(0);
    let mut itb = vec![0u8; BS];
    let put_inode = |itb: &mut Vec<u8>, n: u32, v: [u8; INODE]| itb[(n as usize - 1) * INODE..n as usize * INODE].copy_from_slice(&v);
    put_inode(&mut itb, 2, inode(0o040755, 3, BS as u32, root_blk, now));
    put_inode(&mut itb, FIRST_INO, inode(0o040700, 2, BS as u32, lf_blk, now));
    let mut root = vec![(2, "."), (2, ".."), (FIRST_INO, "lost+found")];
    if conf {
        put_inode(&mut itb, FIRST_INO + 1, inode(0o100644, 1, CONF.len() as u32, conf_blk, now));
        root.push((FIRST_INO + 1, "persistence.conf"));
        let mut c = vec![0u8; BS];
        c[..CONF.len()].copy_from_slice(CONF);
        map.insert(conf_blk as u64, c);
    }
    map.insert(it0 as u64, itb);
    map.insert(root_blk as u64, dir_block(&root));
    map.insert(lf_blk as u64, dir_block(&[(FIRST_INO, "."), (2, "..")]));
    Image { blocks: total as u64, map }
}

pub fn write_image<W: Write>(img: &Image, w: &mut W, progress: &dyn Fn(u64, u64), cancelled: &dyn Fn() -> bool) -> std::io::Result<()> {
    let zeros = vec![0u8; 1 << 20];
    let total = img.blocks * BS as u64;
    let mut pos: u64 = 0;
    let gap = |w: &mut W, to: u64, pos: &mut u64| -> std::io::Result<()> {
        while *pos < to {
            if cancelled() {
                return Err(std::io::Error::other("cancelled"));
            }
            let n = (to - *pos).min(zeros.len() as u64) as usize;
            w.write_all(&zeros[..n])?;
            *pos += n as u64;
            progress(*pos, total);
        }
        Ok(())
    };
    for (blk, data) in &img.map {
        gap(w, blk * BS as u64, &mut pos)?;
        w.write_all(data)?;
        pos += BS as u64;
    }
    gap(w, total, &mut pos)?;
    w.flush()
}

pub fn create(path: &Path, size_mb: u64, flavour: Flavour, progress: &dyn Fn(u64, u64), cancelled: &dyn Fn() -> bool) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
    let img = build(size_mb << 20, flavour.label(), flavour == Flavour::Debian, now);
    let tmp = path.with_extension("dat.tmp");
    let r = (|| {
        let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp)?);
        write_image(&img, &mut f, progress, cancelled)?;
        f.into_inner().map_err(|e| e.into_error())?.sync_all()
    })();
    match r {
        Ok(()) => std::fs::rename(&tmp, path),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

pub fn register(root: &Path, image_rel: &str, backend_rel: &str) -> std::io::Result<PathBuf> {
    let (f, mut data) = crate::ventoyjson::load(root)?;
    let image = format!("/{}", image_rel.trim_start_matches('/'));
    let entry = json!({"image": image, "backend": format!("/{}", backend_rel.trim_start_matches('/')), "autosel": 1});
    let mut list = match data.remove("persistence") {
        Some(Value::Array(a)) => a,
        _ => vec![],
    };
    list.retain(|e| e.get("image").and_then(|i| i.as_str()) != Some(image.as_str()));
    list.push(entry);
    data.insert("persistence".into(), Value::Array(list));
    crate::ventoyjson::save(&f, data)?;
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_groups() {
        let v: Vec<u32> = (0..30).filter(|g| has_backup(*g)).collect();
        assert_eq!(v, vec![0, 1, 3, 5, 7, 9, 25, 27]);
    }

    #[test]
    fn superblock_is_valid() {
        let img = build(300 << 20, "casper-rw", false, 1);
        let mut out = Vec::new();
        write_image(&img, &mut out, &|_, _| {}, &|| false).unwrap();
        assert_eq!(out.len() as u64, img.blocks * BS as u64);
        assert_eq!(&out[1024 + 56..1024 + 58], &[0x53, 0xEF]);
        assert_eq!(&out[1024 + 120..1024 + 129], b"casper-rw");
    }

    #[test]
    fn registers_without_losing_other_keys() {
        let d = std::env::temp_dir().join(format!("rf-pers-{}", std::process::id()));
        std::fs::create_dir_all(d.join("ventoy")).unwrap();
        std::fs::write(d.join("ventoy").join("ventoy.json"), r#"{"control":[{"VTOY_DEFAULT_MENU_MODE":"1"}]}"#).unwrap();
        register(&d, "ISO/a.iso", "ventoy/persistence/a.dat").unwrap();
        register(&d, "ISO/a.iso", "ventoy/persistence/b.dat").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join("ventoy").join("ventoy.json")).unwrap()).unwrap();
        assert!(v.get("control").is_some());
        assert_eq!(v["persistence"].as_array().unwrap().len(), 1);
        assert_eq!(v["persistence"][0]["backend"], "/ventoy/persistence/b.dat");
        let _ = std::fs::remove_dir_all(&d);
    }
}
