# dev-build.ps1 - one-command dev build for Lap on Windows (PowerShell 5.1+)
#
# Why this script exists:
#   1. `cargo build` needs `cmake` (libheif / libde265 / libjpeg-turbo) and `nasm`
#      (libjpeg-turbo SIMD) on PATH. Neither is installed system-wide, so both are kept
#      portable under %LOCALAPPDATA%\lap-build-tools and are only added to the PATH used
#      by the build commands started here.
#   2. `ort` downloads a prebuilt ONNX Runtime 1.22.0 *static* library built with a newer
#      MSVC STL than the local toolset (VS 2022 17.12 / MSVC 14.42) provides, so the final
#      link fails with unresolved `__std_search_2` / `__std_find_end_1` & friends. This is
#      not fixable by code changes. Workaround: link the *official* ONNX Runtime 1.22.0
#      DLL instead - an import library is generated from the DLL's export table and
#      `ORT_LIB_LOCATION` is pointed at it so ort-sys stops using the static build. The
#      DLLs are then copied next to Lap.exe, which is where they are loaded from at
#      runtime. No project source is touched by this workaround.
#   3. cmake must stay < 4.0: LibRaw / libde265 declare ancient cmake_minimum_required.
#
# Usage:
#   .\dev-build.ps1                 # prepare tools if needed, build frontend + Rust (debug)
#   .\dev-build.ps1 -Release        # same, but a release build
#   .\dev-build.ps1 -SkipFrontend   # only cargo build (src-vite/dist already exists)
#   .\dev-build.ps1 -Task bootstrap # only prepare the portable tools / ORT import library
#   .\dev-build.ps1 -Task run       # build, then start the app
#   .\dev-build.ps1 -Task test      # run cargo test (add -Filter <name> for a subset)
#   .\dev-build.ps1 -Task clean     # cargo clean (the ORT DLLs inside target/ go with it)
#
# After every successful build/run the script wipes the residue left by the previous
# build (bootstrap downloads in %TEMP% and stray *.lnk / *.tmp / *.log inside the repo)
# so repeated builds do not keep growing. Pass -KeepResidue to skip that step.
# If a Lap.exe instance is still running it would lock the output; the script aborts with
# a clear message, and -StopRunning closes it for you.

param(
    [ValidateSet('build', 'bootstrap', 'run', 'test', 'clean')]
    [string]$Task = 'build',
    [switch]$Release,
    [switch]$SkipFrontend,
    [string]$Filter,
    [switch]$KeepResidue,
    [switch]$StopRunning
)

$ErrorActionPreference = 'Stop'

$RepoRoot  = $PSScriptRoot
$SrcTauri  = Join-Path $RepoRoot 'src-tauri'
$SrcVite   = Join-Path $RepoRoot 'src-vite'
$ToolsDir  = Join-Path $env:LOCALAPPDATA 'lap-build-tools'
$CmakeVer  = '3.31.6'
$NasmVer   = '2.16.03'
$OrtVer    = '1.22.0'
$OrtDir    = Join-Path $ToolsDir 'ort-dym'
$NasmDir   = Join-Path (Join-Path $ToolsDir 'nasm') "nasm-$NasmVer"
$PythonDir = Join-Path $env:LOCALAPPDATA 'Programs\Python\Python313\Scripts'

function Write-Step($msg) { Write-Host "==> $msg" -ForegroundColor Cyan }
function Write-Ok($msg)   { Write-Host "    $msg" -ForegroundColor DarkGray }

# Runs a native executable and fails loudly on a non-zero exit code. Temporarily relaxing
# $ErrorActionPreference is required because cargo/pip write progress to stderr, which
# PowerShell 5.1 otherwise turns into a terminating NativeCommandError.
function Invoke-Tool {
    param(
        [Parameter(Mandatory = $true)][string]$Exe,
        [Parameter(ValueFromRemainingArguments = $true)][string[]]$Arguments
    )
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Exe @Arguments
    }
    finally {
        $ErrorActionPreference = $previous
    }
    if ($LASTEXITCODE -ne 0) { throw "'$Exe' failed with exit code $LASTEXITCODE" }
}

