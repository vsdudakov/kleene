//! The sandbox on Windows. A command runs with a token made from the person's own: it reads what they can read, and
//! writes only where the permissions name one of the token's restricting identities ("write-restricted"). Each folder
//! it may write to has such an identity, of no account, which kleene adds to the folder's permissions.
//!
//! What such a token does not hold is deleting: Windows asks the restricting identities about writing alone, and to
//! delete a file, to rename it or to change its permissions is another right. What would hold it costs more than it
//! gives: a token restricted in reading too cannot read the person's own files, and a low level of integrity must be
//! set on the project's files, whose programs would then run with it for the person as well. So it is said
//! ([`super::limits`]).
//!
//! `Command` cannot start a program with another token, so kleene starts itself between, as `bwrap` stands between on
//! Linux ([`enter`]): it makes the token, and holds the command in a job that ends when it does.

use super::Sandbox;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString, c_void};
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{
    GENERIC_ALL, HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation, WAIT_FAILED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE,
    SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_FLAGS, ACL, CreateRestrictedToken, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE,
    EqualSid, GetAce, GetTokenInformation, LUA_TOKEN, PSID, SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE, TOKEN_GROUPS,
    TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenDefaultDacl, TokenGroups, WRITE_RESTRICTED,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, SE_GROUP_LOGON_ID};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcess,
    OpenProcessToken, PROCESS_INFORMATION, PROCESS_SYNCHRONIZE, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW,
    TerminateProcess, WaitForMultipleObjects,
};

/// The first argument of kleene started as the one between.
const BETWEEN: &str = "__sandbox";
/// Every user of the computer.
const EVERYONE: &str = "S-1-1-0";

/// Whether this program called [`enter`]: one that did not would run its own work again instead of the command.
static ENTERS: AtomicBool = AtomicBool::new(false);

/// Runs the command and ends with its exit code, when this program was started as the one between.
pub fn enter() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|first| first == BETWEEN) {
        let code = run(args).unwrap_or_else(|e| {
            eprintln!("The sandbox could not run the command: {e}");
            126
        });
        std::process::exit(code.cast_signed());
    }
    ENTERS.store(true, Ordering::Relaxed);
}

/// Whether commands are isolated here: one is run, and must not be able to make a file or change one.
pub fn works() -> std::result::Result<(), String> {
    if !ENTERS.load(Ordering::Relaxed) {
        return Err("this program cannot start the one between".into());
    }
    // (In the person's folder, as a project is: a temp folder may be open to every user, and writing there says
    // nothing of the rest.)
    let home = crate::home().ok_or("there is no home folder to try it in")?;
    let outside = tempfile::tempdir_in(home).map_err(|e| format!("no folder to try it in: {e}"))?;
    let (kept, made) = (outside.path().join("kept"), outside.path().join("made"));
    std::fs::write(&kept, "").map_err(|e| format!("no file to try it on: {e}"))?;
    let nowhere = Sandbox { writable: Vec::new(), network: true, readable: None };
    let mut cmd = shell(&nowhere, "echo no > made; echo no >> kept; echo ran", outside.path());
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("the command tried did not start: {e}"))?;
    if !out.stdout.starts_with(b"ran") {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!("the command tried did not run ({}): {}", out.status, said.trim()));
    }
    if made.exists() {
        return Err("the command tried could make a file where it must not".into());
    }
    if std::fs::read(&kept).ok().as_deref() != Some(b"") {
        return Err("the command tried could change a file it must not".into());
    }
    Ok(())
}

/// `sh -c script` in the sandbox, through busybox: Git's `sh` opens its own pipe by the person's identity alone, which
/// the token is not let in by. (The build named `busybox64u` first: the other reads only the letters of the system's
/// language.)
pub fn shell(sandbox: &Sandbox, script: &str, root: &Path) -> Command {
    let busybox = if find(OsStr::new("busybox64u")).is_some() { "busybox64u" } else { "busybox" };
    command(sandbox, busybox, &["sh", "-c", script], root)
}

