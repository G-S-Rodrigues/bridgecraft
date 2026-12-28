//! What the system and other apps keep beside a file's contents, such as Finder
//! tags, comments, access rules and where a download came from. A saved file is
//! a new file to the disk, so all of it has to be brought along.
//!
//! All unsafe code for reading and saving files is here.
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::path::Path;

/// Whether the system says that a file's contents are only in the cloud, so that
/// reading them would download them first. Asking this downloads nothing.
#[cfg(target_os = "macos")]
pub fn is_online_only(m: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    /// `SF_DATALESS` in Apple's sys/stat.h. Only the system can set it.
    const DATALESS: u32 = 0x4000_0000;
    m.st_flags() & DATALESS != 0
}
#[cfg(windows)]
pub fn is_online_only(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    m.file_attributes() & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0
}
/// Linux has no common mark for this.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_online_only(_: &Metadata) -> bool { false }

/// Whether the system or a person marked it as hidden. A name can say so as well:
/// see `entry::is_hidden`.
#[cfg(target_os = "macos")]
pub fn is_marked_hidden(m: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    /// `UF_HIDDEN` in Apple's sys/stat.h.
    const HIDDEN: u32 = 0x8000;
    m.st_flags() & HIDDEN != 0
}
#[cfg(windows)]
pub fn is_marked_hidden(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    m.file_attributes() & HIDDEN_OR_SYSTEM != 0
}
/// Linux only goes by the name.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_marked_hidden(_: &Metadata) -> bool { false }

/// Windows has one more mark, for files that opening alone would fetch. It is only
/// given in the listing of a folder; anywhere else the same number means something
/// different. So this takes attributes from there and nowhere else.
#[cfg(windows)]
pub fn listed_as_online_only(attributes: u32) -> bool {
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    attributes & RECALL_ON_OPEN != 0
}
/// The number a file has on its disk, which stays when it gets another name. Asking downloads nothing.
#[cfg(unix)]
pub fn number_of(_: &Path, m: &Metadata) -> Option<u64> { Some(std::os::unix::fs::MetadataExt::ino(m)) }
#[cfg(windows)]
pub fn number_of(file: &Path, _: &Metadata) -> Option<u64> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
    let how = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;
    let open = OpenOptions::new().access_mode(0).custom_flags(how.0).open(file).ok()?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file is open until this returns, and `about` is of the type that is filled in.
    unsafe { GetFileInformationByHandle(HANDLE(open.as_raw_handle()), &mut about) }.ok()?;
    Some(u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow))
}

/// The file that opening this one would fetch: itself, or what it leads to as a link.
#[cfg(windows)]
pub fn recalled(file: &Path) -> Option<std::path::PathBuf> { with_mark(file, listed_as_online_only) }
#[cfg(windows)]
fn with_mark(file: &Path, has: fn(u32) -> bool) -> Option<std::path::PathBuf> {
    const REPARSE_POINT: u32 = 0x400;
    const MOST_LINKS: u32 = 32;
    let mut at = file.to_path_buf();
    for _ in 0..MOST_LINKS {
        let a = listed(&at)?;
        if has(a) { return Some(at) }
        if a & REPARSE_POINT == 0 { return None }
        // Reads the link itself. This fails for anything else, such as a file of a cloud service.
        at = at.parent()?.join(std::fs::read_link(&at).ok()?);
    }
    None
}
/// The attributes that a folder's listing gives for one file, without opening it.
#[cfg(windows)]
fn listed(file: &Path) -> Option<u32> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    /// Longer names than this, in full, need the form without a limit.
    const SHORT: usize = 200;
    let name = if file.is_absolute() && file.as_os_str().len() < SHORT { HSTRING::from(file) } else { long(file).ok()? };
    let mut found = WIN32_FIND_DATAW::default();
    // SAFETY: the name is a live, zero-ended string, `found` is ours to write to, and
    // the search is closed right away.
    unsafe {
        let search = FindFirstFileW(&name, &mut found).ok()?;
        let _ = FindClose(search);
    }
    Some(found.dwFileAttributes)
}

/// Lets this thread fetch files from the cloud by reading them. A Mac may refuse that otherwise.
pub fn allow_downloads() {
    #[cfg(target_os = "macos")]
    {
        // From sys/resource.h. The libc crate doesn't have these.
        extern "C" { fn setiopolicy_np(kind: libc::c_int, scope: libc::c_int, policy: libc::c_int) -> libc::c_int; }
        const MATERIALIZE_DATALESS_FILES: libc::c_int = 3;
        const THIS_THREAD: libc::c_int = 1;
        const ON: libc::c_int = 2;
        // SAFETY: a plain system call with three numbers. If it fails, reading the file will say so.
        unsafe { setiopolicy_np(MATERIALIZE_DATALESS_FILES, THIS_THREAD, ON); }
    }
}

