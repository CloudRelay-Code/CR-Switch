function Find-DesktopProcess($family) {
    $name = $family.Split('_')[0]
    $package = Get-AppxPackage -Name $name -PackageTypeFilter Main | Where-Object { $_.PackageFamilyName -ceq $family }
    if (!$package) { return $false }
    $manifest = Get-AppxPackageManifest -Package $package.PackageFullName
    # A package can also declare native messaging hosts, command runners or LocalSystem services.
    $expected = if ($family -like 'OpenAI.Codex_*') { @('ChatGPT.exe','Codex.exe') } else { @('Claude.exe') }
    $executables = @($manifest.Package.Applications.Application | ForEach-Object {
        $exe = [string]$_.Executable
        if ($exe -and $expected -contains [IO.Path]::GetFileName($exe)) {
            [IO.Path]::GetFullPath((Join-Path $package.InstallLocation $exe))
        }
    })
    if (!$executables.Count) { throw "The registered desktop package has no recognized application executable ($family)" }
    foreach ($exe in $executables) {
        foreach ($process in @(Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($exe)) -ErrorAction SilentlyContinue)) {
            if ($process.HasExited) { continue }
            if (!$process.Path) { throw "Cannot inspect desktop process $($process.Id); close the application and retry." }
            if ($process.Path -ieq $exe) { return $true }
        }
    }
    return $false
}
