use crate::catalog::{app_dir, gh_headers};
use crate::i18n::trn;
use crate::downloader::{download, sha256_file, Progress, Token};
use crate::http::{Http, RESOLVE_TIMEOUT};
use crate::usb::Drive;
use anyhow::{anyhow, bail, Result};
use regex::bytes::Regex as BRegex;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const API: &str = "https://api.github.com/repos/ventoy/Ventoy/releases/latest";

async fn latest_release(http: &Http) -> Result<Value> {
    let mut rb = http.get(API).timeout(RESOLVE_TIMEOUT);
    if let Some(a) = gh_headers() {
        rb = rb.header(reqwest::header::AUTHORIZATION, a);
    }
    Ok(rb.send().await?.error_for_status()?.json().await?)
}

fn rglob(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = rglob(&p, name) {
                return Some(f);
            }
        } else if e.file_name().to_string_lossy() == name {
            return Some(p);
        }
    }
    None
}

pub async fn ensure_ventoy(http: &Http, log: &(dyn Fn(String) + Send + Sync), cancel: &Token, cb: &Progress) -> Result<PathBuf> {
    let (suffix, exe) = if cfg!(windows) { ("windows.zip", "Ventoy2Disk.exe") } else { ("linux.tar.gz", "Ventoy2Disk.sh") };
    let rel = latest_release(http).await?;
    let tag = rel["tag_name"].as_str().unwrap_or("?").to_string();
    let asset = rel["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str().map(|n| n.ends_with(suffix)).unwrap_or(false))).ok_or_else(|| anyhow!("{}", crate::tr!("no_ventoy_file_in_the", suffix)))?;
    let target = app_dir().join("ventoy").join(&tag);
    if target.exists() {
        if let Some(f) = rglob(&target, exe) {
            log(crate::tr!("ventoy_already_cached", tag));
            return Ok(f.parent().unwrap().to_path_buf());
        }
    }
    log(crate::tr!("downloading_ventoy", tag));
    std::fs::create_dir_all(&target)?;
    let arc = target.join(asset["name"].as_str().unwrap_or("ventoy.bin"));
    download(http, asset["browser_download_url"].as_str().unwrap_or(""), &arc, cb, cancel, &[]).await.map_err(|e| anyhow!(e.to_string()))?;
    if let Some(d) = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")) {
        let got = sha256_file(&arc, &|_, _| {}, cancel).map_err(|e| anyhow!(e.to_string()))?;
        if got != d {
            let _ = std::fs::remove_file(&arc);
            bail!("{}", crate::tr!("ventoy_sha256_invalid"));
        }
        log(trn("ventoy_sha256_verified").into());
    }
    if arc.extension().map(|e| e == "zip").unwrap_or(false) {
        zip::ZipArchive::new(std::fs::File::open(&arc)?)?.extract(&target)?;
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(&arc)?)).unpack(&target)?;
    }
    let _ = std::fs::remove_file(&arc);
    let f = rglob(&target, exe).ok_or_else(|| anyhow!("{}", crate::tr!("not_found_in_the_archive", exe)))?;
    Ok(f.parent().unwrap().to_path_buf())
}

#[derive(Clone, Debug)]
pub struct VentoyOpts {
    pub gpt: bool,
    pub secure_boot: bool,
    pub reserve_mb: u64,
    pub nousbcheck: bool,
    pub fs: String,
    pub nondest: bool,
}

impl Default for VentoyOpts {
    fn default() -> Self {
        VentoyOpts { gpt: false, secure_boot: true, reserve_mb: 0, nousbcheck: false, fs: String::new(), nondest: false }
    }
}

