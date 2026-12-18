[CmdletBinding()]
param([switch]$PortableOnly)
. "$PSScriptRoot\windows-tools.ps1"
Push-Location $Root
try {
    Initialize-PeekBuild
    $version = Get-PeekVersion
    $baseName = "Project-Peek-$version-Windows-x64"
    $output = Join-Path $Root 'dist'
    New-Item -ItemType Directory -Path $output -Force | Out-Null
    $bin = Join-Path $env:CARGO_TARGET_DIR "$Target\release"
    Invoke-PeekCommand cargo @('build', '--release', '--workspace', '--locked', '--target', $Target)
    $files = @('desktop','daemon','mcp') | ForEach-Object {
        $path = Join-Path $bin "project-peek-$_.exe"
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing $path" }
        $path
    }
    $zip = Join-Path $output "$baseName.zip"
    Compress-Archive -LiteralPath $files -DestinationPath $zip -Force
    $packages = @($zip)
    if (-not $PortableOnly) {
        $compiler = Get-Command 'makensis.exe' -ErrorAction SilentlyContinue
        $nsis = if ($compiler) { $compiler.Source } else {
            Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'
        }
        if (-not (Test-Path -LiteralPath $nsis -PathType Leaf)) {
            throw "Install NSIS 3.10+ or pass -PortableOnly. The portable archive is at $zip."
        }
        $setup = Join-Path $output "$baseName-Setup.exe"
        Invoke-PeekCommand $nsis @('/INPUTCHARSET','UTF8',"/DVERSION=$version","/DBIN=$bin",
            "/DOUTPUT=$setup",(Join-Path $Root 'packaging\ProjectPeek.nsi'))
        $packages += $setup
    }
    foreach ($package in $packages) {
        $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $package).Hash.ToLowerInvariant()
        $line = "$digest  $(Split-Path -Leaf $package)"
        Set-Content -LiteralPath "$package.sha256" -Value $line -Encoding Ascii
        Write-Host $line
    }
} finally {
    Pop-Location
}
