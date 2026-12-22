//! Changing files so that a crash, or another process, never leaves one half
//! written (ADR 0008).
//!
//! Three rules run through everything here:
//!
//! 1. A file is replaced, never written in place. The new contents go to a
//!    temporary file in the same folder, which is then renamed over the old
//!    one. The operating system makes a rename atomic: a reader, or a run
//!    killed at any instant, sees the whole old file or the whole new one.
//! 2. A file that already holds what is wanted is left alone, so running a
//!    command twice writes nothing the second time.
//! 3. One Babylon install or uninstall runs at a time, by an advisory lock.
//!    "Advisory" means it only stops programs that ask for it: Claude Code
//!    does not, which is what [`update`]'s compare-and-replace is for.

use std::fs::{self, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

mod whole;

pub use whole::{NotWhole, when_whole};

/// How long a command waits for another Babylon command to release the lock
/// before it gives up. Uninstall and rollback hold it for well under a
/// second. An install holds it through the self-test of its candidate,
/// which runs the candidate a dozen times: about a second for a healthy
/// one, and up to a hook's timeout for each payload when the candidate
/// hangs. A wait this long therefore means the holder is slow or stuck,
/// not that anything is wrong with the one waiting.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// How long a command or hook waiting for a lock sleeps between two tries.
/// Nothing queues the ones that wait, so where others keep taking the lock
/// the chance to get it grows with the number of tries. A try is one system
/// call, and a hook that waits for another's change, which takes well under
/// a millisecond, should not wait much longer than that.
const LOCK_RETRY: Duration = Duration::from_millis(1);

/// How many times [`update`] starts again after finding the file changed
/// underneath it.
const ATTEMPTS: usize = 5;

/// How many symlinks [`follow_symlinks`] follows before calling it a loop.
const SYMLINK_LIMIT: usize = 40;

/// The lock on a folder, or on a lock file ([`Lock::wait_file`]): exclusive,
/// except where it was taken as shared.
/// It is held for as long as this value lives; the operating system drops
/// it when the process dies, so a killed run never leaves it stale.
pub struct Lock {
    /// The open folder or file. Closing it, which dropping this value does,
    /// releases the lock.
    _handle: fs::File,
}

/// Why [`Lock::wait`] came back without the lock.
pub enum Untaken {
    /// Another holder still had it when the wait ran out.
    Held,
    /// The folder or file could not be opened.
    Open(io::Error),
    /// The operating system refused the lock.
    Refused(io::Error),
}

impl Lock {
    /// Takes the lock on `folder` for an install, uninstall or rollback,
    /// waiting up to [`LOCK_WAIT`] for another holder to finish.
    pub fn take(folder: &Path) -> Result<Lock, String> {
        Lock::wait(folder, LOCK_WAIT).map_err(|untaken| match untaken {
            Untaken::Held => format!(
                "another process still holds the lock on {} after {} seconds, so nothing was \
                 changed; if it is another `babylon install`, `babylon uninstall` or \
                 `babylon rollback`, wait for it to finish or stop it if it is stuck, then run \
                 this command again",
                folder.display(),
                LOCK_WAIT.as_secs()
            ),
            other => describe_untaken(folder, other),
        })
    }

    /// Takes the lock on `folder` only if nobody holds it, without waiting:
    /// `Ok(None)` when another holder has it. For hooks, which must answer
    /// at once and can leave their write to a later hook.
    pub fn try_take(folder: &Path) -> Result<Option<Lock>, String> {
        match Lock::wait(folder, Duration::ZERO) {
            Ok(lock) => Ok(Some(lock)),
            Err(Untaken::Held) => Ok(None),
            Err(other) => Err(describe_untaken(folder, other)),
        }
    }

    /// Takes the lock on `folder`, trying again until `wait` has passed.
    /// The caller says what an [`Untaken`] means for its command. With a
    /// wait of zero the lock is tried once.
    pub fn wait(folder: &Path, wait: Duration) -> Result<Lock, Untaken> {
        let folder = fs::File::open(folder).map_err(Untaken::Open)?;
        Lock::hold(folder, wait, fs::File::try_lock)
    }

    /// As [`Lock::wait`], on the lock file at `path`, created empty when it
    /// is not there. Nothing may ever delete or replace a lock file: two
    /// holders could then each hold the lock on a file of their own.
    pub fn wait_file(path: &Path, wait: Duration) -> Result<Lock, Untaken> {
        Lock::hold(open_lock_file(path)?, wait, fs::File::try_lock)
    }

    /// As [`Lock::wait_file`], but shared: any number hold it at once, and
    /// nobody holds it exclusively meanwhile.
    pub fn wait_file_shared(path: &Path, wait: Duration) -> Result<Lock, Untaken> {
        Lock::hold(open_lock_file(path)?, wait, fs::File::try_lock_shared)
    }

    /// Takes the lock on the open `handle` with `try_lock`, trying again
    /// until `wait` has passed.
    fn hold(
        handle: fs::File,
        wait: Duration,
        try_lock: fn(&fs::File) -> Result<(), TryLockError>,
    ) -> Result<Lock, Untaken> {
        let started = Instant::now();
        loop {
            // It returns at once: with the lock, or with `WouldBlock` when
            // another handle holds it.
            match try_lock(&handle) {
                Ok(()) => return Ok(Lock { _handle: handle }),
                Err(TryLockError::WouldBlock) if started.elapsed() < wait => {
                    thread::sleep(LOCK_RETRY);
                }
                Err(TryLockError::WouldBlock) => return Err(Untaken::Held),
                Err(TryLockError::Error(error)) => return Err(Untaken::Refused(error)),
            }
        }
    }
}

/// Opens the lock file at `path`, created empty when it is not there.
fn open_lock_file(path: &Path) -> Result<fs::File, Untaken> {
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
        .map_err(Untaken::Open)
}

/// What went wrong, other than another holder, when `folder` was not
/// locked.
fn describe_untaken(folder: &Path, untaken: Untaken) -> String {
    match untaken {
        Untaken::Held => format!("another process holds the lock on {}", folder.display()),
        Untaken::Open(error) => format!("cannot open {} to lock it: {error}", folder.display()),
        Untaken::Refused(error) => format!("cannot lock {}: {error}", folder.display()),
    }
}

/// Creates `folder` and any missing folders above it. Only `folder` itself
/// gets `mode`; the ones above get the usual permissions.
pub fn create_folder(folder: &Path, mode: u32) -> Result<(), String> {
    let describe = |error: io::Error| format!("cannot create {}: {error}", folder.display());
    if folder.is_dir() {
        return Ok(());
    }
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent).map_err(describe)?;
    }
    match fs::DirBuilder::new().mode(mode).create(folder) {
        Ok(()) => Ok(()),
        // Another command created it in the meantime.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && folder.is_dir() => Ok(()),
        Err(error) => Err(describe(error)),
    }
}

