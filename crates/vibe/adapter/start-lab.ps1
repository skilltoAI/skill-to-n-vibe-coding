# Start only the ignored, local integration service from a trusted build.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ControlTest,
    [Parameter(Mandatory)][string]$Mcp
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $PSVersionTable.PSVersion.Major -lt 7) { throw 'Requires Windows PowerShell 7+' }
$testPath = (Resolve-Path -LiteralPath $ControlTest).Path
$mcpPath = (Resolve-Path -LiteralPath $Mcp).Path
if ((Split-Path $testPath -Leaf) -notmatch '^skillto_n_vibe_control-[a-f0-9]+\.exe$' -or
    (Split-Path $mcpPath -Leaf) -ne 'snv-mcp.exe') { throw 'Expected the control test and snv-mcp binaries.' }
$dir = Join-Path $env:LOCALAPPDATA ('snv-lab-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
icacls.exe $dir /inheritance:r /grant:r "$([Security.Principal.WindowsIdentity]::GetCurrent().Name):(OI)(CI)F" | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not secure the lab directory.' }
$lab = [Guid]::NewGuid().ToString('N')
$binding = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(32)).ToLowerInvariant()
$info = [Diagnostics.ProcessStartInfo]::new()
$info.WorkingDirectory = $dir
$info.FileName = $testPath
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.WindowStyle = 'Hidden'
$info.Arguments = '--ignored --exact vibe_tests::happy_lab'
$info.Environment['SNV_LAB_ID'] = $lab
$info.Environment['SNV_BINDING'] = $binding
$info.Environment.Remove('SNV_CLAUDE_LAB') | Out-Null
$info.Environment['SNV_CODEX'] = (Get-Command codex.exe).Source
$process = [Diagnostics.Process]::Start($info)
for ($i = 0; $i -lt 240; $i++) {
    if ($process.HasExited) { throw 'Test service failed to start.' }
    if ([IO.Directory]::GetFiles('\\.\pipe\', "snv-lab-$lab").Length -gt 0) {
        $path = Join-Path $dir 'happy.json'
        @{command=$mcpPath;args=@('--stdio','--profile','happy');env=@{SNV_BINDING=$binding;SNV_LAB_ID=$lab}} |
            ConvertTo-Json | Set-Content -LiteralPath $path -Encoding utf8NoBOM
        return [PSCustomObject]@{ Config=$path; ProcessId=$process.Id; ExpiresWithinHours=2 }
    }
    Start-Sleep -Milliseconds 250
}
$process.Kill($true)
throw 'Test service was not ready within one minute.'
