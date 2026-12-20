[CmdletBinding()]
param([switch]$Smoke, [string]$Codex = (Get-Command codex.exe -ErrorAction Stop).Source)
$ErrorActionPreference = 'Stop'
$argsForLab = @('-I', "$PSScriptRoot/crud-smoke.py", '--control', "$PSScriptRoot/snv-crud-lab.exe", '--mcp', "$PSScriptRoot/snv-mcp.exe", '--codex', $Codex)
if (!$Smoke) { $argsForLab += '--serve' }
& python @argsForLab
exit $LASTEXITCODE