/// Reads a whole file. `Ok(None)` when nothing is there. Anything that is
/// not a regular file is an error and is never opened: a named pipe would
/// wait for a writer for ever.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read(path)
            .map(Some)
            .map_err(|error| format!("cannot read {}: {error}", path.display())),
        Ok(_) => Err(format!("{} is not a regular file", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// FNV-1a, 64 bits: a short, well-known checksum. It tells one text from
/// another; it does not resist tampering.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Where `path` really is when it is a symlink, or a chain of them: the
/// path of the file at the end, which need not exist. A path that is not a
/// symlink comes back as it is. Writing beside the result, and renaming
/// over it, changes the file and leaves every link in place.
pub fn follow_symlinks(path: &Path) -> Result<PathBuf, String> {
    let mut current = path.to_path_buf();
    for _ in 0..SYMLINK_LIMIT {
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_symlink() => {
                let target = fs::read_link(&current)
                    .map_err(|error| format!("cannot read {}: {error}", current.display()))?;
                // A relative target is relative to the link's folder.
                // `join` keeps an absolute one as it is.
                current = current.parent().unwrap_or(Path::new("/")).join(target);
            }
            _ => return Ok(current),
        }
    }
    Err(format!(
        "{} leads through too many symlinks",
        path.display()
    ))
}

/// The temporary file written beside the file `name` by process `pid`.
fn temporary_name(name: &str, pid: u32) -> String {
    format!(".{name}.babylon-{pid}.tmp")
}

/// Deletes every temporary file a killed run left beside the file
/// `target`: a half-written one, or the file a check of its folder made
/// ([`check_folder_writable`]). The caller holds Babylon's lock, so no
/// live run owns one that it still needs.
///
/// Every function that may write `target` calls this first, even when it
/// then finds nothing to write. So does a caller outside this module that
/// may leave or remove the file without writing it: a leftover beside a
/// file that is never written again would otherwise stay for good. Best
/// effort: one that cannot be deleted is left. The error is for a path
/// with no usable file name.
pub fn clear_leftovers(target: &Path) -> Result<(), String> {
    let name = file_name(target)?;
    sweep(
        target.parent().unwrap_or(Path::new("/")),
        &format!(".{name}.babylon-"),
    );
    Ok(())
}

/// Deletes each file in `folder` named `prefix`, then a process ID, then
/// `.tmp`.
fn sweep(folder: &Path, prefix: &str) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let is_leftover = entry
            .file_name()
            .to_str()
            .and_then(|file| file.strip_prefix(prefix))
            .and_then(|file| file.strip_suffix(".tmp"))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()));
        if is_leftover {
            // A leftover temporary symlink is removed the same way.
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The file name of `path` as text, for naming its temporary file.
fn file_name(path: &Path) -> Result<String, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .ok_or_else(|| format!("{} has no usable file name", path.display()))
}

