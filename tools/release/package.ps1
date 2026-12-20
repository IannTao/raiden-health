#requires -Version 5.1
<#
.SYNOPSIS
Package a built raiden-health Windows release zip and its SHA-256 sidecar.

.DESCRIPTION
Builds a self-contained, unzip-and-run directory under <OutputDir>/staging and
zips its contents at the archive root as raiden-health-<Version>-win64.zip.
Zero external dependencies: Windows PowerShell 5.1+ or PowerShell 7+.

The script expects the binary to already exist (run
`cargo build --release --locked -p raiden-app` first). It copies:
  - raiden-health.exe
  - assets/ (runtime assets; user .glb files and session/plans/history JSON excluded)
  - docs/adr/ and docs/validation/{mvp-*,v1-*} (optional, markdown + size-capped images)
  - README.md
  - ACCEPTANCE.md (from docs/release/ACCEPTANCE.md)
  - BUILD_INFO.txt (commit, rustc, build time, per-file SHA-256 manifest)

.PARAMETER Version
Release tag, e.g. v1.0.0. Must be a safe ASCII filename token.

.PARAMETER IncludeDocs
Whether to include docs/adr and docs/validation (default true).

.PARAMETER OutputDir
Output directory for staging/ and the zip + .sha256 files (default dist/release).

.PARAMETER ExePath
Path to the built raiden-health.exe (default target/release/raiden-health.exe
under the repository root). Relative paths resolve against the repository root.

.PARAMETER RepoRoot
Repository root (default: two levels above this script).

.PARAMETER MaxValidationDocsBytes
Total byte budget for docs/validation markdown + images (default 10 MiB).
Markdown is always kept; images that would exceed the budget are skipped and
listed in BUILD_INFO.txt.

.PARAMETER CommitSha
Commit SHA recorded in BUILD_INFO.txt (default GITHUB_SHA, else git HEAD).
#>
[CmdletBinding()]
param(
    [string]$Version = 'v1.0.0',
    [bool]$IncludeDocs = $true,
    [string]$OutputDir = 'dist/release',
    [string]$ExePath = '',
    [string]$RepoRoot = '',
    [long]$MaxValidationDocsBytes = 10MB,
    [string]$CommitSha = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Write-Utf8NoBom {
    param([string]$Path, [string]$Text)
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Text, $utf8)
}

