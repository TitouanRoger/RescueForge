use crate::i18n::trn;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub device: String,
    pub mountpoint: String,
    pub fstype: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn has_ventoy(&self) -> bool {
        self.label.to_uppercase() == "VENTOY" || Path::new(&self.mountpoint).join("ventoy").is_dir()
    }
    pub fn display(&self) -> String {
        crate::tr!(
            "{}  {}  ({} / {} Go libres)",
            self.mountpoint,
            if self.label.is_empty() { trn("unnamed") } else { &self.label },
            format!("{:.1}", self.free as f64 / 1e9),
            format!("{:.1}", self.total as f64 / 1e9)
        )
    }
}

pub fn is_admin() -> bool {
    #[cfg(windows)]
    {
        unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        std::env::var("USER").map(|u| u == "root").unwrap_or(false) || std::env::var("EUID").map(|u| u == "0").unwrap_or(false)
    }
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, GetDriveTypeW, GetVolumeInformationW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    pub fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn open_volume(mount: &str) -> Option<isize> {
        let letter = mount.chars().next()?;
        let path = wide(&format!("\\\\.\\{}:", letter));
        let h = unsafe { CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
        let _ = GENERIC_READ;
        if h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(h as isize)
        }
    }

    fn ioctl(mount: &str, code: u32, input: Option<&[u8]>, out: &mut [u8]) -> bool {
        let Some(h) = open_volume(mount) else { return false };
        let mut ret = 0u32;
        let (ip, il) = input.map(|i| (i.as_ptr() as *const _, i.len() as u32)).unwrap_or((std::ptr::null(), 0));
        let ok = unsafe { DeviceIoControl(h as *mut _, code, ip, il, out.as_mut_ptr() as *mut _, out.len() as u32, &mut ret, std::ptr::null_mut()) };
        unsafe { CloseHandle(h as *mut _) };
        ok != 0
    }

    pub fn is_usb_bus(mount: &str) -> bool {
        let query = [0u8; 12];
        let mut out = vec![0u8; 1024];
        ioctl(mount, 0x002D_1400, Some(&query), &mut out) && u32::from_le_bytes(out[28..32].try_into().unwrap()) == 7
    }

    pub fn device_number(mount: &str) -> Option<u32> {
        let mut out = [0u8; 12];
        if ioctl(mount, 0x002D_1080, None, &mut out) {
            Some(u32::from_le_bytes(out[4..8].try_into().unwrap()))
        } else {
            None
        }
    }

    pub fn is_removable(mount: &str) -> bool {
        let m = wide(mount);
        unsafe { GetDriveTypeW(m.as_ptr()) == 2 }
    }

    pub fn volume_info(mount: &str) -> (String, u32, bool) {
        let m = wide(mount);
        let mut label = [0u16; 261];
        let mut serial = 0u32;
        let ok = unsafe { GetVolumeInformationW(m.as_ptr(), label.as_mut_ptr(), 261, &mut serial, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
        let end = label.iter().position(|&c| c == 0).unwrap_or(0);
        (String::from_utf16_lossy(&label[..end]), serial, ok != 0)
    }
}

pub fn device_number(mount: &str) -> Option<u32> {
    #[cfg(windows)]
    {
        win::device_number(mount)
    }
    #[cfg(not(windows))]
    {
        let _ = mount;
        None
    }
}

pub fn is_usb_bus(mount: &str) -> bool {
    #[cfg(windows)]
    {
        win::is_usb_bus(mount)
    }
    #[cfg(not(windows))]
    {
        let _ = mount;
        false
    }
}

pub fn is_removable(mount: &str) -> bool {
    #[cfg(windows)]
    {
        win::is_removable(mount)
    }
    #[cfg(not(windows))]
    {
        let _ = mount;
        false
    }
}

#[cfg(not(windows))]
fn lsblk(field: &str, dev: &str) -> String {
    std::process::Command::new("lsblk").args(["-no", field, dev]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn label_of(_dev: &str, _mount: &str) -> String {
    #[cfg(windows)]
    {
        win::volume_info(_mount).0
    }
    #[cfg(not(windows))]
    {
        lsblk("LABEL", _dev)
    }
}

pub fn volume_serial(mount: &str) -> String {
    #[cfg(windows)]
    {
        let (_, s, ok) = win::volume_info(mount);
        if ok {
            format!("{:08X}", s)
        } else {
            String::new()
        }
    }
    #[cfg(not(windows))]
    {
        lsblk("UUID", mount)
    }
}

pub fn list_drives() -> Vec<Drive> {
    let mut res = Vec::new();
    let disks = sysinfo::Disks::new_with_refreshed_list();
    for d in disks.list() {
        let mount = d.mount_point().to_string_lossy().into_owned();
        let device = d.name().to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
            if mount.get(..2).map(|m| m.to_uppercase()) == Some(sys) {
                continue;
            }
            if !(d.is_removable() || win::is_removable(&mount) || win::is_usb_bus(&mount)) {
                continue;
            }
        }
        #[cfg(not(windows))]
        {
            if !(mount.starts_with("/media/") || mount.starts_with("/run/media/")) {
                continue;
            }
        }
        let total = d.total_space();
        if total == 0 {
            continue;
        }
        res.push(Drive {
            device,
            mountpoint: mount.clone(),
            fstype: d.file_system().to_string_lossy().into_owned(),
            label: label_of(&d.name().to_string_lossy(), &mount),
            total,
            free: d.available_space(),
        });
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_and_ventoy_label() {
        let d = Drive { device: "x".into(), mountpoint: "/nonexistent".into(), fstype: "exfat".into(), label: "ventoy".into(), total: 8_000_000_000, free: 4_000_000_000 };
        assert!(d.has_ventoy());
        assert!(d.display().contains("4.0 / 8.0 Go libres"));
    }
}
