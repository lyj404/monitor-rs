param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Binary,
    [string] $Output = 'target/dist'
)

$ErrorActionPreference = 'Stop'
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z][0-9A-Za-z.-]*)?$') {
    throw "Invalid package version: $Version"
}

$compiler = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
if (!$compiler) {
    $compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
}
if (!(Test-Path -LiteralPath $compiler -PathType Leaf)) {
    throw 'Inno Setup 6 is required to build the Windows installer.'
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$executable = (Resolve-Path -LiteralPath $Binary).Path
$dist = New-Item -ItemType Directory -Path $Output -Force
$name = "monitor-rs_${Version}_windows_x64"
$tempRoot = (Get-Item -LiteralPath ([IO.Path]::GetTempPath())).FullName.TrimEnd('\')
$temp = Join-Path $tempRoot ("monitor-rs-" + [Guid]::NewGuid().ToString('N'))
try {
    $stage = New-Item -ItemType Directory -Path (Join-Path $temp 'monitor-rs') -Force
    Copy-Item -LiteralPath $executable -Destination (Join-Path $stage.FullName 'monitor-rs.exe')
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE'),(Join-Path $root 'README.md') -Destination $stage.FullName
    Copy-Item -LiteralPath (Join-Path $root 'crates/monitor-ui/assets/monitor-rs.ico') -Destination $stage.FullName
    Copy-Item -LiteralPath (Join-Path $root 'crates/monitor-collect/assets/pawnio/COPYING') -Destination (Join-Path $stage.FullName 'PawnIO-LICENSE.txt')

    Compress-Archive -LiteralPath $stage.FullName -DestinationPath (Join-Path $dist.FullName "$name.zip") -Force
    & $compiler "/DAppVersion=$Version" "/DPackageDir=$($stage.FullName)" "/O$($dist.FullName)" "/F${name}_setup" (Join-Path $PSScriptRoot 'setup.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with exit code $LASTEXITCODE." }
} finally {
    $stageRoot = Get-Item -LiteralPath $temp -ErrorAction SilentlyContinue
    if ($stageRoot -and $stageRoot.FullName -eq $temp -and $stageRoot.Parent.FullName -eq $tempRoot) {
        Remove-Item -LiteralPath $stageRoot.FullName -Recurse -Force
    }
}
