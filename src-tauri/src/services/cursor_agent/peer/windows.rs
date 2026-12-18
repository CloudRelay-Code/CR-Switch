use super::Root;
use crate::services::desktop_apps::windows_process_query;
use serde_json::json;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::{ptr::null_mut, slice};
use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_FILES, ERROR_SUCCESS, FILETIME, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_ESTAB,
    TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TokenSessionId, TokenUser, SECURITY_MAX_SID_SIZE, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

pub(super) fn running() -> Option<bool> {
    let query = r#"
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$mine = @(Get-CimInstance Win32_Process -Filter "SessionId=$session AND Name='Cursor.exe'" | Where-Object {
    (Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid).Sid -ceq $sid
})
if ($mine.Count) { 'yes' } else { 'no' }
"#;
    match windows_process_query(query, &json!({})).ok()?.as_str() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

// Keep the TOKEN_USER and its inline SID in one stable, aligned allocation.
#[repr(C)]
struct TokenUserBuffer {
    user: TOKEN_USER,
    sid: [u8; SECURITY_MAX_SID_SIZE as usize],
}

struct ProcessUser {
    session: u32,
    token_user: Box<TokenUserBuffer>,
}

impl ProcessUser {
    fn read(process: HANDLE) -> Option<Self> {
        let mut token = null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        // OpenProcessToken transfers ownership of the returned handle.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut token_user = Box::new(TokenUserBuffer {
            user: TOKEN_USER::default(),
            sid: [0; SECURITY_MAX_SID_SIZE as usize],
        });
        let mut session = 0u32;
        let mut written = 0;
        let user_result = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                (&raw mut *token_user).cast(),
                size_of::<TokenUserBuffer>() as u32,
                &mut written,
            )
        };
        if user_result == 0 || token_user.user.User.Sid.is_null() {
            return None;
        }
        let session_result = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenSessionId,
                (&raw mut session).cast(),
                size_of::<u32>() as u32,
                &mut written,
            )
        };
        (session_result != 0).then_some(Self {
            session,
            token_user,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        self.session == other.session
            && unsafe {
                EqualSid(
                    self.token_user.user.User.Sid,
                    other.token_user.user.User.Sid,
                ) != 0
            }
    }
}

fn read_process(pid: u32, current: &ProcessUser) -> Option<Root> {
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if handle.is_null() {
        return None;
    }
    // OpenProcess transfers ownership only on success.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let handle = process.as_raw_handle();
    if !current.matches(&ProcessUser::read(handle)?) {
        return None;
    }
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let mut name = vec![0u16; 32768];
    let mut length = name.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut length) } == 0 {
        return None;
    }
    let exe = PathBuf::from(OsString::from_wide(&name[..length as usize]))
        .canonicalize()
        .ok()?;
    if unsafe { WaitForSingleObject(handle, 0) } != WAIT_TIMEOUT {
        return None;
    }
    let birth = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    Some(Root {
        pid,
        birth: birth.to_string(),
        exe,
    })
}

fn process_parents() -> Option<HashMap<u32, u32>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    // A valid Toolhelp snapshot is closed by its owner.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let handle = snapshot.as_raw_handle();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(handle, &mut entry) } == 0 {
        return None;
    }
    let mut parents = HashMap::new();
    loop {
        parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        if unsafe { Process32NextW(handle, &mut entry) } == 0 {
            let end = io::Error::last_os_error().raw_os_error() == Some(ERROR_NO_MORE_FILES as i32);
            return end.then_some(parents);
        }
    }
}

fn socket_owner(client: u16, proxy: u16) -> Option<u32> {
    const MAX_TABLE_BYTES: u32 = 16 * 1024 * 1024;
    const ROWS_OFFSET: usize = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let loopback = u32::from_ne_bytes([127, 0, 0, 1]);
    let mut buffer = vec![0u32; 1024];
    for _ in 0..3 {
        let capacity = buffer.len() * size_of::<u32>();
        let mut size = capacity as u32;
        let result = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut size,
                0,
                u32::from(AF_INET),
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER
            && size as usize > capacity
            && size <= MAX_TABLE_BYTES
        {
            buffer.resize((size as usize).div_ceil(size_of::<u32>()), 0);
            continue;
        }
        if result != ERROR_SUCCESS || size as usize > capacity {
            return None;
        }
        let count = buffer[0] as usize;
        let available = (size as usize).checked_sub(ROWS_OFFSET)?;
        if count > available / size_of::<MIB_TCPROW_OWNER_PID>() {
            return None;
        }
        // The API fills a DWORD header followed by count aligned, all-DWORD rows.
        let rows = unsafe {
            let first = buffer.as_ptr().cast::<u8>().add(ROWS_OFFSET).cast();
            slice::from_raw_parts::<MIB_TCPROW_OWNER_PID>(first, count)
        };
        let mut matches = rows.iter().filter(|row| {
            row.dwState == MIB_TCP_STATE_ESTAB as u32
                && row.dwLocalAddr == loopback
                && row.dwRemoteAddr == loopback
                && u16::from_be(row.dwLocalPort as u16) == client
                && u16::from_be(row.dwRemotePort as u16) == proxy
        });
        let pid = matches.next()?.dwOwningPid;
        return matches.next().is_none().then_some(pid);
    }
    None
}

pub(super) fn identity(pid: u32) -> Option<Root> {
    let current = ProcessUser::read(unsafe { GetCurrentProcess() })?;
    read_process(pid, &current)
}

pub(super) fn chain(root: &Root, client: u16, proxy: u16) -> Option<Vec<Root>> {
    let current = ProcessUser::read(unsafe { GetCurrentProcess() })?;
    let owner = socket_owner(client, proxy)?;
    let first = read_process(owner, &current)?;
    let parents = process_parents()?;
    let mut chain = vec![first.clone()];
    while chain.len() < 32 {
        let child = chain.last()?;
        if child.pid == root.pid {
            break;
        }
        let parent = read_process(*parents.get(&child.pid)?, &current)?;
        if parent.birth.parse::<u64>().ok()? > child.birth.parse::<u64>().ok()? {
            return None;
        }
        chain.push(parent);
    }
    // Resample the socket and both generations after walking the snapshot.
    if chain.last() != Some(root)
        || socket_owner(client, proxy)? != owner
        || read_process(owner, &current)? != first
        || read_process(root.pid, &current)? != *root
    {
        return None;
    }
    Some(chain)
}
