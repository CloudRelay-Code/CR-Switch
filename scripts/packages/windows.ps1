# Build and replace published per-user packages on a disposable Windows runner.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'A disposable runner is required' }

function Read-MsiProperties([string] $Path) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @($Path, 0))
    $view = $db.GetType().InvokeMember('OpenView', 'InvokeMethod', $null, $db, @('SELECT * FROM `Property`'))
    $view.GetType().InvokeMember('Execute', 'InvokeMethod', $null, $view, $null) | Out-Null
    $properties = @{}
    while ($record = $view.GetType().InvokeMember('Fetch', 'InvokeMethod', $null, $view, $null)) {
        $key = $record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, 1)
        $properties[$key] = $record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, 2)
    }
    $view.GetType().InvokeMember('Close', 'InvokeMethod', $null, $view, $null) | Out-Null
    return $properties
}

function Invoke-Msi([string] $Label, [string] $Operation, [string] $Package, [string[]] $Properties = @()) {
    $log = Join-Path $env:RUNNER_TEMP "$Label.log"
    $start = [Diagnostics.ProcessStartInfo]::new('msiexec.exe')
    $start.UseShellExecute = $false
    # msiexec expects PROPERTY="value with spaces". ArgumentList produces
    # "PROPERTY=value with spaces", which opens its usage dialog before a log exists.
    $start.Arguments = ('{0} "{1}" /qn /norestart /L*v "{2}" {3}' -f $Operation, $Package, $log, ($Properties -join ' '))
    Write-Host "Running $Label"
    $process = [Diagnostics.Process]::Start($start)
    if (-not $process.WaitForExit(300000)) {
        if (Test-Path $log) { Get-Content $log -Tail 30 }
        throw "$Label exceeded five minutes. See $log"
    }
    if ($process.ExitCode -notin 0, 3010) {
        Select-String -Path $log -Pattern 'Return value 3' -Context 4,1
        throw "$Label returned $($process.ExitCode). See $log"
    }
}

function Get-InstalledEntries {
    $suffix = 'Microsoft\Windows\CurrentVersion\Uninstall\*'
    foreach ($root in 'HKCU:\Software', 'HKCU:\Software\WOW6432Node', 'HKLM:\Software', 'HKLM:\Software\WOW6432Node') {
        Get-ItemProperty "$root\$suffix" -ErrorAction SilentlyContinue |
            Where-Object { $_.DisplayName -in 'CC Switch', 'CR-Switch' }
    }
}

function Assert-Shortcut([string] $Path, [string] $ExpectedHash) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw "Missing shortcut $Path" }
    $shortcut = $shell.CreateShortcut($Path)
    if ((Get-FileHash -LiteralPath $shortcut.TargetPath).Hash -ne $ExpectedHash) {
        throw "Wrong executable in shortcut $Path (target $($shortcut.TargetPath))"
    }
}

function Test-DatabaseStartup([string[]] $Executables) {
    $nodeArgs = @('scripts/packages/check-database-startup.mjs') + $Executables
    if ($env:PACKAGE_ARCH -eq 'arm64') {
        # WebView2 drops remote debugging arguments when launched elevated on this runner.
        $node = (Get-Command node -CommandType Application | Select-Object -First 1).Source
        & $arm64TestLauncher --direct --wait --integrity Medium $node @nodeArgs
    } else {
        node @nodeArgs
    }
}