pub fn run_ventoy(folder: &Path, drive: &Drive, update: bool, o: &VentoyOpts) -> (i32, String) {
    let input: Option<&str> = if cfg!(windows) { None } else { Some("y\ny\n") };
    let mut cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd = std::process::Command::new(folder.join("Ventoy2Disk.exe"));
        cmd.arg("VTOYCLI").arg(if update { "/U" } else { "/I" }).arg(format!("/Drive:{}", drive.mountpoint.chars().take(2).collect::<String>()));
        if !o.secure_boot {
            cmd.arg("/NOSB");
        }
        if !update {
            if o.gpt {
                cmd.arg("/GPT");
            }
            if o.reserve_mb > 0 {
                cmd.arg(format!("/R:{}", o.reserve_mb));
            }
            if o.nousbcheck {
                cmd.arg("/NOUSBCheck");
            }
            if !o.fs.is_empty() {
                cmd.arg(format!("/FS:{}", o.fs));
            }
            if o.nondest {
                cmd.arg("/NonDest");
            }
        }
        for n in ["cli_done.txt", "cli_log.txt", "cli_percent.txt"] {
            let _ = std::fs::remove_file(folder.join(n));
        }
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let dev = strip_partition(&drive.device);
        cmd = std::process::Command::new("bash");
        cmd.arg(folder.join("Ventoy2Disk.sh")).arg(if update { "-u" } else { "-i" });
        if !update {
            if o.gpt {
                cmd.arg("-g");
            }
            if o.secure_boot {
                cmd.arg("-s");
            }
            if o.reserve_mb > 0 {
                cmd.arg("-r").arg(o.reserve_mb.to_string());
            }
        }
        cmd.arg(dev);
    }
    cmd.current_dir(folder).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    if input.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (1, e.to_string()),
    };
    if let (Some(i), Some(mut sin)) = (input, child.stdin.take()) {
        use std::io::Write;
        let _ = sin.write_all(i.as_bytes());
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => return (1, e.to_string()),
    };
    let mut rc = out.status.code().unwrap_or(1);
    let mut text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
    let (done, log) = (folder.join("cli_done.txt"), folder.join("cli_log.txt"));
    if done.exists() {
        rc = if std::fs::read_to_string(&done).unwrap_or_default().trim() == "0" { 0 } else { 1 };
        if rc != 0 && log.exists() {
            let l = std::fs::read_to_string(&log).unwrap_or_default();
            let tail: String = l.chars().rev().take(800).collect::<Vec<_>>().into_iter().rev().collect();
            text = format!("{}\n{}", text, tail).trim().to_string();
        }
    }
    (rc, text)
}

#[cfg(not(windows))]
fn strip_partition(device: &str) -> String {
    regex::Regex::new(r"p?\d+$").unwrap().replace(device, "").into_owned()
}

const EFI_SIZE: u64 = 32 << 20;

