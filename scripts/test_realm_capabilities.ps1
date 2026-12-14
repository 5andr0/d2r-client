# Offline Windows PowerShell regression. Load only the validators, never the launcher body.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$path = Join-Path $PSScriptRoot '..\tools\package\LocalRealm.ps1'
$tokens = $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
foreach ($name in 'Get-ServiceArguments', 'Assert-NativeCapabilities', 'Get-RealmHelp', 'Confirm-NativeCapabilities') {
    $definition = $ast.Find({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq $name
    }, $false)
    . ([scriptblock]::Create($definition.Extent.Text))
}

$gateway = @'
  --profile NAME      Realm profile (1.14d or 3.4)
  --server-exe PATH   Game server
  --data-dir DIR      Realm data
  Capabilities: realm-terror-zones-v1 shared-stash-v1
'@
$server = @'
  d2-server create-realm-character --d2r --data-dir PATH
  d2-server inspect-realm-character --d2r --data-dir PATH
  d2-server serve-realm [--d2r] [--shared-stash] --data-dir PATH
  d2-server serve-control [--d2r] [--data-dir PATH] [--shared-stash]
'@

# Even stderr containing a complete contract must never rescue a failed probe.
function Start-RealmProcess([string]$Name, [string]$Arguments) {
    if ($Arguments -cne '--help') { throw 'Unexpected probe' }
    $calls.Add($Name)
    $child = [pscustomobject]@{
        StandardInput = [IO.StringWriter]::new()
        StandardOutput = [IO.StringReader]::new($helpText[$Name])
        StandardError = [IO.StringReader]::new($gateway + [Environment]::NewLine + $server)
        ExitCode = [int]($Name -ceq $failed)
    }
    $child | Add-Member ScriptMethod WaitForExit { param($ms) $ms -gt 0 -and !$timeout }
    $child | Add-Member ScriptMethod Kill { $calls.Add('killed') }
    $child | Add-Member ScriptMethod Dispose { $calls.Add('disposed') }
    return $child
}

function Test-Probe([string]$GatewayText, [string]$ServerText, [string]$Expected,
                    [string]$Failed = '', [switch]$Timeout) {
    $calls = [Collections.Generic.List[string]]::new()
    $helpText = @{'d2-gateway.exe' = $GatewayText; 'd2-server.exe' = $ServerText}
    $message = ''
    try { Confirm-NativeCapabilities } catch { $message = $_.Exception.Message }
    if (!$message.StartsWith($Expected) -or (!$Expected -and $message)) {
        throw "Expected '$Expected', got '$message'."
    }
    $sequence = 'd2-gateway.exe disposed'
    if ($Timeout) { $sequence = 'd2-gateway.exe killed disposed' }
    elseif ($Failed -ne 'd2-gateway.exe') { $sequence += ' d2-server.exe disposed' }
    if (($calls -join ' ') -cne $sequence) { throw "Unexpected probe order: $calls" }
}

Test-Probe $gateway $server ''
Test-Probe $gateway ($server.Replace('[--shared-stash]', '--shared-stash')) ''
# The TCP/IP host puts its data options before the native switches.
$control = 'serve-control --data-dir PATH --data d2r --d2r --shared-stash'
Test-Probe $gateway ($server.Replace('serve-control [--d2r] [--data-dir PATH] [--shared-stash]', $control)) ''
Test-Probe $gateway ($server.Replace('serve-control [--d2r]', 'serve-control --data d2r --d2r-old')) 'The packaged server lacks'
foreach ($replacement in '', 'shared-stash-v10', 'SHARED-STASH-V1', 'shared-stash-v1-old') {
    Test-Probe ($gateway.Replace('shared-stash-v1', $replacement)) ($server + ' shared-stash-v1') 'The packaged gateway lacks shared-stash-v1'
}
foreach ($cmd in 'serve-realm', 'serve-control') {
    $missing = $server -creplace ("($cmd[^\r\n]*)\[--shared-stash\]"), '$1'
    Test-Probe $gateway ($missing + [Environment]::NewLine + 'other --shared-stash') 'The packaged server lacks'
}
foreach ($profile in '1.14d', '3.4') {
    $service = Get-ServiceArguments $profile 'db' 'data' 'server'
    if ($service.Gateway -match '--shared-stash|--d2r') { throw 'Unexpected gateway flag' }
    $gatewayPrefix = if ($profile -eq '3.4') {
        '--profile 3.4 --server-exe "server" --data-dir "data\." '
    } else { '' }
    if (!$service.Gateway.StartsWith($gatewayPrefix + '--database "db" ')) { throw "Wrong gateway flags for $profile" }
    $expected = if ($profile -eq '3.4') { 'serve-realm --d2r --shared-stash' } else { 'serve-realm' }
    if (!$service.Server.StartsWith("$expected --data-dir ")) { throw "Wrong server flags for $profile" }
}
Test-Probe $gateway ($server.Replace('[--d2r]', '--d2r')) ''
foreach ($replacement in '', 'realm-terror-zones-v10', 'REALM-TERROR-ZONES-V1', 'realm-terror-zones-v1-old') {
    Test-Probe ($gateway.Replace('realm-terror-zones-v1', $replacement)) ($server + ' realm-terror-zones-v1') 'The packaged gateway lacks realm-terror-zones-v1'
}
Test-Probe '--database PATH' $server 'The packaged gateway lacks'
Test-Probe $gateway 'd2-server serve-realm --data-dir PATH' 'The packaged server lacks'
Test-Probe ('d2-gateway 3.4' + [Environment]::NewLine + $gateway.Replace(' or 3.4', '')) $server 'The packaged gateway lacks'
Test-Probe $gateway ($server.Replace(' [--d2r]', '')) 'The packaged server lacks'
foreach ($token in '--profile', '3.4', '--server-exe', '--data-dir') {
    Test-Probe ($gateway.Replace($token, "$token-old")) $server 'The packaged gateway lacks'
}
Test-Probe ($gateway.Replace('3.4', '3.4.1')) $server 'The packaged gateway lacks'
foreach ($token in 'serve-realm', 'serve-control', '--shared-stash', '--d2r', 'create-realm-character', 'inspect-realm-character') {
    Test-Probe $gateway ($server.Replace($token, "$token-old")) 'The packaged server lacks'
}
foreach ($component in 'd2-gateway.exe', 'd2-server.exe') {
    Test-Probe $gateway $server 'Cannot check 3.4 capabilities' -Failed $component
}
Test-Probe $gateway $server 'd2-gateway.exe --help timed out' -Timeout
Write-Output '3.4 CLI checks passed with simulated help streams only.'