/// Where drives are mounted, from the system's own list. No drive is asked anything.
#[cfg(target_os = "macos")]
pub fn mount_points() -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    const MOST: usize = 1024;
    // SAFETY: all zeros is a valid record, and the call is told how many bytes it may write.
    let (all, n) = unsafe {
        let mut all = vec![std::mem::zeroed::<libc::statfs>(); MOST];
        let n = libc::getfsstat(all.as_mut_ptr(), std::mem::size_of_val(&all[..]) as libc::c_int, libc::MNT_NOWAIT);
        (all, n)
    };
    all.iter().take(n.max(0) as usize).map(|m| {
        let name: Vec<u8> = m.f_mntonname.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        std::ffi::OsStr::from_bytes(&name).into()
    }).collect()
}

/// A path the way that the system's own functions take it.
#[cfg(unix)]
fn c_name(p: &Path) -> io::Result<std::ffi::CString> { Ok(std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()))?) }

/// How many bytes the disk of this folder still has room for.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // the types differ between systems
pub fn room(folder: &Path) -> Option<u64> {
    let name = c_name(folder).ok()?;
    let mut about = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the name is live and zero-ended, and all zeros is a valid record, should the call fail.
    let about = unsafe { if libc::statvfs(name.as_ptr(), about.as_mut_ptr()) != 0 { return None } about.assume_init() };
    Some(about.f_bavail as u64 * about.f_frsize as u64)
}
#[cfg(windows)]
pub fn room(folder: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    // SAFETY: the name is a live, zero-ended string, and `free` is ours to write to.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Opens a file without waiting, as a pipe nobody writes to would make us do.
#[cfg(unix)]
pub fn open_at_once(file: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    const TRIES: u32 = 20;
    for _ in 1..TRIES {
        match OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(file) {
            // Linux says this when a file server has to give up its hold on the file first.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(50)),
            done => return done,
        }
    }
    Err(io::ErrorKind::ResourceBusy.into())
}
/// Reading may wait again: a file can be on a network, or not downloaded yet.
#[cfg(unix)]
pub fn may_wait(f: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the file is open for both calls, and these only read and set its flags.
    let done = unsafe { let flags = libc::fcntl(f.as_raw_fd(), libc::F_GETFL); libc::fcntl(f.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) };
    if done == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
/// Windows doesn't wait for pipes when it opens them.
#[cfg(windows)]
pub fn open_at_once(file: &Path) -> io::Result<File> { File::open(file) }
#[cfg(windows)]
pub fn may_wait(_: &File) -> io::Result<()> { Ok(()) }

/// Prepares a new file that no one else can open more freely than the old one.
#[cfg(unix)]
pub fn as_private(new: &mut OpenOptions, old: &Metadata) {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    new.mode(old.permissions().mode());
}
/// Windows keeps marks such as Hidden in the file itself.
#[cfg(windows)]
pub fn as_private(new: &mut OpenOptions, old: &Metadata) {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const HIDDEN_SYSTEM_ARCHIVE: u32 = 0x2 | 0x4 | 0x20;
    new.attributes(old.file_attributes() & HIDDEN_SYSTEM_ARCHIVE);
}
/// Makes an empty file that the system's own windows don't show. Where a dot in front of the name does that, there is nothing to do.
pub fn make_hidden(file: &Path) -> io::Result<()> {
    #[cfg(windows)]
    { use std::os::windows::fs::OpenOptionsExt; const HIDDEN: u32 = 0x2; OpenOptions::new().write(true).create_new(true).attributes(HIDDEN).open(file)?; }
    let _ = file;
    Ok(())
}
/// For what only this user should read. On Windows the user's own folder sees to that.
pub fn for_us_only(new: &mut OpenOptions) {
    #[cfg(unix)]
    { use std::os::unix::fs::OpenOptionsExt; new.mode(0o600); }
    #[cfg(windows)]
    { let _ = new; }
}
/// The same for a file or folder that is there already. A disk without such rules keeps its own.
pub fn close_to_others(path: &Path) {
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt;
      let mode = if path.is_dir() { 0o700 } else { 0o600 };
      let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)); }
    #[cfg(windows)]
    { let _ = path; }
}

