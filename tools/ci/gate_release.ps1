# Run from the fresh per-job layout containing the checkouts and components/.
#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
try {
    if ($args.Count) { throw 'gate_release.ps1 takes no arguments' }
    if (-not [Environment]::Is64BitProcess -or [Environment]::OSVersion.Platform -ne 'Win32NT') {
        throw 'The release gate requires 64-bit Windows PowerShell or pwsh.'
    }
    if ($env:GITHUB_ACTIONS -eq 'true' -and (
        -not ($env:SERVER_REV -and $env:SERVER_TAG -and $env:SERVER_SHA256) -or
        $env:SERVER_MEMBERS_SHA256 -cnotmatch '\A[0-9a-f]{64}\z')) {
        throw 'Missing reviewed server release outputs from the hosted build.'
    }

    # The GPU runner and every helper it loads come from the runner host. The gate environment's reviewed list
    # (GPU_HELPERS_SHA256: sha256sum lines "<sha256>  <file name>", files next to the runner) names each one. The
    # runner keeps its lock files next to itself, so a lock directory override is refused.
    $runner = [IO.FileInfo]::new($env:D2R_GPU_RUN_PY)
    if ($runner.Name -cne 'gpu_run.py' -or $runner.FullName -ine $env:D2R_GPU_RUN_PY.Replace('/', '\') -or
        $env:D2R_GPU_LOCK_DIR) {
        throw 'Invalid shared GPU runner configuration.'
    }
    $reviewed = @{}
    foreach ($line in ($env:GPU_HELPERS_SHA256 -split "`r?`n")) {
        if (-not $line.Trim()) { continue }
        if ($line.Trim() -cnotmatch '\A([0-9a-f]{64}) [ *]([A-Za-z0-9][A-Za-z0-9._-]*)\z' -or
            $reviewed.ContainsKey($Matches[2])) {
            throw 'Invalid reviewed GPU helper list.'
        }
        $reviewed[$Matches[2]] = $Matches[1]
    }
    if (-not $reviewed.ContainsKey($runner.Name)) { throw 'The GPU runner is not reviewed.' }
    foreach ($name in $reviewed.Keys) {
        $installed = Get-Item -LiteralPath (Join-Path $runner.DirectoryName $name) -Force
        if ($installed.PSIsContainer -or ($installed.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Invalid shared GPU helper.'
        }
        if ((Get-FileHash -LiteralPath $installed.FullName -Algorithm SHA256).Hash -ne $reviewed[$name]) {
            throw 'Unreviewed shared GPU helper.'
        }
    }
} catch {
    # PowerShell error records include absolute filenames, even for a fixed throw message.
    [Console]::Error.WriteLine('Gate preflight failed. Check release inputs and the shared GPU helpers.')
    exit 1
}

try {
    & python -I -B -X utf8 (Join-Path $PSScriptRoot 'gate_release.py') (Get-Location).Path 2>$null
    if ($LASTEXITCODE -eq 0) { exit 0 }
} catch {
    # Interpreter startup errors can include the full script path.
}
[Console]::Error.WriteLine('Windows release gate failed.')
exit 1