/// Asks the operating system to put a folder's list of entries on disk, so
/// a rename in it survives a power cut. Best effort.
fn sync_folder(folder: &Path) {
    if let Ok(handle) = fs::File::open(folder) {
        let _ = handle.sync_all();
    }
}

/// Whether a written file must survive a power cut.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// It is on disk when the write returns, which takes milliseconds.
    OnDisk,
    /// The operating system may still hold it in memory. A process killed
    /// at any instant loses nothing by that; only a power cut does.
    InMemory,
}

/// Writes `contents` to a new temporary file beside `target`, with exactly
/// the permission bits `mode`, and returns its path. With [`Keep::OnDisk`]
/// the contents are on disk when this returns.
fn write_temporary(
    target: &Path,
    contents: &[u8],
    mode: u32,
    keep: Keep,
) -> Result<PathBuf, String> {
    let name = file_name(target)?;
    let folder = target.parent().unwrap_or(Path::new("/"));
    let temporary = folder.join(temporary_name(&name, std::process::id()));
    let written = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            // Fails if the file exists, so nothing is ever written through
            // a file or symlink someone else put there.
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        // The mode given at creation is cut down by the process's umask;
        // setting it afterwards is exact.
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(contents)?;
        match keep {
            Keep::OnDisk => file.sync_all(),
            Keep::InMemory => Ok(()),
        }
    })();
    match written {
        Ok(()) => Ok(temporary),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(format!("cannot write {}: {error}", temporary.display()))
        }
    }
}

/// Makes the file at `path` hold `contents` with the permission bits
/// `mode`, atomically. Returns whether anything was written: a file that
/// already holds exactly that is left untouched.
pub fn put(path: &Path, contents: &[u8], mode: u32) -> Result<bool, String> {
    clear_leftovers(path)?;
    if let Ok(metadata) = fs::symlink_metadata(path)
        && metadata.is_file()
        && metadata.permissions().mode() & 0o7777 == mode
        && fs::read(path).is_ok_and(|existing| existing == contents)
    {
        return Ok(false);
    }
    Prepared::write(path, contents, mode, Keep::OnDisk)?.commit()?;
    sync_folder(path.parent().unwrap_or(Path::new("/")));
    Ok(true)
}

/// A file's next contents, whole in a temporary file beside it, and not in
/// its place yet. Dropping it leaves the file as it was.
pub struct Prepared {
    temporary: PathBuf,
    target: PathBuf,
}

impl Prepared {
    /// Prepares `contents`, with the permission bits `mode`, for the file at
    /// `path`, without waiting for the disk. A process killed at any instant
    /// still leaves the whole old file or the whole new one. After a power
    /// cut the file may be the old one, empty or damaged, so this is only for
    /// a file whose reader discards one it cannot trust, and that nothing
    /// needs once the machine has restarted.
    pub fn in_memory(path: &Path, contents: &[u8], mode: u32) -> Result<Prepared, String> {
        clear_leftovers(path)?;
        Prepared::write(path, contents, mode, Keep::InMemory)
    }