function Get-RelativePath {
    param([string]$BasePath, [string]$FullPath)
    $base = $BasePath.TrimEnd('\', '/')
    return $FullPath.Substring($base.Length).TrimStart([char[]]@('\', '/')).Replace('\', '/')
}

function Test-ForbiddenPath {
    param([string]$RelativePath)
    $p = $RelativePath.Replace('\', '/')
    if ($p -match '(^|/)(target|benchmarks|\.git|examples|avatar-cache|local-assets)(/|$)') { return $true }
    if ($p -match '(^|/)(session|plans|history)\.json($|\.)') { return $true }
    if ($p -match '(?i)\.glb$' -and $p -ne 'assets/models/placeholder-avatar.glb') { return $true }
    return $false
}

if ($Version -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$') {
    throw "Invalid -Version '$Version': use letters, digits, dot, underscore or hyphen only."
}
if ($MaxValidationDocsBytes -lt 0) {
    throw "-MaxValidationDocsBytes must be >= 0."
}

if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
    $RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
} else {
    $RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path
}

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $ExePath = Join-Path $RepoRoot 'target\release\raiden-health.exe'
} elseif (-not [System.IO.Path]::IsPathRooted($ExePath)) {
    $ExePath = Join-Path $RepoRoot $ExePath
}
$ExePath = [System.IO.Path]::GetFullPath($ExePath)

if (-not [System.IO.Path]::IsPathRooted($OutputDir)) {
    $OutputDir = Join-Path (Get-Location).Path $OutputDir
}
$OutputDir = [System.IO.Path]::GetFullPath($OutputDir)

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "Built executable not found: $ExePath. Run 'cargo build --release --locked -p raiden-app' first."
}

$readmePath = Join-Path $RepoRoot 'README.md'
$acceptanceSource = Join-Path $RepoRoot 'docs\release\ACCEPTANCE.md'
$assetsSource = Join-Path $RepoRoot 'assets'
foreach ($requiredSource in @($readmePath, $acceptanceSource, $assetsSource)) {
    if (-not (Test-Path -LiteralPath $requiredSource)) {
        throw "Required repository input not found: $requiredSource"
    }
}

if ([string]::IsNullOrWhiteSpace($CommitSha)) {
    if (-not [string]::IsNullOrWhiteSpace($env:GITHUB_SHA)) {
        $CommitSha = $env:GITHUB_SHA.Trim()
    } else {
        try {
            $resolved = & git -C $RepoRoot rev-parse HEAD 2>$null
            if ($LASTEXITCODE -eq 0 -and $resolved) {
                $CommitSha = ($resolved | Select-Object -First 1).ToString().Trim()
            }
        } catch {
            $CommitSha = ''
        }
    }
}
if ([string]::IsNullOrWhiteSpace($CommitSha)) { $CommitSha = 'unknown' }

$rustcVersion = 'unknown'
$cargoVersion = 'unknown'
$hostTriple = 'x86_64-pc-windows-msvc'
try {
    $rustcLine = & rustc --version 2>$null | Select-Object -First 1
    if ($rustcLine) { $rustcVersion = $rustcLine.ToString().Trim() }
    $cargoLine = & cargo --version 2>$null | Select-Object -First 1
    if ($cargoLine) { $cargoVersion = $cargoLine.ToString().Trim() }
    $verbose = & rustc -vV 2>$null
    foreach ($line in $verbose) {
        if ($line -match '^host:\s*(.+)$') { $hostTriple = $Matches[1].Trim() }
    }
} catch {
    # Keep the fallback strings when the toolchain is not on PATH.
}

$zipBaseName = "raiden-health-$Version-win64"
$stagingRoot = Join-Path $OutputDir 'staging'
$stageDir = Join-Path $stagingRoot $zipBaseName
if (Test-Path -LiteralPath $stageDir) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

function Copy-ToStage {
    param([string]$SourceFile, [string]$RelativePath)
    $dest = Join-Path $stageDir ($RelativePath.Replace('/', '\'))
    $destDir = Split-Path -Parent $dest
    if (-not (Test-Path -LiteralPath $destDir)) {
        New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    }
    Copy-Item -LiteralPath $SourceFile -Destination $dest -Force
}

# --- Executable and top-level files ----------------------------------------
Copy-ToStage -SourceFile $ExePath -RelativePath 'raiden-health.exe'
Copy-ToStage -SourceFile $readmePath -RelativePath 'README.md'
Copy-ToStage -SourceFile $acceptanceSource -RelativePath 'ACCEPTANCE.md'

# --- Runtime assets --------------------------------------------------------
$assetFiles = Get-ChildItem -LiteralPath $assetsSource -Recurse -File -Force | Sort-Object FullName
foreach ($file in $assetFiles) {
    $rel = 'assets/' + (Get-RelativePath -BasePath $assetsSource -FullPath $file.FullName)
    if (Test-ForbiddenPath -RelativePath $rel) { continue }
    Copy-ToStage -SourceFile $file.FullName -RelativePath $rel
}

$requiredAssets = @(
    'assets/LICENSE.md',
    'assets/models/placeholder-avatar.glb',
    'assets/pose/rtmpose-s_body7_256x192.onnx',
    'assets/runtime/onnxruntime.dll',
    'assets/tts/vits-icefall-zh-aishell3/model.onnx',
    'assets/tts/vits-icefall-zh-aishell3/lexicon.txt',
    'assets/tts/vits-icefall-zh-aishell3/tokens.txt',
    'assets/tts/vits-icefall-zh-aishell3/date.fst',
    'assets/tts/vits-icefall-zh-aishell3/new_heteronym.fst',
    'assets/tts/vits-icefall-zh-aishell3/number.fst',
    'assets/tts/vits-icefall-zh-aishell3/phone.fst'
)
foreach ($rel in $requiredAssets) {
    $stagedPath = Join-Path $stageDir ($rel.Replace('/', '\'))
    if (-not (Test-Path -LiteralPath $stagedPath -PathType Leaf)) {
        throw "Required runtime asset missing after staging: $rel"
    }
}

# --- Optional docs ---------------------------------------------------------
$skippedDocs = New-Object System.Collections.Generic.List[string]
if ($IncludeDocs) {
    $adrSource = Join-Path $RepoRoot 'docs\adr'
    if (Test-Path -LiteralPath $adrSource) {
        $adrFiles = Get-ChildItem -LiteralPath $adrSource -Recurse -File -Force | Sort-Object FullName
        foreach ($file in $adrFiles) {
            $rel = 'docs/adr/' + (Get-RelativePath -BasePath $adrSource -FullPath $file.FullName)
            if (Test-ForbiddenPath -RelativePath $rel) { continue }
            Copy-ToStage -SourceFile $file.FullName -RelativePath $rel
        }
    }

    $validationSource = Join-Path $RepoRoot 'docs\validation'
    if (Test-Path -LiteralPath $validationSource) {
        $validationDirs = Get-ChildItem -LiteralPath $validationSource -Directory -Force |
            Where-Object { $_.Name -match '^(mvp-|v1-)' } |
            Sort-Object Name
        $candidates = @()
        foreach ($dir in $validationDirs) {
            $dirFiles = Get-ChildItem -LiteralPath $dir.FullName -Recurse -File -Force
            foreach ($file in $dirFiles) {
                $relUnderValidation = Get-RelativePath -BasePath $validationSource -FullPath $file.FullName
                $ext = $file.Extension.ToLowerInvariant()
                $candidates += [pscustomobject]@{
                    File = $file
                    Rel = $relUnderValidation
                    Ext = $ext
                }
            }
        }
        $candidates = $candidates | Sort-Object -Property @{ Expression = { $_.Rel } }

        $markdown = @($candidates | Where-Object { $_.Ext -eq '.md' })
        $images = @($candidates | Where-Object { $_.Ext -eq '.png' -or $_.Ext -eq '.jpg' -or $_.Ext -eq '.jpeg' })
        $others = @($candidates | Where-Object { $_.Ext -ne '.md' -and $_.Ext -ne '.png' -and $_.Ext -ne '.jpg' -and $_.Ext -ne '.jpeg' })

        foreach ($other in $others) {
            $skippedDocs.Add(("docs/validation/{0} (unsupported file type)" -f $other.Rel))
        }

        [long]$validationBytes = 0
        foreach ($item in $markdown) {
            Copy-ToStage -SourceFile $item.File.FullName -RelativePath ("docs/validation/{0}" -f $item.Rel)
            $validationBytes += $item.File.Length
        }
        foreach ($item in $images) {
            if (($validationBytes + $item.File.Length) -le $MaxValidationDocsBytes) {
                Copy-ToStage -SourceFile $item.File.FullName -RelativePath ("docs/validation/{0}" -f $item.Rel)
                $validationBytes += $item.File.Length
            } else {
                $skippedDocs.Add(("docs/validation/{0} (media budget exceeded, {1} bytes)" -f $item.Rel, $item.File.Length))
            }
        }
    }
}

# --- Safety check on staged tree ------------------------------------------
$stagedFiles = Get-ChildItem -LiteralPath $stageDir -Recurse -File -Force | Sort-Object FullName
foreach ($file in $stagedFiles) {
    $rel = Get-RelativePath -BasePath $stageDir -FullPath $file.FullName
    if (Test-ForbiddenPath -RelativePath $rel) {
        throw "Forbidden file staged: $rel"
    }
    if ($rel -match '[^\x20-\x7E]') {
        throw "Non-ASCII path staged (zip names must stay ASCII): $rel"
    }
}

# --- BUILD_INFO.txt --------------------------------------------------------
$manifestEntries = @()
[long]$totalBytes = 0
foreach ($file in $stagedFiles) {
    $rel = Get-RelativePath -BasePath $stageDir -FullPath $file.FullName
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $file.FullName).Hash.ToLowerInvariant()
    $manifestEntries += [pscustomobject]@{
        Rel = $rel
        Length = $file.Length
        Sha256 = $hash
    }
    $totalBytes += $file.Length
}
$manifestEntries = $manifestEntries | Sort-Object -Property @{ Expression = { $_.Rel } }

$utcNow = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd HH:mm:ss')
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add("raiden-health $Version Windows 发布包构建信息")
$lines.Add("==================================================")
$lines.Add("")
$lines.Add("版本标签: $Version")
$lines.Add("构建 commit: $CommitSha")
$lines.Add("构建方式: cargo build --release --locked -p raiden-app")
$lines.Add("目标平台: $hostTriple")
$lines.Add("构建时间 (UTC): $utcNow")
$lines.Add("打包时间 (UTC): $utcNow")
$lines.Add("")
$lines.Add("工具链:")
$lines.Add("  $rustcVersion")
$lines.Add("  $cargoVersion")
$lines.Add("")
$lines.Add("可执行文件: raiden-health.exe (未签名)")
$lines.Add("启动说明: 解压后从根目录启动 raiden-health.exe，保持 raiden-health.exe 与同级 assets/ 目录；程序按工作目录/可执行文件相对路径解析模型与 onnxruntime.dll。")
$lines.Add("")
if ($IncludeDocs) {
    $lines.Add("文档: 包含 docs/adr 与 docs/validation（仅 mvp-* / v1-*；markdown 始终保留，docs/validation 合计受 $MaxValidationDocsBytes 字节上限约束，超出上限的图片跳过）")
} else {
    $lines.Add("文档: 未包含 docs/（按 -IncludeDocs:`$false 打包）")
}
$lines.Add("验收清单: 包根 ACCEPTANCE.md（来自仓库 docs/release/ACCEPTANCE.md）")
if ($skippedDocs.Count -eq 0) {
    $lines.Add("跳过的文档文件: 无")
} else {
    $lines.Add("跳过的文档文件 ($($skippedDocs.Count)):")
    foreach ($skip in $skippedDocs) {
        $lines.Add("  - $skip")
    }
}
$lines.Add("")
$lines.Add("包内文件清单与 SHA-256（相对包根路径，按路径排序；不包含 BUILD_INFO.txt 自身）:")
$lines.Add("")
$lines.Add(("文件数: {0}，合计字节: {1} (约 {2:N2} MiB，不含 BUILD_INFO.txt)" -f $manifestEntries.Count, $totalBytes, ($totalBytes / 1MB)))
$lines.Add("")
foreach ($entry in $manifestEntries) {
    $lines.Add(("{0}  {1,10}  {2}" -f $entry.Sha256, $entry.Length, $entry.Rel))
}
$lines.Add("")
Write-Utf8NoBom -Path (Join-Path $stageDir 'BUILD_INFO.txt') -Text (($lines -join "`n") + "`n")

# --- Zip + .sha256 ---------------------------------------------------------
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$zipPath = Join-Path $OutputDir ($zipBaseName + '.zip')
$shaPath = $zipPath + '.sha256'
if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
if (Test-Path -LiteralPath $shaPath) { Remove-Item -LiteralPath $shaPath -Force }

$zipFiles = Get-ChildItem -LiteralPath $stageDir -Recurse -File -Force | Sort-Object FullName
$archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($file in $zipFiles) {
        $entryName = Get-RelativePath -BasePath $stageDir -FullPath $file.FullName
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive,
            $file.FullName,
            $entryName,
            [System.IO.Compression.CompressionLevel]::Optimal
        ) | Out-Null
    }
} finally {
    $archive.Dispose()
}

$zipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash.ToLowerInvariant()
$zipName = Split-Path -Leaf $zipPath
Write-Utf8NoBom -Path $shaPath -Text (("{0}  {1}`n" -f $zipHash, $zipName))
$zipSize = (Get-Item -LiteralPath $zipPath).Length

Write-Host "Staging directory: $stageDir"
Write-Host ("Packaged files: {0} ({1} bytes before BUILD_INFO.txt)" -f $manifestEntries.Count, $totalBytes)
Write-Host ("Skipped docs files: {0}" -f $skippedDocs.Count)
Write-Host ("Zip: {0} ({1} bytes, {2:N2} MiB)" -f $zipPath, $zipSize, ($zipSize / 1MB))
Write-Host "Zip SHA-256: $zipHash"
Write-Host "Checksum file: $shaPath"

if (-not [string]::IsNullOrWhiteSpace($env:GITHUB_OUTPUT)) {
    $outputLines = @(
        "version=$Version",
        "staging_dir=$stageDir",
        "zip_path=$zipPath",
        "sha256_path=$shaPath",
        "sha256=$zipHash"
    )
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::AppendAllText($env:GITHUB_OUTPUT, (($outputLines -join "`n") + "`n"), $utf8)
}
