try {
    $arguments = @('-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand',$env:CRSWITCH_MSIX_DEPLOY)
    $child = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList $arguments -Verb RunAs -WindowStyle Hidden -Wait -PassThru
    if ($child.ExitCode -ne 0) {
        [Console]::Error.WriteLine(('Windows MSIX deployment failed (0x{0:X8}). Check the package dependencies, license and device policy.' -f $child.ExitCode))
        exit 1
    }
} catch {
    $cause = $_.Exception
    while ($cause) {
        if ($cause.NativeErrorCode -eq 1223 -or $cause.HResult -eq -2147023673) {
            [Console]::Error.WriteLine('cancelled: Windows authorization was cancelled')
            exit 1
        }
        $cause = $cause.InnerException
    }
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