function Get-MsvcBinDir {
    # lib.exe / dumpbin.exe of the newest MSVC toolset on this machine
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { throw 'vswhere.exe not found - is a Visual Studio C++ toolset installed?' }
    $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $vsPath) { throw 'No MSVC C++ build tools found via vswhere.' }
    $ver = Get-ChildItem (Join-Path $vsPath 'VC\Tools\MSVC') -Directory | Sort-Object Name -Descending | Select-Object -First 1
    $bin = Join-Path $ver.FullName 'bin\Hostx64\x64'
    if (-not (Test-Path (Join-Path $bin 'lib.exe'))) { throw "lib.exe not found in $bin" }
    return $bin
}

function Initialize-Cmake {
    $cmake = Join-Path $PythonDir 'cmake.exe'
    if (Test-Path $cmake) {
        $version = (& $cmake --version | Select-Object -First 1)
        if ($version -match 'version 3\.') { Write-Ok "cmake $version"; return }
        Write-Host "    cmake 4.x detected - downgrading to $CmakeVer (LibRaw/libde265 need < 4.0)" -ForegroundColor Yellow
    }
    Write-Step "Installing cmake $CmakeVer via pip"
    Invoke-Tool python -m pip install --quiet --force-reinstall "cmake==$CmakeVer"
}

function Initialize-Nasm {
    $nasm = Join-Path $NasmDir 'nasm.exe'
    if (Test-Path $nasm) { Write-Ok "nasm $NasmVer"; return }
    Write-Step "Downloading portable nasm $NasmVer"
    New-Item -ItemType Directory -Force -Path (Join-Path $ToolsDir 'nasm') | Out-Null
    $zip = Join-Path $env:TEMP "nasm-$NasmVer.zip"
    Invoke-WebRequest "https://www.nasm.us/pub/nasm/releasebuilds/$NasmVer/win64/nasm-$NasmVer-win64.zip" -OutFile $zip -UseBasicParsing
    Expand-Archive -Path $zip -DestinationPath (Join-Path $ToolsDir 'nasm') -Force
    Write-Ok "nasm extracted to $NasmDir"
}

