$signature = Get-AuthenticodeSignature -LiteralPath $r.path
if ($signature.Status -ne 'Valid' -or !$signature.SignerCertificate) {
    throw "Windows rejected the MSIX signature: $($signature.Status) $($signature.StatusMessage)"
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($r.path)
try {
    $entries = @($zip.Entries | Where-Object { $_.FullName -ceq 'AppxManifest.xml' })
    if ($entries.Count -ne 1 -or $entries[0].Length -gt 4MB -or !$zip.GetEntry('AppxSignature.p7x')) { throw 'Invalid signed MSIX archive' }
    $stream = $entries[0].Open()
    $settings = New-Object System.Xml.XmlReaderSettings
    $settings.DtdProcessing = [Xml.DtdProcessing]::Prohibit
    $settings.MaxCharactersInDocument = 4MB
    $settings.XmlResolver = $null
    $reader = [Xml.XmlReader]::Create($stream, $settings)
    try {
        $manifest = New-Object System.Xml.XmlDocument
        $manifest.XmlResolver = $null
        $manifest.Load($reader)
    } finally { $reader.Dispose(); $stream.Dispose() }
} finally { $zip.Dispose() }
$root = $manifest.DocumentElement
if ($root.LocalName -cne 'Package' -or $root.NamespaceURI -cne 'http://schemas.microsoft.com/appx/manifest/foundation/windows10') {
    throw 'Unsupported MSIX manifest format'
}
$identities = @($root.ChildNodes | Where-Object { $_.LocalName -ceq 'Identity' -and $_.NamespaceURI -ceq $root.NamespaceURI })
if ($identities.Count -ne 1) { throw 'Ambiguous MSIX identity' }
$id = $identities[0]
$services = @($root.Capabilities.ChildNodes | Where-Object { $_.NodeType -eq [Xml.XmlNodeType]::Element -and $_.GetAttribute('Name') -in @('packagedServices','localSystemServices') }).Count -gt 0
@{name=$id.GetAttribute('Name'); publisher=$id.GetAttribute('Publisher'); arch=$id.GetAttribute('ProcessorArchitecture'); version=$id.GetAttribute('Version'); services=$services; sid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value} | ConvertTo-Json -Compress
