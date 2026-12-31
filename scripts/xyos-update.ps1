# Run from a clean feature/xyos checkout. Only an explicit -Merge advances it.
[CmdletBinding()]
param([switch]$Merge, [switch]$Build)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed ($LASTEXITCODE)." }
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $branch = Invoke-Checked git @('branch','--show-current')
    if ($branch -ne 'feature/xyos') { throw 'Check out feature/xyos first.' }
    if (Invoke-Checked git @('status','--porcelain')) { throw 'Commit or set aside local changes first.' }
    $remote = 'https://github.com/Walifun/Smooth-U.git'
    Invoke-Checked git @('fetch','--no-tags',$remote,'refs/heads/smooth-u')
    $revision = Invoke-Checked git @('rev-parse','FETCH_HEAD^{commit}')
    $count = Invoke-Checked git @('rev-list','--count',"HEAD..$revision")
    Write-Output "$count upstream commit(s) not yet integrated."
    if ([int]$count -gt 0) {
        Invoke-Checked git @('log','--oneline','-15',"HEAD..$revision")
        if (-not $Merge) { Write-Output 'Review changes, then pass -Merge to merge, test and build.'; return }
        # A conflict leaves a normal merge in progress. Never force, reset, push, or install.
        Invoke-Checked git @('merge','--no-ff','--no-commit',$revision)
    } elseif (-not $Build) { return }

    if ($env:SMOOTH_HOME) { throw 'Use a clean build shell without SMOOTH_HOME for the Windows storage tests.' }
    Invoke-Checked cargo @('fmt','--all','--','--check')
    Invoke-Checked cargo @('test','--locked','--workspace')
    Invoke-Checked node @('--test','xyos/tests/bridge.test.cjs')
    Invoke-Checked cargo @('build','--release','--locked','-p','smooth-shell')
    if ([int]$count -gt 0) {
        Invoke-Checked git @('commit','-m',"Merge Walifun/smooth-u at $revision and retain XYOS")
    }
    Write-Output 'Ready: target/release/smooth.exe and xyos/obsidian. Review before installation or push.'
} finally { Pop-Location }
