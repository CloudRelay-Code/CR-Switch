use super::Root;
use crate::services::desktop_apps::windows_process_query;
use serde_json::json;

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

// A single, bounded query verifies both socket samples, the complete owner chain and
// every process SID/session. Only numeric input crosses into this fixed script.
fn query(root: u32, client: u16, proxy: u16) -> Option<Vec<Root>> {
    let script = r#"
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
function Find-CursorConnectionOwner {
    $matches = @(Get-NetTCPConnection -LocalAddress '127.0.0.1' -RemoteAddress '127.0.0.1' -LocalPort $r.client -RemotePort $r.proxy -State Established)
    if ($matches.Count -ne 1) { throw 'socket' }
    $matches[0].OwningProcess
}
function Find-CursorProcess([uint32]$processId) {
    $proc = Get-CimInstance Win32_Process -Filter "ProcessId=$processId AND SessionId=$session"
    if (!$proc -or !$proc.ExecutablePath -or !$proc.CreationDate -or (Invoke-CimMethod -InputObject $proc -MethodName GetOwnerSid).Sid -cne $sid) { throw 'process' }
    $proc
}
$owner = if ($r.client) { Find-CursorConnectionOwner } else { $r.root }
$current = $owner
$chain = @()
for ($i=0; $i -lt 32; $i++) {
    $p = Find-CursorProcess $current
    $chain += @{pid=$p.ProcessId;birth=$p.CreationDate.ToUniversalTime().Ticks.ToString();exe=$p.ExecutablePath}
    if ($current -eq $r.root) { break }
    $current = $p.ParentProcessId
}
if ($current -ne $r.root) { throw 'tree' }
if ($r.client) {
    if ((Find-CursorConnectionOwner) -ne $owner) { throw 'socket' }
    if ((Find-CursorProcess $owner).CreationDate.ToUniversalTime().Ticks.ToString() -ne $chain[0].birth) { throw 'owner' }
    if ((Find-CursorProcess $r.root).CreationDate.ToUniversalTime().Ticks.ToString() -ne $chain[-1].birth) { throw 'root' }
}
ConvertTo-Json -InputObject $chain -Compress
"#;
    let out =
        windows_process_query(script, &json!({"root":root,"client":client,"proxy":proxy})).ok()?;
    let mut chain: Vec<Root> = serde_json::from_str(&out).ok()?;
    for row in &mut chain {
        row.exe = row.exe.canonicalize().ok()?;
    }
    Some(chain)
}

pub(super) fn identity(pid: u32) -> Option<Root> {
    query(pid, 0, 0)?.pop().filter(|p| p.pid == pid)
}

pub(super) fn chain(root: &Root, client: u16, proxy: u16) -> Option<Vec<Root>> {
    query(root.pid, client, proxy)
}