/// `program` in the sandbox. A folder that cannot be given its identity cannot be written to.
pub fn command(sandbox: &Sandbox, program: &str, args: &[&str], root: &Path) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap_or_default());
    cmd.arg(BETWEEN).arg(std::process::id().to_string());
    // (Of the temp folder, only kleene's own: permissions set on all of it would reach every program's files there.)
    let scratch = crate::process::scratch();
    cmd.args(sandbox.writable.iter().chain(&scratch).filter_map(|folder| grant(folder).ok()));
    cmd.arg("--").arg(program).args(args).current_dir(root);
    crate::process::own_scratch(&mut cmd);
    if let Some(dir) = &scratch {
        cmd.env("TEMP", dir).env("TMP", dir);
    }
    cmd
}

/// The identity of a folder, named in the folder's permissions as one that may write there. The entry stays: to set it
/// takes as long as the folder has files, and another kleene may be using it. No account has the identity, so the
/// entry lets nobody in.
fn grant(folder: &Path) -> Result<String> {
    static GRANTED: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());
    let folder = folder.canonicalize()?;
    let mut granted = GRANTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(identity) = granted.get(&folder) {
        return Ok(identity.clone());
    }
    // (One for each folder, the same at each start: a command in one project must not write to another's.)
    let identity = identity_of(folder.as_os_str().as_encoded_bytes());
    let sid = sid(&identity)?;
    let name = wide(plain(&folder));
    let (mut acl, mut descriptor) = (null_mut(), null_mut());
    // SAFETY: `name` ends in a zero, and the places written to live through the call.
    code(unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &raw mut acl,
            null_mut(),
            &raw mut descriptor,
        )
    })?;
    let _descriptor = Local(descriptor);
    // (No list at all lets everyone in, as on a disk that keeps no permissions: one with our entry alone would shut
    // the person out.)
    if !acl.is_null() && !names(acl, sid.0) {
        let access = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE | FILE_DELETE_CHILD;
        let acl = with_entry(acl, sid.0, access, SUB_CONTAINERS_AND_OBJECTS_INHERIT)?;
        // SAFETY: `name` ends in a zero, and `acl` is a list the system made.
        code(unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                acl.0.cast(),
                null(),
            )
        })?;
    }
    granted.insert(folder, identity.clone());
    Ok(identity)
}

/// An identity of no account, made of `name`.
fn identity_of(name: &[u8]) -> String {
    let mut identity = String::from("S-1-5-21");
    for part in Sha256::digest(name).as_chunks::<4>().0.iter().take(4) {
        identity.push_str(&format!("-{}", u32::from_le_bytes(*part)));
    }
    identity
}

/// The one between: `<process to live with> <identity>... -- <program> <argument>...`. Returns the program's exit code.
fn run(mut args: impl Iterator<Item = OsString>) -> Result<u32> {
    let wrong = || Error::other("wrong arguments");
    let parent = args.next().and_then(|id| id.to_str()?.parse().ok()).ok_or_else(wrong)?;
    let identities: Vec<OsString> = args.by_ref().take_while(|arg| arg != "--").collect();
    let program = args.next().ok_or_else(wrong)?;
    let path = find(&program).ok_or_else(|| Error::other(format!("no program {}", program.display())))?;
    let path = wide(path.as_os_str());
    let mut line = Vec::new();
    for arg in std::iter::once(program).chain(args) {
        quote(&mut line, &arg);
    }
    line.push(0);

    // SAFETY: plain calls with values of the types they take; the handles are kept until this process ends, which
    // closes them. Every pointer is to a value that lives through its call.
    unsafe {
        // (What the command starts and cannot run must say so by its exit code, not in a window that waits.)
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        let parent = some(OpenProcess(PROCESS_SYNCHRONIZE, 0, parent))?;
        let token = token(&identities)?;
        let job = some(CreateJobObjectW(null(), null()))?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        done(SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;

        let [stdin, stdout, stderr] = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|which| {
            let stream = GetStdHandle(which);
            SetHandleInformation(stream, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            stream
        });
        let start = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: stdin,
            hStdOutput: stdout,
            hStdError: stderr,
            ..Default::default()
        };
        let mut child = PROCESS_INFORMATION::default();
        done(CreateProcessAsUserW(
            token,
            path.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED,
            null(),
            null(),
            &raw const start,
            &raw mut child,
        ))?;
        // (In the job before its first step, so that nothing it starts is outside.)
        if let Err(e) = done(AssignProcessToJobObject(job, child.hProcess)) {
            TerminateProcess(child.hProcess, 1);
            return Err(e);
        }
        if ResumeThread(child.hThread) == u32::MAX {
            return Err(Error::last_os_error());
        }
        let ends = [child.hProcess, parent];
        let mut exit = 1;
        match WaitForMultipleObjects(2, ends.as_ptr(), 0, INFINITE) {
            WAIT_OBJECT_0 => done(GetExitCodeProcess(child.hProcess, &raw mut exit))?,
            WAIT_FAILED => return Err(Error::last_os_error()),
            // (kleene is gone: so is the command, with this process and its job.)
            _ => {}
        }
        Ok(exit)
    }
}