$version = (Get-Content package.json -Raw | ConvertFrom-Json).version
$suffix = ''
$target = 'src-tauri/target/release'
$cursorTarget = 'x86_64-pc-windows-msvc'
if ($env:PACKAGE_ARCH -eq 'arm64') {
    $suffix = '-arm64'
    $cursorTarget = 'aarch64-pc-windows-msvc'
    $launcherZip = Join-Path $env:RUNNER_TEMP 'gsudo.portable.zip'
    $launcherDir = Join-Path $env:RUNNER_TEMP 'crs-gsudo'
    gh release download v2.6.1 --repo gerardog/gsudo --pattern gsudo.portable.zip --dir $env:RUNNER_TEMP
    if ((Get-FileHash -LiteralPath $launcherZip -Algorithm SHA256).Hash -ne '21130BF178D7B9891207F00BFF56F05B6B363CE9CEC7B2D084E45FB12EE51F44') {
        throw 'gsudo portable archive checksum mismatch'
    }
    Expand-Archive -LiteralPath $launcherZip -DestinationPath $launcherDir
    $arm64TestLauncher = Join-Path $launcherDir 'arm64\gsudo.exe'
    $llvm = 'C:\Program Files\LLVM\bin'
    $env:LIBCLANG_PATH = $llvm
    $env:CLANG_PATH = Join-Path $llvm 'clang.exe'
    if (-not (Test-Path $env:CLANG_PATH)) { throw "Missing LLVM at $llvm" }
    $env:PATH = "$llvm;$env:PATH"
    rustup target add aarch64-pc-windows-msvc
    pnpm tauri build --target aarch64-pc-windows-msvc --bundles msi
    $target = 'src-tauri/target/aarch64-pc-windows-msvc/release'
} else {
    pnpm tauri build --bundles msi
}

$msiFiles = @(Get-ChildItem "$target/bundle/msi/*.msi" -File)
if ($msiFiles.Count -ne 1) { throw "Expected one MSI, got $($msiFiles.Count)" }
$exe = (Get-Item "$target/cr-switch.exe").FullName
$exeHash = (Get-FileHash $exe).Hash
$assets = New-Item -ItemType Directory -Path 'release-assets' -Force
$prefix = Join-Path $assets.FullName "CR-Switch-v$version-Windows$suffix"
$msi = "$prefix.msi"
$zip = "$prefix-Portable.zip"
Copy-Item $msiFiles[0].FullName $msi
$stage = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP 'portable-stage')
Copy-Item $exe $stage.FullName
Copy-Item LICENSE,THIRD_PARTY_NOTICES.md -Destination $stage.FullName
$codeBundle = (Get-Item -LiteralPath 'src-tauri/target/cr-code-bundle').FullName
Copy-Item -LiteralPath $codeBundle -Destination (Join-Path $stage.FullName 'cr-code') -Recurse
$cursorHelper = Join-Path $target 'cursor-byok'
Copy-Item -LiteralPath $cursorHelper -Destination $stage.FullName -Recurse
$cursorHash = (Get-FileHash -LiteralPath "$cursorHelper/crs-cursor.exe").Hash
$noticeHash = (Get-FileHash -LiteralPath THIRD_PARTY_NOTICES.md).Hash
$licenseHash = (Get-FileHash -LiteralPath LICENSE).Hash
function Test-CrsResources([string]$path, [switch]$Fresh) {
    if ((Get-FileHash "$path/LICENSE").Hash -ne $licenseHash) { throw 'Installed license mismatch' }
    if ((Get-FileHash "$path/THIRD_PARTY_NOTICES.md").Hash -ne $noticeHash) { throw 'Installed third-party notices mismatch' }
    foreach ($part in @('cr-code.exe', 'source.json', 'LICENSE', 'NOTICE.md')) {
        if ((Get-FileHash -LiteralPath "$path/cr-code/$part").Hash -ne (Get-FileHash -LiteralPath "$codeBundle/$part").Hash) {
            throw "CR-Code component mismatch: $part"
        }
    }
    if ($Fresh -and (Test-Path "$path/gateway")) { throw 'Obsolete gateway shipped in a CR-Switch package' }
}
function Assert-CursorHelper([string] $InstallDirectory) {
    $directory = Join-Path $InstallDirectory 'cursor-byok'
    if ((Get-FileHash -LiteralPath "$directory/crs-cursor.exe").Hash -ne $cursorHash) {
        throw "Cursor helper mismatch in $directory"
    }
    python scripts/packages/prepare_cursor_byok.py --target $cursorTarget --check-installed "$directory"
    if ($LASTEXITCODE -ne 0) { throw "Cursor helper verification failed in $directory" }
}
Test-CrsResources $stage.FullName -Fresh
Assert-CursorHelper $stage.FullName
$marker = @('portable=true')
if ($suffix) { $marker += 'arch=arm64' }
$marker | Set-Content "$stage/portable.ini" -Encoding utf8
Compress-Archive -Path "$stage/*" -DestinationPath $zip