pub async fn latest_version(http: &Http) -> Result<String> {
    let rel = latest_release(http).await?;
    Ok(rel["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string())
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn le64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

pub fn efi_partition(head: &[u8]) -> Option<(u64, u64)> {
    if head.len() < 512 {
        return None;
    }
    let ss: usize = if head.get(4096..4104) == Some(b"EFI PART") { 4096 } else { 512 };
    let mut parts: Vec<(u64, u64)> = Vec::new();
    if head.get(ss..ss + 8) == Some(b"EFI PART") {
        let (lba, n, esz) = (le64(head, ss + 72), le32(head, ss + 80) as usize, le32(head, ss + 84) as usize);
        let base = lba as usize * ss;
        for i in 0..n.min(128) {
            let Some(e) = head.get(base + i * esz..base + (i + 1) * esz) else { break };
            if e.len() >= 48 && e[..16] != [0u8; 16] {
                let (first, last) = (le64(e, 32), le64(e, 40));
                parts.push((first * ss as u64, (last - first + 1) * ss as u64));
            }
        }
    } else {
        for i in 0..4 {
            let e = &head[446 + 16 * i..462 + 16 * i];
            let (start, sects) = (le32(e, 8) as u64, le32(e, 12) as u64);
            if sects > 0 {
                parts.push((start * 512, sects * 512));
            }
        }
    }
    parts.into_iter().find(|p| p.1 == EFI_SIZE)
}

pub fn scan<R: Read>(f: &mut R, length: u64) -> Option<String> {
    let rx = BRegex::new(r#"set\s+VENTOY_VERSION="(\d+\.\d+\.\d+)""#).unwrap();
    let (mut tail, mut read) = (Vec::<u8>::new(), 0u64);
    let mut buf = vec![0u8; 4 << 20];
    while read < length {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        let mut data = std::mem::take(&mut tail);
        data.extend_from_slice(&buf[..n]);
        if let Some(m) = rx.captures(&data) {
            return Some(String::from_utf8_lossy(&m[1]).into_owned());
        }
        tail = data[data.len().saturating_sub(64)..].to_vec();
        read += n as u64;
    }
    None
}

pub fn version_in_disk<R: Read + Seek>(f: &mut R) -> Option<String> {
    f.seek(SeekFrom::Start(0)).ok()?;
    let mut head = vec![0u8; 32768];
    f.read_exact(&mut head).ok()?;
    let part = efi_partition(&head)?;
    f.seek(SeekFrom::Start(part.0)).ok()?;
    scan(f, part.1)
}

pub fn installed_version(drive: &Drive) -> Option<String> {
    #[cfg(windows)]
    {
        let n = crate::usb::device_number(&drive.mountpoint)?;
        let mut f = std::fs::File::open(format!("\\\\.\\PhysicalDrive{}", n)).ok()?;
        version_in_disk(&mut f)
    }
    #[cfg(not(windows))]
    {
        let dev = regex::Regex::new(r"(p?)\d+$").unwrap().replace(&drive.device, "${1}2").into_owned();
        let mut f = std::fs::File::open(dev).ok()?;
        scan(&mut f, EFI_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn mbr_image(version: &str) -> Vec<u8> {
        let start_sector: u32 = 2048;
        let sects: u32 = 65536;
        let mut img = vec![0u8; (start_sector as usize + sects as usize) * 512];
        img[446 + 8..446 + 12].copy_from_slice(&100u32.to_le_bytes());
        img[446 + 12..446 + 16].copy_from_slice(&1000u32.to_le_bytes());
        img[462 + 8..462 + 12].copy_from_slice(&start_sector.to_le_bytes());
        img[462 + 12..462 + 16].copy_from_slice(&sects.to_le_bytes());
        let cfg = format!("# grub\nset VENTOY_VERSION=\"{}\"\n", version);
        let off = start_sector as usize * 512 + 5 * (1 << 20) + 17;
        img[off..off + cfg.len()].copy_from_slice(cfg.as_bytes());
        img
    }

    #[test]
    fn reads_version_from_mbr_image() {
        assert_eq!(version_in_disk(&mut Cursor::new(mbr_image("1.0.99"))), Some("1.0.99".to_string()));
    }

    #[test]
    fn no_efi_partition() {
        assert_eq!(version_in_disk(&mut Cursor::new(vec![0u8; 100_000])), None);
    }

    #[test]
    fn scan_across_chunk_boundary() {
        let mut data = vec![b'x'; (4 << 20) - 10];
        data.extend_from_slice(b"set VENTOY_VERSION=\"2.3.4\"");
        data.extend(vec![b'y'; 100]);
        assert_eq!(scan(&mut Cursor::new(data), 32 << 20), Some("2.3.4".to_string()));
    }

    #[test]
    fn gpt_partition_table() {
        let mut head = vec![0u8; 32768];
        head[512..520].copy_from_slice(b"EFI PART");
        head[512 + 72..512 + 80].copy_from_slice(&2u64.to_le_bytes());
        head[512 + 80..512 + 84].copy_from_slice(&128u32.to_le_bytes());
        head[512 + 84..512 + 88].copy_from_slice(&128u32.to_le_bytes());
        let base = 2 * 512 + 128;
        head[base..base + 16].copy_from_slice(&[1u8; 16]);
        head[base + 32..base + 40].copy_from_slice(&4096u64.to_le_bytes());
        head[base + 40..base + 48].copy_from_slice(&(4096u64 + 65535).to_le_bytes());
        assert_eq!(efi_partition(&head), Some((4096 * 512, 32 << 20)));
    }
}
