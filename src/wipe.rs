use crate::i18n::trn;
use crate::usb::Drive;

pub const FS: [&str; 3] = ["exFAT", "NTFS", "FAT32"];

pub fn check_safe(drive: &Drive) -> (i64, Option<String>) {
    #[cfg(not(windows))]
    {
        let _ = drive;
        (-1, Some(trn("drive_reset_is_only_available").into()))
    }
    #[cfg(windows)]
    {
        use crate::usb::{device_number, is_removable, is_usb_bus};
        let Some(n) = device_number(&drive.mountpoint) else {
            return (-1, Some(trn("could_not_identify_the_physical_2").into()));
        };
        let sys = format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()));
        let exe = std::env::current_exe().ok().map(|p| p.to_string_lossy().chars().take(3).collect::<String>()).unwrap_or_default();
        let app = crate::catalog::app_dir().to_string_lossy().chars().take(3).collect::<String>();
        for (label, path) in [("Windows", sys), ("RescueForge", exe), (trn("the_rescueforge_cache"), app)] {
            if device_number(&path) == Some(n) {
                return (n as i64, Some(crate::tr!("this_disk_contains_operation_refused", label)));
            }
        }
        if !(is_usb_bus(&drive.mountpoint) || is_removable(&drive.mountpoint)) {
            return (n as i64, Some(trn("this_disk_is_not_recognised").into()));
        }
        (n as i64, None)
    }
}

pub fn build_script(disk: i64, fs: &str, label: &str, style: &str, letter: char) -> String {
    let fs = if FS.contains(&fs) { fs } else { "exFAT" };
    let max = if fs == "FAT32" { 11 } else { 32 };
    let mut label: String = label.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-')).take(max).collect();
    if label.is_empty() {
        label = "USB".into();
    }
    [
        format!("select disk {}", disk),
        "clean".into(),
        if style == "gpt" { "convert gpt".into() } else { "convert mbr".into() },
        "create partition primary".into(),
        format!("format fs={} quick label=\"{}\"", fs.to_lowercase(), label),
        format!("assign letter={}", letter.to_ascii_uppercase()),
        "exit".into(),
        String::new(),
    ]
    .join("\n")
}

#[cfg(windows)]
pub fn format_drive(drive: &Drive, fs: &str, label: &str, style: &str) -> (bool, String) {
    use std::os::windows::process::CommandExt;
    let (n, err) = check_safe(drive);
    if let Some(e) = err {
        return (false, e);
    }
    if fs == "FAT32" && drive.total > 33 * 10u64.pow(9) {
        return (false, trn("windows_limits_fat32_to_32").into());
    }
    let letter = drive.mountpoint.chars().next().unwrap_or('E');
    let script = std::env::temp_dir().join("rescueforge_wipe.txt");
    if std::fs::write(&script, build_script(n, fs, label, style, letter)).is_err() {
        return (false, trn("could_not_write_the_diskpart").into());
    }
    let p = std::process::Command::new("diskpart").arg("/s").arg(&script).creation_flags(0x0800_0000).output();
    let _ = std::fs::remove_file(&script);
    let (ok, out) = match p {
        Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string()),
        Err(e) => return (false, e.to_string()),
    };
    for _ in 0..20 {
        if std::path::Path::new(&format!("{}:\\", letter)).exists() {
            return (ok, out);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    (false, if out.is_empty() { trn("the_drive_did_not_reappear").into() } else { out })
}

#[cfg(not(windows))]
pub fn format_drive(drive: &Drive, _fs: &str, _label: &str, _style: &str) -> (bool, String) {
    check_safe(drive).1.map(|e| (false, e)).unwrap_or((false, String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script() {
        let s = build_script(3, "FAT32", "Ma clé!*USB trop long", "mbr", 'e');
        assert!(s.contains("select disk 3\nclean\nconvert mbr\ncreate partition primary"));
        assert!(s.contains("format fs=fat32 quick label=\"Ma clUSB tr\""), "{}", s);
        assert!(s.contains("assign letter=E"));
        assert!(build_script(1, "ext4", "", "gpt", 'f').contains("convert gpt"));
        assert!(build_script(1, "ext4", "", "gpt", 'f').contains("fs=exfat quick label=\"USB\""));
    }
}