python scripts/packages/verify.py seed
$new = Read-MsiProperties $msi
if ($new.ProductName -ne 'CR-Switch' -or $new.REBOOT -ne 'ReallySuppress') {
    throw 'Unexpected candidate MSI branding or reboot behavior'
}
if ([version]$new.ProductVersion -ne [version]$version) {
    throw 'Unexpected candidate MSI version'
}
if (@(Get-InstalledEntries).Count -ne 0) { throw 'Existing installation on this runner' }
# Tauri marks the executable inside each package with its bundle type, then restores
# the unmarked build-output executable used by the portable ZIP. Extract the MSI's
# own payload as the independent reference for shortcuts, installation and deep links.
$imageDir = Join-Path $env:RUNNER_TEMP 'msi-reference'
Invoke-Msi 'extract-msi' '/a' $msi ('TARGETDIR="{0}"' -f $imageDir)
$payloads = @(Get-ChildItem -Path $imageDir -Recurse -File -Filter 'cr-switch.exe')
if ($payloads.Count -ne 1) { throw "Unexpected MSI executable count: $($payloads.Count)" }
Test-CrsResources $payloads[0].DirectoryName -Fresh
Assert-CursorHelper $payloads[0].DirectoryName
$msiExeHash = (Get-FileHash $payloads[0].FullName).Hash
$desktop = [Environment]::GetFolderPath('DesktopDirectory')
$programs = [Environment]::GetFolderPath('Programs')
$installKey = "HKCU:\Software\$($new.Manufacturer)\CR-Switch"
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$deepLinkKey = 'HKCU:\Software\Classes\crswitch\shell\open\command'
$shell = New-Object -ComObject WScript.Shell
$defaultDir = Join-Path $env:LOCALAPPDATA 'Programs\CR-Switch'
if (Test-Path -LiteralPath $defaultDir) { throw "Existing files at $defaultDir" }

Invoke-Msi 'fresh-install' '/i' $msi
Test-CrsResources $defaultDir -Fresh
Assert-CursorHelper $defaultDir
Assert-Shortcut "$programs/CR-Switch/CR-Switch.lnk" $msiExeHash
Test-DatabaseStartup @("$defaultDir/cr-switch.exe")
Invoke-Msi 'remove-fresh' '/x' $msi