function Initialize-OrtImportLib {
    $lib = Join-Path $OrtDir 'onnxruntime.lib'
    $dll = Join-Path $OrtDir 'onnxruntime.dll'
    $dml = Join-Path $OrtDir 'DirectML.dll'
    if ((Test-Path $lib) -and (Test-Path $dll) -and (Test-Path $dml)) {
        Write-Ok "ORT $OrtVer import library + runtime DLLs present"
        return
    }
    Write-Step "Preparing ONNX Runtime $OrtVer import library (workaround for the MSVC STL link failure)"
    New-Item -ItemType Directory -Force -Path $OrtDir | Out-Null

    $wheelDir = Join-Path $env:TEMP 'ortwheel'
    New-Item -ItemType Directory -Force -Path $wheelDir | Out-Null
    Invoke-Tool python -m pip install --quiet pefile
    Invoke-Tool python -m pip download "onnxruntime-directml==$OrtVer" --no-deps --only-binary :all: --platform win_amd64 --python-version 3.12 -d $wheelDir

    $extract = Join-Path $wheelDir 'extract'
    if (Test-Path $extract) { Remove-Item $extract -Recurse -Force }
    $unzip = @"
import glob, os, zipfile
wheel = glob.glob(os.path.join(r'$wheelDir', '*.whl'))[0]
zipfile.ZipFile(wheel).extractall(r'$extract')
"@
    Invoke-Tool python -c $unzip

    $capi = Join-Path $extract 'onnxruntime\capi'
    $srcDll = Join-Path $capi 'onnxruntime.dll'
    $srcDml = Join-Path $capi 'DirectML.dll'
    if (-not (Test-Path $srcDll)) { throw 'onnxruntime.dll not found inside the downloaded wheel' }

    # Import library straight from the DLL export table. The DirectML build only exports
    # four unmangled symbols - OrtGetApiBase plus the CPU / DML execution-provider
    # appenders - which is exactly what the `ort` crate links against.
    $def = Join-Path $OrtDir 'onnxruntime.def'
    $gendef = @"
import pefile
pe = pefile.PE(r'$srcDll', fast_load=True)
pe.parse_data_directories(directories=[pefile.DIRECTORY_ENTRY['IMAGE_DIRECTORY_ENTRY_EXPORT']])
names = [e.name.decode() for e in pe.DIRECTORY_ENTRY_EXPORT.symbols
         if e.name and not e.name.decode().startswith('?')]
with open(r'$def', 'w', newline='\n') as f:
    f.write('LIBRARY onnxruntime.dll\nEXPORTS\n')
    for n in names:
        f.write('    %s\n' % n)
print('exports used for the import library: %d' % len(names))
"@
    Invoke-Tool python -c $gendef

    $msvcBin = Get-MsvcBinDir
    Invoke-Tool (Join-Path $msvcBin 'lib.exe') /nologo /def:"$def" /machine:x64 /out:"$lib"

    Copy-Item $srcDll -Destination $dll -Force
    if (Test-Path $srcDml) { Copy-Item $srcDml -Destination $dml -Force }
    else { Write-Host '    WARNING: no DirectML.dll in the wheel; the DML provider falls back to CPU' -ForegroundColor Yellow }
    Write-Ok "ORT prepared in $OrtDir"
}

function Get-TargetDir {
    if ($Release) { return (Join-Path $SrcTauri 'target\release') }
    return (Join-Path $SrcTauri 'target\debug')
}

# A running Lap.exe keeps target\...\Lap.exe locked, which makes cargo fail with a cryptic
# "failed to remove file ... os error 5". Detect that early and say what to do.
function Assert-NoRunningApp {
    $procs = @(Get-Process -Name Lap -ErrorAction SilentlyContinue)
    if ($procs.Count -eq 0) { return }
    if ($StopRunning) {
        Write-Step ("Stopping the running Lap instance(s) {0} so the build can replace the executable" -f (($procs.Id) -join ', '))
        $procs | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 500
        return
    }
    throw "Lap.exe is running (PID $((($procs.Id) -join ', '))). Close it, or re-run with -StopRunning so it can be closed for you."
}

# Removes what previous builds left behind, so a repo that is built again and again does
# not slowly fill up. Deliberately narrow: it never touches target/ or dist/ (both are
# needed for incremental builds and are rewritten in place), only regenerable residue.
function Clear-BuildResidue {
    if ($KeepResidue) { Write-Ok 'skipping residue cleanup (-KeepResidue)'; return }
    Write-Step 'Cleaning build residue left by earlier builds'
    $freed = 0

    $paths = New-Object System.Collections.Generic.List[string]
    # 1) bootstrap scratch: the downloaded wheel plus its extraction run into hundreds of MB
    $paths.Add((Join-Path $env:TEMP 'ortwheel'))
    foreach ($f in Get-ChildItem -Path $env:TEMP -Filter 'nasm-*.zip' -File -ErrorAction SilentlyContinue) { $paths.Add($f.FullName) }
    foreach ($f in Get-ChildItem -Path $env:TEMP -Filter 'ortwheel*.zip' -File -ErrorAction SilentlyContinue) { $paths.Add($f.FullName) }

    # 2) stray artefacts created while building / running the app (shortcuts, logs, temp files)
    $patterns = '\.(lnk|tmp|log)$'
    foreach ($dir in @($RepoRoot, $SrcTauri, $SrcVite)) {
        if (-not (Test-Path $dir)) { continue }
        foreach ($f in Get-ChildItem -Path $dir -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -match $patterns }) {
            $paths.Add($f.FullName)
        }
    }

    foreach ($p in ($paths | Select-Object -Unique)) {
        if (-not (Test-Path $p)) { continue }
        $bytes = (Get-ChildItem -Path $p -Recurse -File -ErrorAction SilentlyContinue | Measure-Object -Property Length -Sum).Sum
        if (-not $bytes) { $bytes = 0 }
        Remove-Item -Path $p -Recurse -Force -ErrorAction SilentlyContinue
        if (-not (Test-Path $p)) {
            $freed += $bytes
            Write-Ok "removed $p"
        }
    }
    Write-Ok ('reclaimed {0:N1} MB' -f ($freed / 1MB))
}

