//! The only place that touches the disk. It can read documents and create new files;
//! it cannot change or replace one that exists.
use geul_core::{Code, Error, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const MAX_FILE: u64 = 200 << 20;

/// Which folders a caller may use; `None` = everywhere this account can.
#[derive(Clone, Debug, Default)]
pub struct Fence(pub Option<Vec<PathBuf>>);

impl Fence {
    pub fn allow(&self, real: &Path) -> Result<()> {
        match &self.0 {
            Some(roots) if !roots.iter().any(|r| real.starts_with(r)) => {
                let list: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
                Err(Error::new(Code::Unsupported, "허락한 폴더 밖의 파일입니다").with(list))
            }
            _ => Ok(()),
        }
    }

    /// For a path that may not be there: the nearest folder above it that is. Asked before
    /// anything else, so that outside the allowed folders not even what exists gets out.
    pub fn above(&self, path: &Path) -> Result<()> {
        let real = |a: &Path| fs::canonicalize(if a.as_os_str().is_empty() { Path::new(".") } else { a }).ok();
        path.ancestors().skip(1).find_map(real).map_or(Ok(()), |near| self.allow(&near))
    }
}

pub fn read(path: &Path, fence: &Fence) -> Result<Vec<u8>> {
    let missing = |e: std::io::Error| Error::new(Code::NotFound, format!("파일을 열지 못했습니다: {} ({e})", path.display()));
    let real = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(e) => {
            fence.above(path)?;
            return Err(missing(e));
        }
    };
    fence.allow(&real)?;
    let meta = fs::metadata(&real).map_err(missing)?;
    if !meta.is_file() {
        return Err(Error::new(Code::BadParams, format!("파일이 아닙니다: {}", path.display())));
    }
    if meta.len() > MAX_FILE {
        return Err(Error::new(Code::TooLarge, "200MB가 넘는 파일은 다루지 않습니다"));
    }
    fs::read(&real).map_err(missing)
}

/// A small file of our own next to a document. `None` when there is none. A link, a pipe or a
/// device in its place is never followed or opened.
pub fn read_beside(path: &Path, fence: &Fence) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Ok(m) if m.is_file() && m.len() <= 32 << 20 => read(path, fence).map(Some),
        _ => Err(Error::new(Code::Unsupported, format!("읽을 수 없는 기록 파일입니다: {}", path.display()))),
    }
}

/// Who may read a new file.
#[derive(Clone, Copy)]
pub enum Readers<'a> {
    /// As many as may read this file, never more.
    SameAs(&'a Path),
    OnlyMe,
}

/// Set while a file is being put in place: from here on the deadline waits.
pub static SAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Save under a name that nobody uses yet. The bytes are complete on disk before the name
/// appears, and an existing file (also the original, a link to it, or one that appears
/// meanwhile) is never replaced.
pub fn save_new(target: &Path, bytes: &[u8], fence: &Fence, readers: Readers) -> Result<PathBuf> {
    let taken = || Error::new(Code::Conflict, format!("이미 있는 파일입니다. 다른 이름을 주세요: {}", target.display()));
    let failed = |e: std::io::Error| Error::new(Code::Failed, format!("저장하지 못했습니다: {} ({e})", target.display()));
    let name = target.file_name().ok_or_else(|| Error::new(Code::BadParams, "저장할 이름이 없습니다"))?;
    let folder = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fence.above(target)?;
    let folder = fs::canonicalize(folder)
        .map_err(|e| Error::new(Code::NotFound, format!("저장할 폴더가 없습니다: {} ({e})", folder.display())))?;
    fence.allow(&folder)?;
    let target = folder.join(name);
    if fs::symlink_metadata(&target).is_ok() {
        return Err(taken());
    }
    SAVING.store(true, Ordering::SeqCst);
    sweep(&folder);
    let (temp, mut file) = temp_file(&folder).map_err(failed)?;
    let written = file.write_all(bytes).and_then(|()| set_readers(&file, readers)).and_then(|()| file.sync_all());
    drop(file);
    let placed = written.and_then(|()| put_in_place(&temp, &target, bytes, readers));
    let _ = fs::remove_file(&temp); // already gone after a rename
    match placed {
        Ok(()) => {
            if let Ok(d) = File::open(&folder) {
                let _ = d.sync_all();
            }
            Ok(target)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(taken()),
        Err(e) => Err(failed(e)),
    }
}

/// Give the finished file its name, failing if the name is taken.
fn put_in_place(temp: &Path, target: &Path, bytes: &[u8], readers: Readers) -> std::io::Result<()> {
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        match renameat_with(CWD, temp, CWD, target, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            Err(rustix::io::Errno::EXIST) => return Err(ErrorKind::AlreadyExists.into()),
            Err(_) => {} // this disk cannot do it
        }
    }
    match fs::hard_link(temp, target) {
        // No hard links either (some network drives): create the name itself.
        Err(e) if e.kind() != ErrorKind::AlreadyExists => create_directly(target, bytes, readers),
        other => other,
    }
}