    fn write(path: &Path, contents: &[u8], mode: u32, keep: Keep) -> Result<Prepared, String> {
        Ok(Prepared {
            temporary: write_temporary(path, contents, mode, keep)?,
            target: path.to_path_buf(),
        })
    }

    /// Puts the contents in the file's place, in one step.
    pub fn commit(self) -> Result<(), String> {
        // After the rename there is no temporary file left for the drop.
        fs::rename(&self.temporary, &self.target)
            .map_err(|error| format!("cannot write {}: {error}", self.target.display()))
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temporary);
    }
}

/// Replaces the file `target`, which must still hold `expected`, with
/// `contents`, keeping its permission bits. Compare, then replace: the
/// file is read again just before the rename, and `Ok(false)` comes back,
/// with nothing written, when another program changed it meanwhile. The
/// caller plans again from the new contents.
///
/// `target` must have its symlinks followed already, and the caller must
/// hold Babylon's lock on its folder.
pub fn replace(target: &Path, expected: &[u8], contents: &[u8]) -> Result<bool, String> {
    clear_leftovers(target)?;
    let mode = fs::metadata(target)
        .map_err(|error| format!("cannot read {}: {error}", target.display()))?
        .permissions()
        .mode()
        & 0o7777;
    let temporary = write_temporary(target, contents, mode, Keep::OnDisk)?;
    swap_in(&temporary, target, || {
        Ok(read(target)?.as_deref() == Some(expected))
    })
}

/// Renames `temporary` over `target` if `still` says `target` is still the
/// file the new contents were made from, and puts the rename on disk.
/// Otherwise, or on any failure, deletes `temporary`. Returns whether the
/// rename was made.
fn swap_in(
    temporary: &Path,
    target: &Path,
    still: impl FnOnce() -> Result<bool, String>,
) -> Result<bool, String> {
    let swapped = still().and_then(|still| {
        if !still {
            return Ok(false);
        }
        fs::rename(temporary, target)
            .map(|()| true)
            .map_err(|error| format!("cannot write {}: {error}", target.display()))
    });
    if matches!(swapped, Ok(true)) {
        sync_folder(target.parent().unwrap_or(Path::new("/")));
    } else {
        let _ = fs::remove_file(temporary);
    }
    swapped
}

/// Makes `link` a symlink to `target`, atomically: a new symlink is made
/// beside it and renamed over it, so `link` is never missing in between.
/// Returns whether anything was written.
pub fn point_symlink(link: &Path, target: &Path) -> Result<bool, String> {
    let name = file_name(link)?;
    let folder = link.parent().unwrap_or(Path::new("/"));
    clear_leftovers(link)?;
    if fs::read_link(link).is_ok_and(|existing| existing == target) {
        return Ok(false);
    }
    let temporary = folder.join(temporary_name(&name, std::process::id()));
    let swapped =
        std::os::unix::fs::symlink(target, &temporary).and_then(|()| fs::rename(&temporary, link));
    if let Err(error) = swapped {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "cannot point {} at {}: {error}",
            link.display(),
            target.display()
        ));
    }
    sync_folder(folder);
    Ok(true)
}

