use super::Root;
use std::{
    ffi::{CStr, OsStr},
    mem::{size_of, MaybeUninit},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    process::Command,
};

fn info(pid: u32) -> Option<libc::proc_bsdinfo> {
    if pid <= 1 {
        return None;
    }
    let mut value = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // PROC_PIDTBSDINFO returns the full structure on success. Require current effective user.
    let written = unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            value.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    let value = unsafe { value.assume_init() };
    (value.pbi_pid == pid && value.pbi_uid == unsafe { libc::geteuid() }).then_some(value)
}

fn image(pid: u32) -> Option<PathBuf> {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // proc_pidpath writes a NUL-terminated absolute path into the caller's fixed buffer.
    if unsafe {
        libc::proc_pidpath(
            pid.try_into().ok()?,
            path.as_mut_ptr().cast(),
            path.len() as u32,
        )
    } <= 0
    {
        return None;
    }
    let path = CStr::from_bytes_until_nul(&path).ok()?.to_bytes();
    Some(PathBuf::from(OsStr::from_bytes(path)))
}

fn process(pid: u32) -> Option<(Root, u32)> {
    let before = info(pid)?;
    let exe = image(pid)?.canonicalize().ok()?;
    let after = info(pid)?;
    if before.pbi_start_tvsec != after.pbi_start_tvsec
        || before.pbi_start_tvusec != after.pbi_start_tvusec
        || before.pbi_ppid != after.pbi_ppid
    {
        return None;
    }
    Some((
        Root {
            pid,
            birth: format!("{}.{:06}", before.pbi_start_tvsec, before.pbi_start_tvusec),
            exe,
        },
        before.pbi_ppid,
    ))
}

pub(super) fn identity(pid: u32) -> Option<Root> {
    Some(process(pid)?.0)
}

pub(super) fn running() -> Option<bool> {
    // Check all copies, including renamed bundles using the same Cursor profile.
    let mut ids = vec![0u32; 65536];
    let size = (ids.len() * size_of::<u32>()) as i32;
    // proc_listallpids takes the buffer length in bytes and returns the number of PIDs.
    let count = unsafe { libc::proc_listallpids(ids.as_mut_ptr().cast(), size) };
    if count <= 0 || count as usize >= ids.len() {
        return None;
    }
    Some(ids[..count as usize].iter().copied().any(|pid| {
        info(pid).is_some()
            && image(pid).is_some_and(|path| path.ends_with("Contents/MacOS/Cursor"))
    }))
}

fn owner(client: u16, proxy: u16) -> Option<u32> {
    let output = Command::new("/usr/sbin/lsof")
        .args([
            "-nP",
            "-a",
            "-u",
            &unsafe { libc::geteuid() }.to_string(),
            &format!("-iTCP@127.0.0.1:{client}"),
            "-sTCP:ESTABLISHED",
            "-Fpn",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let target = format!("n127.0.0.1:{client}->127.0.0.1:{proxy}");
    let mut pid = None;
    let mut owner = None;
    for line in std::str::from_utf8(&output.stdout).ok()?.lines() {
        if let Some(id) = line.strip_prefix('p') {
            pid = Some(id.parse().ok()?);
        }
        if line == target {
            let current = pid?;
            if owner.is_some_and(|p| p != current) {
                return None;
            }
            owner = Some(current);
        }
    }
    owner
}

pub(super) fn chain(root: &Root, client: u16, proxy: u16) -> Option<Vec<Root>> {
    let source = owner(client, proxy)?;
    let mut pid = source;
    let mut chain = Vec::new();
    for _ in 0..32 {
        let (child, parent) = process(pid)?;
        chain.push(child);
        if pid == root.pid {
            if owner(client, proxy)? != source
                || identity(source)? != chain[0]
                || identity(root.pid)? != *root
            {
                return None;
            }
            return Some(chain);
        }
        pid = parent;
    }
    None
}