/// Copies them to the new file before it takes the old one's place. Not every
/// disk can hold them; if one can't, the contents still matter more.
#[cfg(unix)]
pub fn copy(old: &Path, new: &File) {
    use xattr::FileExt;
    #[cfg(target_os = "macos")]
    copy_access_rules(old, new);
    for name in xattr::list(old).into_iter().flatten() {
        if let Ok(Some(value)) = xattr::get(old, &name) { let _ = new.set_xattr(&name, &value); }
    }
}
/// Windows brings them along in `swap`.
#[cfg(windows)]
pub fn copy(_: &Path, _: &File) {}

/// Goes first: even when asked for access rules only, macOS also rewrites where a
/// download came from and when. The exact attribute is put back after this.
#[cfg(target_os = "macos")]
fn copy_access_rules(old: &Path, new: &File) {
    use std::os::fd::AsRawFd;
    let Ok(old) = crate::files::open(old) else { return };
    // SAFETY: both files stay open for the whole call, and a null state means defaults.
    unsafe { libc::fcopyfile(old.as_raw_fd(), new.as_raw_fd(), std::ptr::null_mut(), libc::COPYFILE_ACL) };
}

/// Puts `new` in the place of `old`, in one step except on Windows: there it takes two, and
/// between them the old file has a hidden name that carries its own.
#[cfg(not(windows))]
pub fn swap(new: &Path, old: &Path) -> io::Result<()> { std::fs::rename(new, old) }
#[cfg(windows)]
pub fn swap(new: &Path, old: &Path) -> io::Result<()> {
    if !old.is_file() { return std::fs::rename(new, old) }
    swap_by(replace_file, new, old)
}
/// The system's call: `new` takes the place of `old`, whose file goes to the name `kept`.
#[cfg(windows)]
fn replace_file(new: &Path, old: &Path, kept: &Path) -> io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS};
    // SAFETY: all three names are live, zero-ended strings, and the rest must be empty.
    unsafe { ReplaceFileW(&HSTRING::from(old), &HSTRING::from(new), &HSTRING::from(kept), REPLACE_FILE_FLAGS(0), None, None) }.map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

/// `swap` around the system's call, which `replace` stands for: `replace(new, old, kept)` puts
/// `new` in the place of `old`, whose file goes to the name `kept`. However the call ends, one whole
/// file is left, under the name of `old` or one that carries it.
#[cfg(any(windows, test))]
fn swap_by(replace: impl FnOnce(&Path, &Path, &Path) -> io::Result<()>, new: &Path, old: &Path) -> io::Result<()> {
    use crate::fsutil::{is_taken, remove_if_there, rename_new, temp_carrying, twice, StaysHidden};
    // Free, since the call would replace what has it, such as a file that was rescued earlier.
    let mut kept = temp_carrying(old);
    while is_taken(&kept) { kept = temp_carrying(old) }
    // A file that is left under the hidden name has to be said, or a later save could take it for none.
    let said = |e: io::Error| if is_taken(&kept) { io::Error::other(StaysHidden { file: old.into(), hidden: kept.clone() }) } else { e };
    if replace(new, old, &kept).is_err() {
        if is_taken(&kept) {
            // It stopped halfway. Something else may have the name by now, so nothing is replaced.
            rename_new(new, old).inspect_err(|_| { let _ = twice(|| rename_new(&kept, old)); }).map_err(&said)?;
        } else {
            // Some disks, such as those of cameras and networks, can't do this. A rename can still save the contents.
            std::fs::rename(new, old).inspect_err(|_| if !old.is_file() { let _ = rename_new(new, &kept); }).map_err(&said)?;
        }
    }
    if old.is_file() { let _ = twice(|| remove_if_there(&kept)); }
    Ok(())
}

/// Whether something is a folder that only this person can look into. On Windows the folder around it sees to that.
pub fn is_only_ours(m: &Metadata) -> bool {
    #[cfg(unix)]
    let closed = { use std::os::unix::fs::MetadataExt; m.mode() & 0o077 == 0 };
    #[cfg(not(unix))]
    let closed = true;
    m.is_dir() && is_ours(m) && closed
}
/// When anything about it last changed. Its date alone can be that of another file.
pub fn touched(m: &Metadata) -> Option<std::time::SystemTime> {
    #[cfg(unix)]
    let other = { use std::os::unix::fs::MetadataExt; std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(m.ctime().try_into().ok()?)) };
    #[cfg(not(unix))]
    let other = m.created().ok();
    Some(m.modified().ok()?.max(other?))
}
/// Whether it belongs to this person. Windows doesn't say so here.
pub fn is_ours(m: &Metadata) -> bool {
    #[cfg(unix)]
    // SAFETY: this only asks who we are.
    return { use std::os::unix::fs::MetadataExt; m.uid() == unsafe { libc::geteuid() } };
    #[cfg(not(unix))]
    return { let _ = m; true };
}