fn private() -> OpenOptions {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

fn set_readers(file: &File, readers: Readers) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Readers::SameAs(original) = readers {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(original)?.permissions().mode() & 0o666 | 0o600;
        match file.set_permissions(fs::Permissions::from_mode(mode)) {
            // Disks without permissions (exFAT) say no; there the file is as open as all others.
            Err(e) if !matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::PermissionDenied) => return Err(e),
            _ => {}
        }
    }
    let _ = (file, readers);
    Ok(())
}

fn create_directly(target: &Path, bytes: &[u8], readers: Readers) -> std::io::Result<()> {
    let mut f = private().open(target)?;
    let done = f.write_all(bytes).and_then(|()| set_readers(&f, readers)).and_then(|()| f.sync_all());
    drop(f);
    if done.is_err() {
        let _ = fs::remove_file(target); // ours: create_new made it
    }
    done
}

const TEMP: (&str, &str) = (".geul-", ".tmp");

fn temp_file(folder: &Path) -> std::io::Result<(PathBuf, File)> {
    static N: AtomicU32 = AtomicU32::new(0);
    loop {
        let p = folder.join(format!("{}{}-{}{}", TEMP.0, std::process::id(), N.fetch_add(1, Ordering::Relaxed), TEMP.1));
        match private().open(&p) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            other => return other.map(|f| (p, f)),
        }
    }
}

/// A save that was cut off (power, kill) leaves its temporary file behind, with filled-in words
/// in it. Remove our own such files once they are an hour old.
fn sweep(folder: &Path) {
    let Ok(all) = fs::read_dir(folder) else { return };
    for f in all.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let numbers = name.strip_prefix(TEMP.0).and_then(|n| n.strip_suffix(TEMP.1));
        let ours = numbers.is_some_and(|n| n.split('-').count() == 2 && n.split('-').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())));
        let old = || f.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|t| t.as_secs() > 3600);
        if ours && old() {
            let _ = fs::remove_file(f.path());
        }
    }
}