function Build-Frontend {
    Write-Step 'Building frontend (pnpm -> src-vite/dist)'
    Push-Location $SrcVite
    try {
        # pnpm is not installed globally and the committed package-lock.json is stale
        # (npm ci fails), so pnpm is run through npx - it is the project's real manager.
        Invoke-Tool npx --yes pnpm@9 install --frozen-lockfile
        Invoke-Tool npx --yes pnpm@9 build
    }
    finally { Pop-Location }
}

function Build-RustTests {
    Write-Step 'Running the Rust test suite (cargo test)'
    Assert-NoRunningApp
    $env:PATH = "$PythonDir;$NasmDir;$env:PATH"
    $env:ORT_LIB_LOCATION = $OrtDir
    Push-Location $SrcTauri
    try {
        # e.g. .\dev-build.ps1 -Task test -Filter person_merge_split_tests
        if ($Filter) { Invoke-Tool cargo test $Filter } else { Invoke-Tool cargo test }
    }
    finally { Pop-Location }
}

function Build-Rust {
    Write-Step 'Building the Rust app (cargo)'
    Assert-NoRunningApp
    $env:PATH = "$PythonDir;$NasmDir;$env:PATH"
    $env:ORT_LIB_LOCATION = $OrtDir
    Push-Location $SrcTauri
    try {
        if ($Release) { Invoke-Tool cargo build --release } else { Invoke-Tool cargo build }
    }
    finally { Pop-Location }

    # ONNX Runtime is loaded at runtime from the DLL sitting next to the executable.
    $target = Get-TargetDir
    foreach ($dll in 'onnxruntime.dll', 'DirectML.dll') {
        $src = Join-Path $OrtDir $dll
        if (Test-Path $src) { Copy-Item $src -Destination (Join-Path $target $dll) -Force }
    }
    Write-Ok "Lap.exe is in $target"
}

switch ($Task) {
    'bootstrap' {
        Initialize-Cmake
        Initialize-Nasm
        Initialize-OrtImportLib
        Clear-BuildResidue
        Write-Step 'Bootstrap complete'
    }
    'clean' {
        Push-Location $SrcTauri; try { Invoke-Tool cargo clean } finally { Pop-Location }
        Write-Ok 'target/ cleaned - the ORT DLLs are copied back in on the next build'
    }
    'build' {
        Initialize-Cmake
        Initialize-Nasm
        Initialize-OrtImportLib
        if (-not $SkipFrontend) { Build-Frontend }
        Build-Rust
        Clear-BuildResidue
    }
    'test' {
        Initialize-Cmake
        Initialize-Nasm
        Initialize-OrtImportLib
        Build-RustTests
    }
    'run' {
        Initialize-Cmake
        Initialize-Nasm
        Initialize-OrtImportLib
        if (-not $SkipFrontend) { Build-Frontend }
        Build-Rust
        Clear-BuildResidue
        $target = Get-TargetDir
        Write-Step "Starting $(Join-Path $target 'Lap.exe')"
        Start-Process -FilePath (Join-Path $target 'Lap.exe') -WorkingDirectory $target
    }
}