foreach ($baseline in @(
    @{ Ref = '4.0.45'; Name = 'CC Switch'; Version = '4.0.45' }
    @{ Ref = 'r1'; Name = 'CR-Switch'; Version = '4.0.46' }
)) {
    $ref = $baseline.Ref
    $oldName = $baseline.Name
    Write-Host "Checking Windows upgrade from $ref"
    $oldZip = python scripts/packages/verify.py download "Windows$suffix-Portable.zip" $ref
    $portable = Join-Path $env:RUNNER_TEMP "portable-install-$ref"
    Expand-Archive $oldZip -DestinationPath $portable
    if (-not (Test-Path "$portable/cc-switch.exe")) { throw 'Missing previous portable executable' }
    # A portable upgrade may be unpacked over an existing gateway directory.
    $legacyDir = New-Item -ItemType Directory -Path "$portable/gateway" -Force
    $legacyFile = Join-Path $legacyDir.FullName 'qa-existing-data'
    Set-Content -LiteralPath $legacyFile -Value 'Retained gateway data'
    $legacyHash = (Get-FileHash -LiteralPath $legacyFile).Hash
    Expand-Archive $zip -DestinationPath $portable -Force
    if ((Get-FileHash "$portable/cr-switch.exe").Hash -ne $exeHash) { throw 'Portable executable mismatch' }
    Test-CrsResources $portable
    Assert-CursorHelper $portable
    if ((Get-FileHash -LiteralPath $legacyFile).Hash -ne $legacyHash) { throw 'Portable upgrade changed existing gateway data' }
    if (Compare-Object $marker @(Get-Content "$portable/portable.ini")) { throw 'Invalid portable marker' }
    if ($ref -eq 'r1') {
        Test-DatabaseStartup @("$portable/cr-switch.exe", "$portable/cc-switch.exe")
    }
    python scripts/packages/verify.py verify

    $oldMsi = python scripts/packages/verify.py download "Windows$suffix.msi" $ref
    $old = Read-MsiProperties $oldMsi
    if (-not $old.UpgradeCode -or $new.UpgradeCode -eq $old.UpgradeCode) {
        throw 'Candidate and CC Switch share an upgrade code'
    }
    if ($old.ProductName -ne $oldName -or [version]$old.ProductVersion -ne [version]$baseline.Version) {
        throw "Unexpected baseline MSI identity for $ref"
    }
    if ([version]$new.ProductVersion -le [version]$old.ProductVersion) {
        throw 'The candidate must have a higher installer version'
    }

    foreach ($scenario in 'default', 'custom') {
        if (@(Get-InstalledEntries).Count -ne 0) { throw 'The previous test left an installation' }
        $expectedDir = Join-Path $env:LOCALAPPDATA 'Programs\CC Switch'
        $properties = @('CREATEDESKTOPSHORTCUT=1')
        if ($scenario -eq 'custom') {
            $expectedDir = Join-Path $env:RUNNER_TEMP "Custom CC Switch $ref"
            $properties += 'INSTALLDIR="{0}"' -f $expectedDir
        }
        Invoke-Msi "$ref-$scenario-old" '/i' $oldMsi $properties
        $binary = Join-Path $expectedDir 'cc-switch.exe'
        $oldHash = (Get-FileHash $binary).Hash
        Assert-Shortcut "$desktop/$oldName.lnk" $oldHash
        Assert-Shortcut "$programs/$oldName/$oldName.lnk" $oldHash
        $oldInstallKey = "HKCU:\Software\$($old.Manufacturer)\CC Switch"
        if ((Get-ItemPropertyValue $oldInstallKey 'InstallDir').TrimEnd('\\') -ne $expectedDir) {
            throw "Unexpected previous $scenario path"
        }
        # auto-launch writes the executable path followed by a space and its arguments.
        $startup = $binary + ' '
        if (-not (Test-Path $runKey)) { New-Item -Path $runKey | Out-Null }
        New-ItemProperty $runKey -Name 'CC Switch' -Value $startup -PropertyType String -Force | Out-Null

        $oldProtocol = 'HKCU:\Software\Classes\ccswitch\shell\open\command'
        $oldHandler = (Get-Item $oldProtocol).GetValue('')
        Invoke-Msi "$ref-$scenario-parallel" '/i' $msi
        Test-CrsResources $defaultDir -Fresh
        Assert-CursorHelper $defaultDir
        if (@(Get-InstalledEntries).Count -ne 2) { throw 'Expected both installations' }
        if ((Get-ItemPropertyValue $installKey 'InstallDir').TrimEnd('\') -ne $defaultDir -or
            (Get-FileHash "$defaultDir/cr-switch.exe").Hash -ne $msiExeHash) { throw 'Unexpected CR-Switch installation' }
        Assert-Shortcut "$programs/CR-Switch/CR-Switch.lnk" $msiExeHash
        if ($oldName -eq 'CC Switch') { Assert-Shortcut "$programs/CC Switch/CC Switch.lnk" $oldHash }
        $command = (Get-Item $deepLinkKey).GetValue('')
        if ($command -notmatch '^"([^"]+)"\s+"%1"$' -or (Get-FileHash -LiteralPath $Matches[1]).Hash -ne $msiExeHash) {
            throw 'Unexpected crswitch:// handler'
        }
        Invoke-Msi "$ref-$scenario-remove-cr" '/x' $msi
        if ((Get-FileHash $binary).Hash -ne $oldHash -or (Get-Item $oldProtocol).GetValue('') -ne $oldHandler) {
            throw 'CC Switch or its protocol was modified'
        }
        if ((Get-ItemPropertyValue $runKey 'CC Switch') -ne $startup) { throw 'Auto-launch entry changed' }
        python scripts/packages/verify.py verify
        Remove-ItemProperty $runKey -Name 'CC Switch'
        Invoke-Msi "$ref-$scenario-remove-old" '/x' $oldMsi
    }
}
$msiSignature = (Get-AuthenticodeSignature $msi).Status
$exeSignature = (Get-AuthenticodeSignature $exe).Status
"Windows $env:PACKAGE_ARCH · $version · MSI Authenticode $msiSignature, executable Authenticode $exeSignature. Fresh install, default and custom path MSI and portable coexistence with CC Switch 4.0.45 and CR-Switch r1, shortcuts, startup entry, URI and data digests passed." >> $env:GITHUB_STEP_SUMMARY