/// `신청서.hwpx` → `신청서-채움.hwpx`, or `-채움2` … if taken.
pub fn free_name(original: &Path, tag: &str, ext: &str) -> PathBuf {
    let stem = original.file_stem().map_or("문서".into(), |s| s.to_string_lossy().into_owned());
    (1..)
        .map(|n| original.with_file_name(if n == 1 { format!("{stem}-{tag}.{ext}") } else { format!("{stem}-{tag}{n}.{ext}") }))
        .find(|p| [p.clone(), crate::registry::record_path(p)].iter().all(|p| fs::symlink_metadata(p).is_err()))
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("geul-files-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn never_replaces_the_original_or_a_link_to_it() {
        let d = folder("original");
        let a = d.join("a.hwpx");
        fs::write(&a, b"original").unwrap();
        fs::hard_link(&a, d.join("hard.hwpx")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&a, d.join("soft.hwpx")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.join("nowhere"), d.join("dangling.hwpx")).unwrap();
        for n in ["a.hwpx", "hard.hwpx", "soft.hwpx", "dangling.hwpx", "./a.hwpx"] {
            assert_eq!(save_new(&d.join(n), b"new", &Fence::default(), Readers::OnlyMe).unwrap_err().code, Code::Conflict, "{n}");
        }
        assert_eq!(fs::read(&a).unwrap(), b"original");
        assert_eq!(names(&d), ["a.hwpx", "dangling.hwpx", "hard.hwpx", "soft.hwpx"]);
    }

    #[test]
    fn one_winner_when_many_save_the_same_name() {
        let d = folder("race");
        let t = d.join("out.hwpx");
        let wins: Vec<Vec<u8>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..16u8)
                .map(|i| {
                    let t = &t;
                    s.spawn(move || save_new(t, &vec![i; 50_000], &Fence::default(), Readers::OnlyMe).ok().map(|_| vec![i; 50_000]))
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(wins.len(), 1);
        assert_eq!(fs::read(&t).unwrap(), wins[0]);
        assert_eq!(names(&d), ["out.hwpx"]);
    }

    #[test]
    fn fence_holds_for_links_and_dots() {
        let d = folder("fence");
        fs::create_dir_all(d.join("in")).unwrap();
        fs::write(d.join("secret.hwpx"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.join("secret.hwpx"), d.join("in/link.hwpx")).unwrap();
        let fence = Fence(Some(vec![fs::canonicalize(d.join("in")).unwrap()]));
        assert!(read(&d.join("in/link.hwpx"), &fence).is_err());
        assert!(read(&d.join("in/../secret.hwpx"), &fence).is_err());
        assert!(save_new(&d.join("in/../new.hwpx"), b"x", &fence, Readers::OnlyMe).is_err());
        assert!(save_new(&d.join("in/new.hwpx"), b"x", &fence, Readers::OnlyMe).is_ok());
        // What is there and what is not look the same from outside.
        for name in ["secret.hwpx", "none.hwpx", "none/none.hwpx", "in/../none/x.hwpx"] {
            assert_eq!(read(&d.join(name), &fence).unwrap_err().code, Code::Unsupported, "{name}");
            assert_eq!(save_new(&d.join(name), b"x", &fence, Readers::OnlyMe).unwrap_err().code, Code::Unsupported, "{name}");
        }
        assert_eq!(read(&d.join("in/none.hwpx"), &fence).unwrap_err().code, Code::NotFound);
    }

    #[test]
    #[cfg(unix)]
    fn a_private_original_gives_a_private_copy() {
        use std::os::unix::fs::PermissionsExt;
        let d = folder("readers");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        for (given, want) in [(0o600, 0o600), (0o644, 0o644), (0o444, 0o644), (0o755, 0o644), (0o640, 0o640)] {
            let (a, b) = (d.join(format!("a{given:o}")), d.join(format!("b{given:o}")));
            fs::write(&a, b"x").unwrap();
            fs::set_permissions(&a, fs::Permissions::from_mode(given)).unwrap();
            save_new(&b, b"y", &Fence::default(), Readers::SameAs(&a)).unwrap();
            assert_eq!(mode(&b), want, "{given:o}");
        }
        save_new(&d.join("mine"), b"y", &Fence::default(), Readers::OnlyMe).unwrap();
        assert_eq!(mode(&d.join("mine")), 0o600);
    }

    #[test]
    fn old_leftovers_go_and_nothing_else() {
        let d = folder("sweep");
        for n in [".geul-12-0.tmp", ".geul-13-0.tmp", ".geul-x-0.tmp", ".geul-1.tmp", "a.tmp"] {
            fs::write(d.join(n), b"x").unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        for n in [".geul-12-0.tmp", ".geul-x-0.tmp", ".geul-1.tmp", "a.tmp"] {
            File::options().write(true).open(d.join(n)).unwrap().set_modified(old).unwrap();
        }
        save_new(&d.join("out"), b"y", &Fence::default(), Readers::OnlyMe).unwrap();
        assert_eq!(names(&d), [".geul-1.tmp", ".geul-13-0.tmp", ".geul-x-0.tmp", "a.tmp", "out"]);
    }

    #[test]
    fn nothing_left_behind_when_the_folder_is_read_only() {
        let d = folder("readonly");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
            assert_eq!(save_new(&d.join("x.hwpx"), b"x", &Fence::default(), Readers::OnlyMe).unwrap_err().code, Code::Failed);
            fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(names(&d).is_empty());
    }
}

/// The engine talks to itself on stderr, where refusals are read as JSON: silent while this lives.
pub struct Quiet {
    #[cfg(unix)]
    real: Option<std::os::fd::OwnedFd>,
}

impl Quiet {
    #[cfg(unix)]
    pub fn new() -> Quiet {
        let real = rustix::io::dup(std::io::stderr()).ok();
        if real.is_some()
            && let Ok(null) = OpenOptions::new().write(true).open("/dev/null")
        {
            let _ = rustix::stdio::dup2_stderr(&null);
        }
        Quiet { real }
    }
    #[cfg(not(unix))]
    pub fn new() -> Quiet {
        Quiet {}
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(fd) = &self.real {
            let _ = rustix::stdio::dup2_stderr(fd);
        }
    }
}
