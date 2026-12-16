use std::path::{Path, PathBuf};

pub fn find() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "qemu-system-x86_64.exe" } else { "qemu-system-x86_64" };
    if let Some(paths) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&paths) {
            let p = d.join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let p = PathBuf::from(base).join("qemu").join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn base(exe: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    c.args(["-m", "2048", "-smp", "2", "-accel", "whpx", "-accel", "tcg", "-name", "RescueForge"]);
    c
}

pub fn launch_iso(exe: &Path, iso: &Path) -> std::io::Result<()> {
    base(exe).arg("-cdrom").arg(iso).args(["-boot", "d"]).spawn().map(|_| ())
}

pub fn launch_disk(exe: &Path, disk: u32) -> std::io::Result<()> {
    base(exe).arg("-drive").arg(format!("file=\\\\.\\PhysicalDrive{},format=raw", disk)).spawn().map(|_| ())
}
