[CmdletBinding()]
param([switch]$Package, [switch]$PortableOnly, [string]$PreviousBin, [switch]$Clients, [switch]$Browser)
. "$PSScriptRoot\windows-tools.ps1"
if ($env:PYTHONOPTIMIZE) { throw 'Unset PYTHONOPTIMIZE so test assertions are active.' }
if ($PreviousBin) {
    $PreviousBin = (Resolve-Path -LiteralPath $PreviousBin).Path
    if ($PreviousBin -eq (Join-Path $Root "target\$Target\release")) {
        throw 'Keep the previous build in a separate directory before testing an upgrade.'
    }
    $Package = $true
}
Push-Location $Root
$transcript = $false
$oldBin = $env:PEEK_TEST_BIN
$unpacked = $null
try {
    $log = Join-Path $Root 'target\acceptance-windows'
    New-Item -Path $log -ItemType Directory -Force | Out-Null
    Start-Transcript -Path (Join-Path $log "$(Get-Date -Format 'yyyyMMdd-HHmmss').log") | Out-Null
    $transcript = $true
    Initialize-PeekBuild
    Get-CimInstance Win32_OperatingSystem | Select-Object Caption, Version, BuildNumber, OSArchitecture | Out-Host
    Get-CimInstance Win32_Processor | Select-Object Name, NumberOfLogicalProcessors | Out-Host
    Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion | Out-Host
    Invoke-PeekCommand python @('--version')
    Invoke-PeekCommand node @('--version')
    Invoke-PeekCommand npm.cmd @('--version')
    Invoke-PeekCommand cargo @('fmt','--all','--','--check')
    Invoke-PeekCommand cargo @('clippy','--locked','--workspace','--all-targets',
        '--features','project-peek-desktop/ui-driver','--','-D','warnings')
    Invoke-PeekCommand cargo @('test','--workspace','--locked','--','--include-ignored')
    Invoke-PeekCommand cargo @('build','--workspace','--locked','--features','project-peek-desktop/ui-driver')
    $env:PEEK_TEST_BIN = Join-Path $env:CARGO_TARGET_DIR "$Target\debug"
    foreach ($test in @('e2e','recovery','ui_smoke','ui_live')) {
        Invoke-PeekCommand python @("scripts/$test.py")
    }
    $stressArgs = @('scripts/ui_stress.py')
    if ($Browser) { $stressArgs += '--browser' }
    Invoke-PeekCommand python $stressArgs
    if ($Clients) {
        Invoke-PeekCommand python @('scripts/client_check.py')
        Invoke-PeekCommand python @('scripts/client_race.py')
    }
    if ($Package) {
        & "$PSScriptRoot\package-windows.ps1" -PortableOnly:$PortableOnly
        $zip = Join-Path $Root "dist\Project-Peek-$(Get-PeekVersion)-Windows-x64.zip"
        $expected = ((Get-Content -LiteralPath "$zip.sha256" -Raw) -split '\s+')[0]
        if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $expected) {
            throw 'Portable archive checksum mismatch'
        }
        $unpacked = Join-Path $log "portable $([guid]::NewGuid().ToString('N'))"
        Expand-Archive -LiteralPath $zip -DestinationPath $unpacked
        $env:PEEK_TEST_BIN = $unpacked
        foreach ($name in @('desktop','daemon','mcp')) {
            $build = Join-Path $env:CARGO_TARGET_DIR "$Target\release\project-peek-$name.exe"
            $packed = Join-Path $unpacked "project-peek-$name.exe"
            if ((Get-FileHash -LiteralPath $build).Hash -ne (Get-FileHash -LiteralPath $packed).Hash) {
                throw "Packaged binary differs from release: $name"
            }
        }
        Invoke-PeekCommand python @('scripts/e2e.py')
        Invoke-PeekCommand python @('scripts/recovery.py')
        if ($Clients) { Invoke-PeekCommand python @('scripts/client_check.py') }
        $checkArgs = @('scripts/verify_install.py')
        if ($PreviousBin) { $checkArgs += @('--previous-bin', $PreviousBin) }
        Invoke-PeekCommand python $checkArgs
    }
    Write-Host 'Automatic checks completed. Record the manual Windows tests in docs/acceptance.md.'
} finally {
    $env:PEEK_TEST_BIN = $oldBin
    if ($unpacked -and (Test-Path -LiteralPath $unpacked)) {
        Remove-Item -LiteralPath $unpacked -Recurse -Force -ErrorAction Continue
    }
    if ($transcript) { Stop-Transcript | Out-Null }
    Pop-Location
}