/// This process's token, less its privileges and an administrator's rights, that writes only where the permissions
/// name one of `identities`, an identity of this command alone, this logon (the desktop a program needs to start) or
/// everyone (`NUL`).
fn token(identities: &[OsString]) -> Result<HANDLE> {
    let mut own = null_mut();
    let access = TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT;
    // SAFETY: the place written to lives through the call.
    done(unsafe { OpenProcessToken(GetCurrentProcess(), access, &raw mut own) })?;

    let groups = information(own, TokenGroups)?;
    let groups: *const TOKEN_GROUPS = groups.as_ptr().cast();
    // SAFETY: the system wrote `GroupCount` entries from `Groups` on, and `information` keeps them aligned.
    let groups =
        unsafe { std::slice::from_raw_parts((&raw const (*groups).Groups).cast(), (*groups).GroupCount as usize) };
    let logon = SE_GROUP_LOGON_ID.cast_unsigned();
    let logon = groups.iter().find(|group: &&SID_AND_ATTRIBUTES| group.Attributes & logon == logon);
    let logon = logon.ok_or_else(|| Error::other("this process belongs to no logon"))?.Sid;

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let own_alone = sid(identity_of(format!("{} {now}", std::process::id()).as_bytes()))?;
    let mut sids = vec![sid(EVERYONE)?];
    for identity in identities {
        sids.push(sid(identity)?);
    }
    let sids: Vec<_> = sids
        .iter()
        .map(|sid| sid.0)
        .chain([logon, own_alone.0])
        .map(|sid| SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0 })
        .collect();
    let mut token = null_mut();
    // SAFETY: the list has as many entries as said, their identities alive, and the other two are none.
    done(unsafe {
        CreateRestrictedToken(
            own,
            DISABLE_MAX_PRIVILEGE | LUA_TOKEN | WRITE_RESTRICTED,
            0,
            null(),
            0,
            null(),
            sids.len() as u32,
            sids.as_ptr(),
            &raw mut token,
        )
    })?;

    // (What the command makes that is not a file, a pipe or a process, must be open to one of its identities too, or
    // it could not write to its own. To its own alone: open to the logon, it would be open to every other command in a
    // sandbox, which could write into its processes and work with their rights.)
    let acl = information(token, TokenDefaultDacl)?;
    // SAFETY: the system wrote a `TOKEN_DEFAULT_DACL` there, and `information` keeps it aligned.
    let acl = unsafe { (*acl.as_ptr().cast::<TOKEN_DEFAULT_DACL>()).DefaultDacl };
    let acl = with_entry(acl, own_alone.0, GENERIC_ALL, 0)?;
    let default = TOKEN_DEFAULT_DACL { DefaultDacl: acl.0.cast() };
    // SAFETY: the value is of the kind named, and the list it points to is alive.
    done(unsafe {
        SetTokenInformation(token, TokenDefaultDacl, (&raw const default).cast(), size_of_val(&default) as u32)
    })?;
    Ok(token)
}