/// The permission bits of the file at `path`, refusing one that cannot
/// be written to. `None` when there is no file there.
///
/// A read-only file is refused by its permission bits: renaming a new
/// file over it would work, and would quietly undo a protection someone
/// set on purpose. The bits do not say everything, though. A file that is
/// locked, owned by someone else, denied by an access list or on a
/// read-only volume has the owner's write bit and still cannot be
/// replaced. So the file is also opened for writing, which is the
/// operating system's own answer, and closed again with nothing written.
///
/// A file that is gone is not a file that cannot be written: a write
/// makes a new one, and whether that works is the folder's to say
/// ([`check_folder_writable`]). The caller often saw the file a moment
/// ago, and runs without Babylon's lock, so a `babylon uninstall` or
/// another program may remove the file before this function looks, or
/// between its own two looks. Both give `None`, never an error.
pub fn check_writable(path: &Path) -> Result<Option<u32>, String> {
    let gone = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let mode = match fs::metadata(path) {
        Ok(metadata) => metadata.permissions().mode() & 0o7777,
        Err(error) if gone(&error) => return Ok(None),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    // 0o200 is the owner's write bit.
    if mode & 0o200 == 0 {
        return Err(format!(
            "{} is read-only, so it was not changed",
            path.display()
        ));
    }
    match fs::OpenOptions::new().write(true).open(path) {
        Ok(_) => Ok(Some(mode)),
        Err(error) if gone(&error) => Ok(None),
        Err(error) => Err(format!(
            "{} cannot be written to ({error}), so it was not changed",
            path.display()
        )),
    }
}

/// Checks that the file `target` can be written in its folder, by doing
/// what every change in this module starts with: making a new file beside
/// it. That file is removed again at once, so nothing is left but the
/// folder's modification time.
///
/// It is the folder that must take the write, also when the file itself
/// is there and writable, because a change is a new file renamed into
/// place. Permission bits cannot answer this: a folder that is locked,
/// owned by someone else, denied by an access list or on a read-only
/// volume has the owner's write bit and takes no file. Only trying does.
///
/// The file made is the temporary file a write of `target` by this
/// process would make. Should the process be killed between making and
/// removing it, it is cleared away as a leftover ([`clear_leftovers`]) by
/// the next run that may write `target`, whether or not it does.
pub fn check_folder_writable(target: &Path) -> Result<(), String> {
    let folder = target.parent().unwrap_or(Path::new("/"));
    match fs::metadata(folder) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!("{} is not a folder", folder.display()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(format!(
                "there is no folder {} to write it in",
                folder.display()
            ));
        }
        Err(error) => return Err(format!("cannot read {}: {error}", folder.display())),
    }
    let probe = folder.join(temporary_name(&file_name(target)?, std::process::id()));
    // One left by a killed process that had this process's ID.
    let _ = fs::remove_file(&probe);
    let tried = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&probe)
        .and_then(|_| match fs::remove_file(&probe) {
            // This check runs without Babylon's lock. Another Babylon
            // that holds it clears away temporary files it takes for
            // leftovers, and may have taken this one: gone is gone.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        });
    tried.map_err(|error| {
        format!(
            "nothing can be written in the folder {}: {error}",
            folder.display()
        )
    })
}

/// What [`update`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Updated {
    /// The file already held what the edit wants. Nothing was written.
    Unchanged,
    /// The file was replaced.
    Rewritten,
}

/// Edits the text file at `path`, which another program may rewrite at any
/// moment, without losing that program's change.
///
/// `edit` is given the file's bytes (`None` when there is no file) and
/// returns the text it should hold, or `None` to leave it as it is. It is
/// `edit` that decides whether the bytes are a file worth editing at all;
/// when it returns an error, nothing is written, not even the backup. Then:
///
/// 1. the new text is written to a temporary file beside the real file,
///    with the real file's permission bits;
/// 2. what was read is copied to `backup`, so the file as it was before
///    this change can always be recovered;
/// 3. the file is read again. If it no longer holds what was read at the
///    start, or `path` is a symlink that now leads to another file,
///    another program changed it meanwhile: everything starts over from
///    the new contents, up to [`ATTEMPTS`] times;
/// 4. otherwise the temporary file is renamed over it.
///
/// A change that lands in the instant between steps 3 and 4 is the one
/// case left unseen; nothing short of the other program's cooperation
/// closes it. When `path` is a symlink the file it leads to is replaced
/// and the link stays.
///
/// The caller must hold Babylon's lock.
pub fn update(
    path: &Path,
    backup: &Path,
    edit: impl FnMut(Option<&[u8]>) -> Result<Option<String>, String>,
) -> Result<Updated, String> {
    update_with(path, backup, edit, |_| {})
}

