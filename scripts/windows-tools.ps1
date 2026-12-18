# Common build checks. Compatible with Windows PowerShell 5.1 and pwsh.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Target = 'x86_64-pc-windows-msvc'

function Invoke-PeekCommand {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Program failed with exit code $LASTEXITCODE"
    }
}

function Initialize-PeekBuild {
    if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or
        [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -ne 'X64') {
        throw 'Use a native Windows x64 host with the MSVC Rust toolchain.'
    }
    $env:CARGO_TARGET_DIR = Join-Path $Root 'target'
    $env:PYTHONUTF8 = '1'
    $env:PYTHONIOENCODING = 'utf-8'
    $env:CARGO_BUILD_TARGET = $Target
    $compiler = & rustc -vV
    if ($LASTEXITCODE -ne 0 -or $compiler -notcontains "host: $Target") {
        throw "Use rustup default stable-$Target or set RUSTUP_TOOLCHAIN in this shell."
    }
    if (-not $env:GPUI_FXC_PATH) {
        $kits = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' -Name KitsRoot10).KitsRoot10
        $fxc = Get-ChildItem -Path (Join-Path $kits 'bin\*\x64\fxc.exe') -File |
            Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
            Select-Object -First 1
        if ($fxc) { $env:GPUI_FXC_PATH = $fxc.FullName }
    }
    if (-not $env:GPUI_FXC_PATH -or -not (Test-Path -LiteralPath $env:GPUI_FXC_PATH -PathType Leaf)) {
        throw 'Install the Windows SDK with fxc.exe or set GPUI_FXC_PATH to its full path.'
    }
    if ($env:GPUI_SHADERS_DIR) {
        throw 'Unset GPUI_SHADERS_DIR. The native build must compile real Direct3D shaders with fxc.exe.'
    }
    if (-not $env:PROJECT_PEEK_RC) {
        $env:PROJECT_PEEK_RC = Join-Path (Split-Path $env:GPUI_FXC_PATH) 'rc.exe'
    }
    if (-not (Test-Path -LiteralPath $env:PROJECT_PEEK_RC -PathType Leaf)) {
        throw 'Install Windows SDK rc.exe or set PROJECT_PEEK_RC to its full path.'
    }
    Write-Host ($compiler -join [Environment]::NewLine)
    Write-Host "Shader compiler $env:GPUI_FXC_PATH"
    Invoke-PeekCommand cargo @('--version')
}

function Get-PeekVersion {
    $version = Select-String -LiteralPath (Join-Path $Root 'Cargo.toml') -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+)"$'
    if (-not $version) { throw 'Missing workspace version' }
    return $version.Matches[0].Groups[1].Value
}