/// Puts `new` in the place of `at`, whose file then has the name `kept`. A second name first,
/// so that `at` always leads to one of the two, however this ends. Windows' own way of doing
/// this, ReplaceFileW, leaves nothing there if the program ends in the middle.
pub fn swap_and_keep(new: &Path, at: &Path, kept: &Path) -> io::Result<()> {
    // Disks without second names, such as a USB stick's, are a moment without the file.
    if std::fs::hard_link(at, kept).is_err() { std::fs::rename(at, kept)? }
    std::fs::rename(new, at).inspect_err(|_| { let _ = std::fs::rename(kept, at); })
}

/// Gives a file or folder a new name, and fails if anything already has it: a
/// link that leads nowhere too, and a file that appeared a moment ago.
/// `Unsupported` if this disk or system has no way to promise that.
#[cfg(target_os = "macos")]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> { rename_as(from, to, libc::RENAME_EXCL) }
#[cfg(target_os = "linux")]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> { rename_as(from, to, libc::RENAME_NOREPLACE) }

/// Swaps two folders or files in one step, so that both names always lead to something.
#[cfg(target_os = "macos")]
pub fn exchange(a: &Path, b: &Path) -> io::Result<()> { rename_as(a, b, libc::RENAME_SWAP) }
#[cfg(not(target_os = "macos"))]
pub fn exchange(_: &Path, _: &Path) -> io::Result<()> { Err(io::ErrorKind::Unsupported.into()) }

/// The system's own rename, told how. `Unsupported` if this disk or system can't do it that way.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rename_as(from: &Path, to: &Path, how: libc::c_uint) -> io::Result<()> {
    let (from, to) = (c_name(from)?, c_name(to)?);
    // SAFETY: both names are live, zero-ended strings.
    #[cfg(target_os = "macos")]
    let done = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), how) };
    // SAFETY: the same, and the names are taken as they are.
    #[cfg(target_os = "linux")]
    let done = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), how) };
    if done == 0 { return Ok(()) }
    let e = io::Error::last_os_error();
    let cannot = e.raw_os_error().is_some_and(|n| n == libc::EINVAL || n == libc::ENOTSUP || n == libc::ENOSYS);
    Err(if cannot { io::ErrorKind::Unsupported.into() } else { e })
}
/// The plain form of a path has a length limit; the one Rust gives for a folder doesn't.
#[cfg(windows)]
fn long(p: &Path) -> io::Result<windows::core::HSTRING> {
    use windows::core::HSTRING;
    let p = std::path::absolute(p)?;
    let folder = p.parent().and_then(|d| std::fs::canonicalize(d).ok());
    Ok(folder.zip(p.file_name()).map_or(HSTRING::from(p.as_path()), |(d, n)| HSTRING::from(d.join(n).as_path())))
}
#[cfg(windows)]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    let (from, to) = (long(from)?, long(to)?);
    // SAFETY: both names are live, zero-ended strings. No flags: it neither replaces nor copies.
    unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }.map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn rename_new(_: &Path, _: &Path) -> io::Result<()> { Err(io::ErrorKind::Unsupported.into()) }

