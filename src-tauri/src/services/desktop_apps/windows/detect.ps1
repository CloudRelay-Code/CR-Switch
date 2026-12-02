$result = @()
foreach ($family in $r.families) {
    $name = $family.Split('_')[0]
    foreach ($package in @(Get-AppxPackage -Name $name -PackageTypeFilter Main)) {
        if ($package.PackageFamilyName -ceq $family) {
            $result += @{family=$family; version=$package.Version.ToString(); location=$package.InstallLocation}
        }
    }
}
if ($r.claude) {
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AnthropicClaude'
    if (Test-Path -LiteralPath $key) {
        $legacy = Get-ItemProperty -LiteralPath $key
        if ($legacy.DisplayName -match '^Claude( Desktop)?$' -and $legacy.Publisher -match '^Anthropic(,? (PBC|Inc\.?))?$') {
            $result += @{family='AnthropicClaude'; version=$legacy.DisplayVersion; location=[string]$legacy.InstallLocation}
        }
    }
}
# Device provisioning is a separate state. Standard-user detection never requests UAC.
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (!$result.Count -and $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    foreach ($pkg in @(Get-AppxProvisionedPackage -Online)) {
        $parts = $pkg.PackageName.Split('_')
        if ($parts.Count -eq 5) {
            $family = $parts[0] + '_' + $parts[4]
            if ($r.families -ccontains $family) {
                $result += @{family=$family; version=$parts[1]; location=''; provisioned=$true}
            }
        }
    }
}
ConvertTo-Json -InputObject @($result) -Depth 4 -Compress
