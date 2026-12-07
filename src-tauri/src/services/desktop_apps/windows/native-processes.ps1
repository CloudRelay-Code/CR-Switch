# Only the current Windows session's installed desktop executables can be candidates.
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$rows = @(foreach ($p in Get-CimInstance Win32_Process -OperationTimeoutSec 4 -Filter "SessionId=$session AND (Name='ChatGPT.exe' OR Name='Codex.exe')") {
    try {
        $owner = Invoke-CimMethod -InputObject $p -MethodName GetOwnerSid -OperationTimeoutSec 4
    } catch {
        # The process can exit between enumeration and the owner query.
        if (-not (Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue)) { continue }
        $owner = $null
    }
    if ($owner.ReturnValue -eq 0 -and $owner.Sid -cne $sid) { continue }
    $birth = if ($p.CreationDate) { $p.CreationDate.ToFileTimeUtc().ToString() }
    [ordered]@{
        pid = [uint32]$p.ProcessId
        birth = $birth
        path = $p.ExecutablePath
        args = $p.CommandLine
        ownerVerified = ($owner.ReturnValue -eq 0 -and $owner.Sid -ceq $sid)
    }
})
ConvertTo-Json -InputObject $rows -Compress