/// Keeps other copies of BridgeCraft from replacing this file until the result is
/// dropped. `ResourceBusy` if one is doing so now; `None` where the disk can't tell.
#[cfg(unix)]
pub fn hold(file: &Path) -> io::Result<Option<File>> {
    let f = crate::files::open(file)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Err(io::ErrorKind::ResourceBusy.into()),
        Err(std::fs::TryLockError::Error(_)) => Ok(None),
    }
}
/// On Windows a lock would stop other apps from reading. Being the only one with
/// the file open for writing does the same for us and lets them read.
#[cfg(windows)]
pub fn hold(file: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ_AND_DELETE: u32 = 0x1 | 0x4;
    const IN_USE: i32 = 32;
    match OpenOptions::new().write(true).share_mode(SHARE_READ_AND_DELETE).open(file) {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.raw_os_error() == Some(IN_USE) => Err(io::ErrorKind::ResourceBusy.into()),
        Err(_) => Ok(None),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    /// Only the system gives the real mark, so Hidden stands in for it here.
    const HIDDEN: u32 = 0x2;
    fn hidden(a: u32) -> bool { a & HIDDEN != 0 }

    #[test]
    fn a_mark_is_seen_in_a_very_long_path_and_behind_links() {
        let d = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(d.path()).unwrap().join("a".repeat(120)).join("b".repeat(120));
        std::fs::create_dir_all(&folder).unwrap();
        // The form that people and other apps use.
        let folder = std::path::PathBuf::from(folder.to_str().unwrap().trim_start_matches(r"\\?\"));
        let (file, plain) = (folder.join("c.jpg"), folder.join("d.jpg"));
        OpenOptions::new().write(true).create_new(true).attributes(HIDDEN).open(&file).unwrap();
        std::fs::write(&plain, "").unwrap();
        assert_eq!((with_mark(&file, hidden), with_mark(&plain, hidden), with_mark(&folder.join("none"), hidden)), (Some(file.clone()), None, None));
        // Not every user may make links.
        let (one, two) = (d.path().join("one.jpg"), d.path().join("two.jpg"));
        if std::os::windows::fs::symlink_file(&file, &one).is_err() { return }
        std::os::windows::fs::symlink_file("one.jpg", &two).unwrap();
        assert!(with_mark(&two, hidden).is_some_and(|p| p.ends_with("c.jpg")));
    }

    #[test]
    fn windows_keeps_the_old_file_only_until_the_new_one_is_there() {
        use crate::fsutil::temp_beside;
        // A folder with a photo and the new file for it.
        let photo = || {
            let d = tempfile::tempdir().unwrap();
            let old = d.path().join("a.jpg");
            let new = temp_beside(&old);
            std::fs::write(&old, "old").unwrap();
            std::fs::write(&new, "new").unwrap();
            (d, new, old)
        };
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_else(|_| "nothing".into());
        let number = |d: &Path| std::fs::read_dir(d).unwrap().count();

        let (d, new, old) = photo();
        let kept = d.path().join("kept");
        replace_file(&new, &old, &kept).unwrap();
        assert_eq!((read(&kept), read(&old)), ("old".into(), "new".into()));

        // As a save does it, while another program reads the photo.
        let (d, new, old) = photo();
        let held = hold(&old).unwrap().expect("this disk can tell");
        let reader = File::open(&old).unwrap();
        swap(&new, &old).unwrap();
        drop((held, reader));
        assert_eq!((read(&old), number(d.path())), ("new".into(), 1));

        // As by a strict scanner, which lets nobody else have the new file.
        let (d, new, old) = photo();
        let scanner = OpenOptions::new().read(true).share_mode(0).open(&new).unwrap();
        assert!(swap(&new, &old).is_err());
        drop(scanner);
        assert_eq!((read(&old), read(&new), number(d.path())), ("old".into(), "new".into(), 2));

        // As by a program that lets others read the old photo, but not move or remove it.
        let (d, new, old) = photo();
        let program = OpenOptions::new().read(true).share_mode(1).open(&old).unwrap();
        assert!(swap(&new, &old).is_err());
        drop(program);
        assert_eq!((read(&old), read(&new), number(d.path())), ("old".into(), "new".into(), 2));
    }

    #[test]
    fn windows_says_where_a_file_is_that_cannot_go_back() {
        use crate::fsutil::{is_taken, temp_beside, StaysHidden};
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("a.jpg");
        let new = temp_beside(&old);
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        // The system's call stops halfway, and another program opens the old file under its hidden
        // name, so that nobody can move it.
        let mut program = None;
        let e = swap_by(|new, old, kept| {
            std::fs::rename(old, kept)?;
            program = Some(OpenOptions::new().read(true).share_mode(1).open(kept)?);
            std::fs::remove_file(new)?;
            Err(io::Error::other("it failed"))
        }, &new, &old).unwrap_err();
        let said = e.get_ref().and_then(|r| r.downcast_ref::<StaysHidden>()).unwrap_or_else(|| panic!("{e}")).clone();
        assert!(said.file == old && !is_taken(&old) && program.is_some());
        drop(program);
        rename_new(&said.hidden, &said.file).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod rename_tests {
    use super::*;

    /// fsutil has another way for such a disk, so it has to know.
    #[test]
    fn a_way_that_the_system_doesnt_know_is_unsupported() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, "a").unwrap();
        assert_eq!(rename_as(&a, &b, libc::c_uint::MAX).unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(rename_as(&b, &a, 0).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(a.exists());
    }
}

#[cfg(test)]
mod swap_tests {
    use super::*;
    use crate::fsutil::{carried, name_of, temp_beside, StaysHidden};
    use std::fs;

    /// Stands for the system's call, with the names `new`, `old` and `kept`.
    type StandIn = fn(&Path, &Path, &Path) -> io::Result<()>;
    fn failed() -> io::Result<()> { Err(io::Error::other("it failed")) }

    /// Swaps in a new folder and removes the new file after an error, as `save` does.
    /// Gives whether it worked and what is there then.
    fn after(replace: StandIn) -> (bool, Vec<(String, String)>) {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("a.jpg");
        let new = temp_beside(&old);
        fs::write(&old, "old").unwrap();
        fs::write(&new, "new").unwrap();
        let done = swap_by(replace, &new, &old).is_ok();
        if !done { let _ = fs::remove_file(&new); }
        let mut there: Vec<_> = fs::read_dir(d.path()).unwrap().map(|e| {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            let name = carried(&name).map(|n| format!("hidden {n}")).unwrap_or(name);
            (name, fs::read_to_string(e.path()).unwrap_or_else(|_| "a folder".into()))
        }).collect();
        there.sort();
        (done, there)
    }
    fn files(all: &[(&str, &str)]) -> Vec<(String, String)> { all.iter().map(|(n, c)| (n.to_string(), c.to_string())).collect() }

    #[test]
    fn a_swap_leaves_only_the_new_file() {
        let got = [
            ("done", after(|new, old, kept| { fs::rename(old, kept)?; fs::rename(new, old) })),
            ("refused", after(|_, _, _| failed())),
            ("halfway", after(|_, old, kept| { fs::rename(old, kept)?; failed() })),
        ];
        let wanted = (true, files(&[("a.jpg", "new")]));
        assert_eq!(got, [("done", wanted.clone()), ("refused", wanted.clone()), ("halfway", wanted)]);
    }

    #[test]
    fn the_old_copy_stays_until_something_has_the_name() {
        let got = after(|new, old, kept| { fs::rename(old, kept)?; fs::remove_file(new) });
        assert_eq!(got, (true, files(&[("hidden a.jpg", "old")])));
    }

    #[test]
    fn a_swap_that_fails_says_where_the_file_is() {
        // What is in the file that the error names, if it names one.
        let said = |replace: StandIn| {
            let d = tempfile::tempdir().unwrap();
            let old = d.path().join("a.jpg");
            let new = temp_beside(&old);
            fs::write(&old, "old").unwrap();
            fs::write(&new, "new").unwrap();
            let e = swap_by(replace, &new, &old).unwrap_err();
            let _ = fs::remove_file(&new);
            e.get_ref().and_then(|r| r.downcast_ref::<StaysHidden>()).map(|s| {
                let text = e.to_string();
                assert!(s.file == old && text.contains("and a.jpg is now called") && text.contains(&name_of(&s.hidden)), "{text}");
                fs::read_to_string(&s.hidden).unwrap()
            })
        };
        let got = [
            ("put back", said(|new, old, kept| { fs::rename(old, kept)?; fs::remove_file(new)?; failed() })),
            ("another program took the name", said(|_, old, kept| { fs::rename(old, kept)?; fs::write(old, "theirs")?; failed() })),
            ("nothing left", said(|_, old, _| { fs::remove_file(old)?; fs::create_dir(old)?; fs::write(old.join("inside"), "")?; failed() })),
        ];
        assert_eq!(got, [("put back", None), ("another program took the name", Some("old".into())), ("nothing left", Some("new".into()))]);
    }

    #[test]
    fn a_swap_that_fails_never_costs_the_last_copy() {
        let got = [
            ("the new one can't be moved", after(|new, old, kept| { fs::rename(old, kept)?; fs::remove_file(new)?; failed() })),
            ("another program took the name", after(|_, old, kept| { fs::rename(old, kept)?; fs::write(old, "theirs")?; failed() })),
            ("nothing left", after(|_, old, _| { fs::remove_file(old)?; fs::create_dir(old)?; fs::write(old.join("inside"), "")?; failed() })),
        ];
        assert_eq!(got, [
            ("the new one can't be moved", (false, files(&[("a.jpg", "old")]))),
            ("another program took the name", (false, files(&[("a.jpg", "theirs"), ("hidden a.jpg", "old")]))),
            ("nothing left", (false, files(&[("a.jpg", "a folder"), ("hidden a.jpg", "new")]))),
        ]);
    }
}
