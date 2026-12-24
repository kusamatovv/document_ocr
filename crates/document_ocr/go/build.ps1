# Builds the bundled RussianDocsOCR REST service on Windows.
#
#   .\build.ps1
#
# Requires MSYS2 with OpenCV 4.13 (mingw-w64-x86_64-opencv), gcc/g++ and
# pkgconf. ONNX Runtime is loaded at runtime; this script copies it next to the
# service when it finds a known installation.

param([string]$Msys = "C:\msys64\mingw64")

$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
$outDir = Join-Path $root "bin"
$include = Join-Path $Msys "include\opencv4\opencv2\core.hpp"

if (-not (Test-Path $include)) {
    throw "Не найдены заголовки OpenCV: $include. Установите mingw-w64-x86_64-opencv, mingw-w64-x86_64-gcc и mingw-w64-x86_64-pkgconf."
}

$env:CC = Join-Path $Msys "bin\gcc.exe"
$env:CXX = Join-Path $Msys "bin\g++.exe"
$env:PKG_CONFIG_PATH = Join-Path $Msys "lib\pkgconfig"
$env:CGO_ENABLED = "1"
$env:CGO_CXXFLAGS = "--std=c++11 -DNDEBUG"
$env:CGO_CPPFLAGS = (& (Join-Path $Msys "bin\pkgconf.exe") --cflags opencv4)
$env:CGO_LDFLAGS = (& (Join-Path $Msys "bin\pkgconf.exe") --libs opencv4)
$env:PATH = (Join-Path $Msys "bin") + ";" + $env:PATH

New-Item -ItemType Directory -Force -Path $outDir | Out-Null

Push-Location $root
try {
    & go build -tags customenv -o (Join-Path $outDir "rdocs-service.exe") .\cmd\rdocs-service
    if ($LASTEXITCODE -ne 0) { throw "Не удалось собрать rdocs-service.exe" }
} finally {
    Pop-Location
}

# System32 contains older DLLs from unrelated installers and has priority over
# PATH. Copy every non-system dependency next to the executable.
$systemDll = '^(KERNEL32|USER32|GDI32|ADVAPI32|MSVCRT|OLE32|OLEAUT32|SHELL32|WINMM|WS2_32|IPHLPAPI|CRYPT32|SECUR32|BCRYPT|NTDLL|API-MS-|EXT-MS-|VCRUNTIME|MSVCP|UCRTBASE|IMM32|COMDLG32|COMCTL32|WINSPOOL|VERSION|PSAPI|SHLWAPI|SETUPAPI|NETAPI32|OLEACC|DXGI|D3D|OPENGL32|GLU32|POWRPROF|PROFAPI|USERENV|WTSAPI32|WINSTA|RPCRT4|MPR|DNSAPI|WSOCK32|NORMALIZ|CRYPTUI|WINTRUST|WINHTTP|WININET|URLMON|DHCPCSVC|WLDAP32|ODBC32|MSIMG32|RICHED20|UXTHEME|DWMAPI|AUTHZ|AVICAP32|AVRT|CFGMGR32|DBGHELP|DWRITE|GDIPLUS|MSVFW32|NCRYPT|USP10)'
$executable = Join-Path $outDir "rdocs-service.exe"
$objdump = Join-Path $Msys "bin\objdump.exe"
$queue = [Collections.Generic.Queue[string]]::new()
$queue.Enqueue($executable)
$seen = @{}
while ($queue.Count -gt 0) {
    $current = $queue.Dequeue()
    $name = Split-Path $current -Leaf
    if ($seen.ContainsKey($name)) { continue }
    $seen[$name] = $true

    & $objdump -p $current 2>$null | Select-String 'DLL Name' | ForEach-Object {
        $dependency = ($_.ToString() -replace '.*DLL Name:\s*', '').Trim()
        if ($dependency -match $systemDll) { return }

        $target = Join-Path $outDir $dependency
        if (Test-Path $target) {
            $queue.Enqueue($target)
            return
        }
        $source = Join-Path $Msys "bin\$dependency"
        if (Test-Path $source) {
            Copy-Item $source $target -Force
            $queue.Enqueue($target)
        }
    }
}

# ONNX Runtime is loaded by path at runtime. Copy it next to the service when a
# known installation exists; the Rust client also searches LOCALAPPDATA and PATH.
$onnxNames = @("onnxruntime.dll", "onnxruntime_providers_shared.dll")
$onnxCandidates = @(
    (Join-Path $env:LOCALAPPDATA "RussianDocsOCR"),
    (Join-Path $env:USERPROFILE "toolchains\ort\onnxruntime\capi"),
    (Join-Path $Msys "bin")
)
foreach ($name in $onnxNames) {
    $target = Join-Path $outDir $name
    if (Test-Path $target) { continue }
    foreach ($directory in $onnxCandidates) {
        $source = Join-Path $directory $name
        if (Test-Path $source) {
            Copy-Item $source $target -Force
            break
        }
    }
}
if (-not (Test-Path (Join-Path $outDir "onnxruntime.dll"))) {
    Write-Warning "onnxruntime.dll не найден. Положите его рядом с rdocs-service.exe, в LOCALAPPDATA\RussianDocsOCR или в PATH."
}

Write-Host "Сервис собран: $executable"
Write-Host "Модели ищутся в LOCALAPPDATA\RussianDocsOCR\document_processing; ONNX Runtime — рядом с сервисом, в LOCALAPPDATA или PATH."

# A binary that silently dies with 0xc0000135 is hard to diagnose. Check every
# non-system dependency after the copy and fail with the missing names.
$optional = '^(OpenCL\.dll)$'
$missing = @{}
Get-ChildItem -Path (Join-Path $outDir "*") -Include *.exe,*.dll -File | ForEach-Object {
    & $objdump -p $_.FullName 2>$null | Select-String 'DLL Name' | ForEach-Object {
        $dependency = ($_.ToString() -replace '.*DLL Name:\s*', '').Trim()
        if ($dependency -match $systemDll -or $dependency -match $optional) { return }
        if (-not (Test-Path (Join-Path $outDir $dependency))) {
            $missing[$dependency] = $true
        }
    }
}
if ($missing.Count -gt 0) {
    $names = ($missing.Keys | Sort-Object) -join ", "
    throw "Не найдены зависимости OpenCV: $names. Установите полный набор mingw-w64-x86_64-opencv и выполните pacman -Syu, затем повторите сборку."
}