/// What the system says of a token, in a buffer aligned for any of its structures.
fn information(token: HANDLE, what: TOKEN_INFORMATION_CLASS) -> Result<Vec<u64>> {
    let mut bytes = 0;
    // SAFETY: with no buffer the call only says the size; then the buffer is at least that large.
    unsafe {
        GetTokenInformation(token, what, null_mut(), 0, &raw mut bytes);
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
        done(GetTokenInformation(token, what, buffer.as_mut_ptr().cast(), bytes, &raw mut bytes))?;
        Ok(buffer)
    }
}

/// Whether a list of permissions has an entry that lets `sid` in.
fn names(acl: *const ACL, sid: PSID) -> bool {
    // SAFETY: the list is the system's, and each entry is read as what its type says it is.
    unsafe {
        (0..u32::from((*acl).AceCount)).any(|at| {
            let mut entry = null_mut();
            if GetAce(acl, at, &raw mut entry) == 0 {
                return false;
            }
            let entry: *mut ACCESS_ALLOWED_ACE = entry.cast();
            u32::from((*entry).Header.AceType) == ACCESS_ALLOWED_ACE_TYPE
                && EqualSid((&raw mut (*entry).SidStart).cast(), sid) != 0
        })
    }
}

/// A list of permissions with one entry more.
fn with_entry(acl: *const ACL, sid: PSID, access: u32, inherited: ACE_FLAGS) -> Result<Local> {
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: access,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: inherited,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.cast(),
        },
    };
    let mut new = null_mut();
    // SAFETY: one entry, as said, and both lists are the system's.
    code(unsafe { SetEntriesInAclW(1, &raw const entry, acl, &raw mut new) })?;
    Ok(Local(new.cast()))
}

/// The file of a program: as it is when it has a folder, else the first on the path. (Never the current folder's, which
/// the system would look in first.)
fn find(program: &OsStr) -> Option<PathBuf> {
    let mut file = PathBuf::from(program);
    if file.extension().is_none() {
        file.set_extension("exe");
    }
    if file.components().count() > 1 {
        return Some(file);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|dir| dir.is_absolute()).map(|dir| dir.join(&file)).find(|f| f.is_file())
}

/// Adds an argument to a command line so that the program reads it back as it was: in quotes, a quote in it after a
/// backslash, and the backslashes before a quote doubled.
fn quote(line: &mut Vec<u16>, arg: &OsStr) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    if !line.is_empty() {
        line.push(u16::from(b' '));
    }
    line.push(QUOTE);
    let mut before = 0;
    for unit in arg.encode_wide() {
        if unit == QUOTE {
            line.extend(std::iter::repeat_n(BACKSLASH, before + 1));
        }
        before = if unit == BACKSLASH { before + 1 } else { 0 };
        line.push(unit);
    }
    line.extend(std::iter::repeat_n(BACKSLASH, before));
    line.push(QUOTE);
}

/// A path without the `\\?\` that `canonicalize` writes before it, which the permissions' functions are not said to
/// take.
fn plain(path: &Path) -> OsString {
    let text = path.to_string_lossy();
    match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}").into(),
        (None, Some(local)) => local.into(),
        (None, None) => path.into(),
    }
}

/// An identity from its text.
fn sid(text: impl AsRef<OsStr>) -> Result<Local> {
    let mut sid = null_mut();
    // SAFETY: the text ends in a zero, and the place written to lives through the call.
    done(unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &raw mut sid) })?;
    Ok(Local(sid))
}

/// Memory the system gave, given back when dropped.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: it came from a function that says to free it so, and only this owns it.
        unsafe { LocalFree(self.0) };
    }
}

/// A text as the wide, zero-ended string Windows takes.
fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// The three ways these functions say that they failed.
fn done(yes: i32) -> Result<()> {
    if yes == 0 { Err(Error::last_os_error()) } else { Ok(()) }
}

/// A handle Windows gave, when it is one.
///
/// # Errors
///
/// When the handle is null: the system's last error.
fn some(handle: HANDLE) -> Result<HANDLE> {
    if handle.is_null() { Err(Error::last_os_error()) } else { Ok(handle) }
}

/// A Windows error code as a result.
///
/// # Errors
///
/// When the code is not 0.
fn code(code: u32) -> Result<()> {
    if code == 0 { Ok(()) } else { Err(Error::from_raw_os_error(code.cast_signed())) }
}
