$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$url = 'https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe'
$sha256 = '1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032'
$installer = Join-Path $env:MONITOR_RS_PAWNIO_TEMP 'PawnIO_setup.exe'
$mutex = [Threading.Mutex]::new($false, 'Local\monitor-rs.PawnIO.Install')
$held = $false
$locked = $null

try {
    try { $held = $mutex.WaitOne(0) }
    catch [Threading.AbandonedMutexException] { $held = $true }
    if (!$held) { exit 10003 }

    $uninstallKey = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO'
    if ((Get-Service -Name PawnIO -ErrorAction SilentlyContinue) -or
        (Test-Path "HKLM:\$uninstallKey") -or
        (Test-Path 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO')) {
        exit 10004
    }

    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -Uri $url -OutFile $installer -UseBasicParsing -TimeoutSec 90
    } catch { exit 10001 }

    # Keep writes and deletes denied from verification through the installer's exit.
    try {
        $locked = [IO.File]::Open($installer, 'Open', 'Read', 'Read')
        if ((Get-FileHash -InputStream $locked -Algorithm SHA256).Hash -ne $sha256 -or
            (Get-AuthenticodeSignature -LiteralPath $installer).Status -ne 'Valid') {
            exit 10002
        }
    } catch { exit 10002 }

    try {
        $process = Start-Process -FilePath $installer -ArgumentList '-install', '-silent' `
            -Verb RunAs -WindowStyle Hidden -Wait -PassThru
        exit $process.ExitCode
    } catch {
        $cause = $_.Exception
        while ($cause -and $cause -isnot [ComponentModel.Win32Exception]) {
            $cause = $cause.InnerException
        }
        if ($cause) { exit $cause.NativeErrorCode }
        exit 1
    }
} finally {
    if ($locked) { $locked.Dispose() }
    Remove-Item -LiteralPath $installer -ErrorAction SilentlyContinue
    if ($held) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