/// [`update`], with `between` called in each attempt just before the file
/// is read again. Tests use it to play the other program.
fn update_with(
    path: &Path,
    backup: &Path,
    mut edit: impl FnMut(Option<&[u8]>) -> Result<Option<String>, String>,
    mut between: impl FnMut(usize),
) -> Result<Updated, String> {
    for attempt in 0..ATTEMPTS {
        let target = follow_symlinks(path)?;
        clear_leftovers(&target)?;
        let seen = read(&target)?;
        let Some(new) = edit(seen.as_deref())? else {
            return Ok(Updated::Unchanged);
        };
        if Some(new.as_bytes()) == seen.as_deref() {
            return Ok(Updated::Unchanged);
        }
        let mode = match &seen {
            Some(_) => match check_writable(&target)? {
                Some(mode) => mode,
                // Deleted since it was read: a change by another program,
                // like the ones looked for below. Plan again.
                None => continue,
            },
            // A new settings file may come to hold secrets: private.
            None => 0o600,
        };
        let temporary = write_temporary(&target, new.as_bytes(), mode, Keep::OnDisk)?;
        let swapped = swap_in(&temporary, &target, || {
            if let Some(bytes) = &seen {
                put(backup, bytes, 0o600)?;
            }
            between(attempt);
            // Compare, then replace: as late as possible, so the window in
            // which another program's write could go unseen is as short as
            // it can be. The path is followed again first: a symlink that
            // was pointed at another file meanwhile is a change too, and
            // the file it led to before is no longer the one to replace.
            Ok(follow_symlinks(path)? == target && read(&target)? == seen)
        })?;
        if swapped {
            return Ok(Updated::Rewritten);
        }
    }
    Err(format!(
        "{} kept changing while Babylon was editing it, so it was not changed; \
         run the command again",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Temp;

    /// What was read, as text.
    fn text(bytes: Option<&[u8]>) -> Option<String> {
        bytes.map(|bytes| String::from_utf8(bytes.to_vec()).expect("UTF-8"))
    }

    /// The edit these tests make: put `+ours` after whatever is there.
    fn append_ours(bytes: Option<&[u8]>) -> Result<Option<String>, String> {
        Ok(Some(format!("{}+ours", text(bytes).unwrap_or_default())))
    }

    /// The other program (Claude Code) rewrites the file after Babylon read
    /// it and before Babylon renames its own version over it. Babylon must
    /// notice, start again from the other program's text and keep both
    /// changes.
    #[test]
    fn a_change_made_between_the_read_and_the_rename_is_kept_and_the_edit_is_made_again() {
        let temp = Temp::new();
        let file = temp.join("settings.json");
        let backup = temp.join("backup");
        fs::write(&file, "original").expect("write");
        let mut edits = Vec::new();

        let result = update_with(
            &file,
            &backup,
            |bytes| {
                edits.push(text(bytes));
                append_ours(bytes)
            },
            |attempt| {
                if attempt == 0 {
                    fs::write(&file, "theirs").expect("the other program writes");
                }
            },
        );

        assert_eq!(result, Ok(Updated::Rewritten));
        assert_eq!(fs::read_to_string(&file).expect("read"), "theirs+ours");
        assert_eq!(
            edits,
            [Some("original".to_string()), Some("theirs".to_string())]
        );
        // The backup is what the file held just before Babylon replaced it.
        assert_eq!(fs::read_to_string(&backup).expect("read"), "theirs");
        assert_eq!(temp.names(""), ["backup", "settings.json"]);
    }

    /// The other program deleting the file, or creating it, is a change too.
    #[test]
    fn a_file_deleted_or_created_between_the_read_and_the_rename_is_noticed() {
        let temp = Temp::new();
        let file = temp.join("settings.json");
        let backup = temp.join("backup");

        let result = update_with(&file, &backup, append_ours, |attempt| {
            if attempt == 0 {
                fs::write(&file, "theirs").expect("the other program creates it");
            }
        });
        assert_eq!(result, Ok(Updated::Rewritten));
        assert_eq!(fs::read_to_string(&file).expect("read"), "theirs+ours");

        let result = update_with(&file, &backup, append_ours, |attempt| {
            if attempt == 0 {
                fs::remove_file(&file).expect("the other program deletes it");
            }
        });
        assert_eq!(result, Ok(Updated::Rewritten));
        assert_eq!(fs::read_to_string(&file).expect("read"), "+ours");
    }

    /// The settings file is a symlink, and while Babylon is editing the file
    /// it leads to, someone points it at another file. What Babylon planned
    /// was made from a file nobody reads any more, so it starts again from
    /// the file the link names now and leaves the old one as it was.
    #[test]
    fn a_symlink_pointed_at_another_file_between_the_read_and_the_rename_is_followed_again() {
        let temp = Temp::new();
        let link = temp.join("settings.json");
        let old = temp.join("old.json");
        let new = temp.join("new.json");
        let backup = temp.join("backup");
        fs::write(&old, "old").expect("write");
        fs::write(&new, "new").expect("write");
        std::os::unix::fs::symlink("old.json", &link).expect("make the symlink");

        let result = update_with(&link, &backup, append_ours, |attempt| {
            if attempt == 0 {
                fs::remove_file(&link).expect("remove the symlink");
                std::os::unix::fs::symlink("new.json", &link).expect("point it elsewhere");
            }
        });

        assert_eq!(result, Ok(Updated::Rewritten));
        assert_eq!(fs::read_to_string(&new).expect("read"), "new+ours");
        assert_eq!(fs::read_to_string(&old).expect("read"), "old");
        assert_eq!(
            fs::read_link(&link).expect("still a symlink"),
            Path::new("new.json")
        );
        assert_eq!(fs::read_to_string(&backup).expect("read"), "new");
        assert_eq!(
            temp.names(""),
            ["backup", "new.json", "old.json", "settings.json"]
        );
    }

    /// A program that rewrites the file during every attempt wins: Babylon
    /// gives up, leaves that program's last text alone and leaves no
    /// temporary file.
    #[test]
    fn a_file_that_changes_during_every_attempt_is_left_as_the_other_program_wrote_it() {
        let temp = Temp::new();
        let file = temp.join("settings.json");
        let backup = temp.join("backup");
        fs::write(&file, "original").expect("write");
        let mut attempts = 0;

        let result = update_with(&file, &backup, append_ours, |attempt| {
            attempts += 1;
            fs::write(&file, format!("theirs {attempt}")).expect("the other program writes");
        });

        assert_eq!(
            result,
            Err(format!(
                "{} kept changing while Babylon was editing it, so it was not changed; \
                 run the command again",
                file.display()
            ))
        );
        assert_eq!(attempts, 5);
        assert_eq!(fs::read_to_string(&file).expect("read"), "theirs 4");
        assert_eq!(temp.names(""), ["backup", "settings.json"]);
    }

    /// A file that is not there is not a file that cannot be written to:
    /// a write makes a new one. Only a file that is there can be refused.
    #[test]
    fn a_file_that_is_gone_is_not_refused_as_one_that_cannot_be_written() {
        let temp = Temp::new();
        let file = temp.join("install.toml");

        assert_eq!(check_writable(&file), Ok(None));

        fs::write(&file, "").expect("write");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).expect("set permissions");
        assert_eq!(check_writable(&file), Ok(Some(0o640)));

        fs::set_permissions(&file, fs::Permissions::from_mode(0o440)).expect("set permissions");
        assert_eq!(
            check_writable(&file),
            Err(format!(
                "{} is read-only, so it was not changed",
                file.display()
            ))
        );
    }

    /// The other program deletes the file after Babylon read it and before
    /// Babylon asks whether it can be written to. That is a change like any
    /// other, not a file that cannot be written: the edit is planned again,
    /// from no file.
    #[test]
    fn a_file_deleted_between_the_read_and_the_writability_check_is_planned_again() {
        let temp = Temp::new();
        let file = temp.join("settings.json");
        let backup = temp.join("backup");
        fs::write(&file, "original").expect("write");
        let mut edits = Vec::new();

        let result = update(&file, &backup, |bytes| {
            edits.push(text(bytes));
            if bytes.is_some() {
                fs::remove_file(&file).expect("the other program deletes it");
            }
            append_ours(bytes)
        });

        assert_eq!(result, Ok(Updated::Rewritten));
        assert_eq!(fs::read_to_string(&file).expect("read"), "+ours");
        assert_eq!(edits, [Some("original".to_string()), None]);
        // Nothing was replaced, so there is nothing to keep a copy of.
        assert_eq!(temp.names(""), ["settings.json"]);
    }

    /// An edit that fails, or that asks for no change, writes nothing: no
    /// temporary file, no backup.
    #[test]
    fn an_edit_that_fails_or_changes_nothing_writes_nothing() {
        let temp = Temp::new();
        let file = temp.join("settings.json");
        let backup = temp.join("backup");
        fs::write(&file, "original").expect("write");

        let failed = update(&file, &backup, |_| Err("no".to_string()));
        let declined = update(&file, &backup, |_| Ok(None));
        let same = update(&file, &backup, |bytes| Ok(text(bytes)));

        assert_eq!(failed, Err("no".to_string()));
        assert_eq!(declined, Ok(Updated::Unchanged));
        assert_eq!(same, Ok(Updated::Unchanged));
        assert_eq!(temp.names(""), ["settings.json"]);
    }
}
