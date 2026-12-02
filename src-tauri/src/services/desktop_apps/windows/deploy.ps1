$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if ($identity.User.Value -cne $r.sid) { throw '0x80070005: MSIX deployment requires consent from an administrator using this same Windows account.' }
$admin = (New-Object Security.Principal.WindowsPrincipal($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$stage = $null
$file = $null
$source = $null
try {
    # Pin the candidate while copying. When elevated, only administrators may write the destination.
    $source = [IO.File]::Open($r.path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    $path = $r.path
    if ($admin) {
        $base = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonProgramFiles)
        $stage = Join-Path $base ('CR-Switch-MSIX-' + [Guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($stage)
        $path = Join-Path $stage 'desktop.msix'
        $out = [IO.File]::Open($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $source.CopyTo($out) } finally { $out.Dispose() }
    }
    $file = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    if ((Get-FileHash -InputStream $file -Algorithm SHA256).Hash -ine $r.sha256) { throw 'MSIX changed after signature verification' }
    $name = $r.family.Split('_')[0]
    $package = Get-AppxPackage -Name $name -PackageTypeFilter Main | Where-Object { $_.PackageFamilyName -ceq $r.family }
    if ($package -and $package.Architecture.ToString() -ine $r.arch) { throw 'The installed MSIX architecture changed. Check for updates again.' }
    if ($package -and [version]$package.Version -eq [version]$r.target) { return }
    if (($r.previous -and (!$package -or $package.Version.ToString() -cne $r.previous)) -or (!$r.previous -and $package)) {
        throw 'The current-user package registration changed. Check for updates again.'
    }
    if ($package -and [version]$package.Version -gt [version]$r.target) { throw 'A newer MSIX is installed' }
    if (Find-DesktopProcess $r.family) { throw '0x80073D02: The desktop app is running. Save your work, exit the app, then continue.' }
    Add-AppxPackage -Path $path -ErrorAction Stop
} finally {
    if ($file) { $file.Dispose() }
    if ($source) { $source.Dispose() }
    if ($stage) {
        # Only these two paths were created by this operation.
        [IO.File]::Delete((Join-Path $stage 'desktop.msix'))
        [IO.Directory]::Delete($stage)
    }
}
