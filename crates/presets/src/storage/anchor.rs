//! Only fixed or bounded internally generated leaf names are passed to these helpers.
use std::fs::File;
#[cfg(windows)]
use std::fs::OpenOptions;
use std::io;
use std::path::{Component, Path};

fn bad() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidInput)
}
fn regular(file: File) -> io::Result<File> {
    let m = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(bad());
        }
    }
    if !m.is_file() {
        return Err(bad());
    }
    Ok(file)
}

#[cfg(windows)]
pub(super) type DirectoryIdentity = gge_installer::native::FileIdentity;
#[cfg(target_os = "linux")]
pub(super) type DirectoryIdentity = (u64, u64);

#[cfg(windows)]
pub(super) struct Dir {
    path: std::path::PathBuf,
    // Pin each ancestor and the leaf without delete sharing. An open directory handle
    // prevents replacing it with a junction between checking attributes and using a child path.
    pins: Vec<File>,
}
#[cfg(windows)]
impl Dir {
    pub fn parent(p: &Path) -> io::Result<Self> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use std::path::{PathBuf, Prefix};
        if !p.is_absolute() || p.components().count() > 32 {
            return Err(bad());
        }
        let mut path = PathBuf::new();
        let mut pins = Vec::new();
        for c in p.components() {
            match c {
                Component::Prefix(v) if matches!(v.kind(), Prefix::Disk(_)) => {
                    path.push(v.as_os_str());
                    continue;
                }
                Component::RootDir | Component::Normal(_) => path.push(c.as_os_str()),
                _ => return Err(bad()),
            }
            let f = OpenOptions::new()
                .read(true)
                .share_mode(1 | 2)
                .custom_flags(0x0200_0000 | 0x0020_0000)
                .open(&path)?;
            let m = f.metadata()?;
            if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
                return Err(bad());
            }
            pins.push(f);
        }
        Ok(Self { path, pins })
    }
    pub fn identity(&self) -> Option<DirectoryIdentity> {
        gge_installer::native::held_directory_identity(self.pins.last()?).ok()
    }
    /// Preserve the original exact path and all existing directory pins, but
    /// compare the actual held handles as well: a DOS mapping can change the
    /// physical meaning of the same drive spelling.
    pub fn same_identity(&self, other: &Self, expected: DirectoryIdentity) -> bool {
        self.path == other.path
            && self.identity() == Some(expected)
            && other.identity() == Some(expected)
    }
    pub fn child(&self, name: &str, create: bool) -> io::Result<Self> {
        let path = self.path.join(name);
        if create {
            std::fs::create_dir(&path)?;
        }
        Self::parent(&path)
    }
    pub fn create(&self, name: &str) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(0x0020_0000)
            .open(self.path.join(name))
            .and_then(regular)
    }
    pub fn read(&self, name: &str) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x0020_0000)
            .open(self.path.join(name))
            .and_then(regular)
    }
    pub fn publish(&self, _pin: &File, from: &str, to: &str) -> io::Result<()> {
        std::fs::hard_link(self.path.join(from), self.path.join(to))
    }
    pub fn sync(&self) -> io::Result<()> {
        // File contents flushed, atomic namespace publication observed; directory-fsync
        // equivalence on Windows not claimed. See Durability in the public API.
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(super) struct Dir(File);
#[cfg(target_os = "linux")]
impl Dir {
    pub fn parent(p: &Path) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, openat};
        if !p.is_absolute() || p.components().count() > 32 {
            return Err(bad());
        }
        let mut d = File::open("/")?;
        for c in p.components() {
            match c {
                Component::RootDir => {}
                Component::Normal(s) => {
                    d = File::from(openat(
                        &d,
                        s,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                        Mode::empty(),
                    )?);
                }
                _ => return Err(bad()),
            }
        }
        Ok(Self(d))
    }
    pub fn identity(&self) -> Option<DirectoryIdentity> {
        use std::os::unix::fs::MetadataExt;
        self.0.metadata().ok().map(|m| (m.dev(), m.ino()))
    }
    pub fn same_identity(&self, other: &Self, expected: DirectoryIdentity) -> bool {
        self.identity() == Some(expected) && other.identity() == Some(expected)
    }
    pub fn child(&self, name: &str, create: bool) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, mkdirat, openat};
        if create {
            mkdirat(&self.0, name, Mode::from_bits_truncate(0o700))?;
            self.sync()?;
        }
        Ok(Self(File::from(openat(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?)))
    }
    pub fn create(&self, name: &str) -> io::Result<File> {
        use rustix::fs::{Mode, OFlags, openat};
        regular(File::from(openat(
            &self.0,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )?))
    }
    pub fn read(&self, name: &str) -> io::Result<File> {
        use rustix::fs::{Mode, OFlags, openat};
        regular(File::from(openat(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?))
    }
    pub fn publish(&self, pin: &File, _from: &str, to: &str) -> io::Result<()> {
        use rustix::fs::{AtFlags, CWD, linkat};
        use std::os::fd::AsRawFd;
        // Link the open, verified inode, not a second lookup of a replaceable staging name.
        let fd = format!("/proc/self/fd/{}", pin.as_raw_fd());
        linkat(CWD, fd.as_str(), &self.0, to, AtFlags::SYMLINK_FOLLOW)?;
        Ok(())
    }
    pub fn sync(&self) -> io::Result<()> {
        self.0.sync_all()
    }
}
