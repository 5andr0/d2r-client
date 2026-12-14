# Both dispatch and tag builds must pass before uploading components/.
$ErrorActionPreference = 'Stop'
& python -I -B -X utf8 (Join-Path $PSScriptRoot 'component_inventory.py')
if ($LASTEXITCODE -ne 0) { throw 'Windows component staging failed' }
