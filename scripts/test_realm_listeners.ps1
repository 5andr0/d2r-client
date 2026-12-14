# Windows PowerShell 5.1. Read only the function definition. Never run the launcher.
param([string]$Source = (Join-Path $PSScriptRoot '..\tools\package\LocalRealm.ps1'))
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$tokens = $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile((Resolve-Path -LiteralPath $Source).Path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors -join [Environment]::NewLine) }
$defs = @($ast.FindAll({ param($n)
    $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Assert-Listeners'
}, $false))
if ($defs.Count -ne 1) { throw 'Expected one Assert-Listeners definition.' }
$unsafe = $defs[0].FindAll({ param($n)
    ($n -is [Management.Automation.Language.CommandAst] -and $n.GetCommandName() -notin 'Get-CimInstance','Where-Object') -or
    ($n -is [Management.Automation.Language.InvokeMemberExpressionAst] -and
        $n.Member.Extent.Text -notin 'TryParse','ToString','Equals','GetAddressBytes')
}, $true)
if ($unsafe.Count) { throw "Unexpected operation in Assert-Listeners: $unsafe" }
. ([scriptblock]::Create($defs[0].Extent.Text))

function Get-CimInstance($Namespace, $ClassName, $OperationTimeoutSec, $Filter) {
    $script:queries++
    if ($Namespace -ne 'root/StandardCimv2' -or $ClassName -ne 'MSFT_NetTCPConnection' -or $OperationTimeoutSec -ne 5 -or
        $Filter -ne 'State = 2 AND (LocalPort = 6112 OR LocalPort = 6113 OR LocalPort = 6380 OR LocalPort = 4000)') {
        $script:badQuery = $true
        throw 'Unexpected listener query.'
    }
    if ($script:failQuery) { throw 'Synthetic CIM error.' }
    $script:fixture
}
function Listener([uint16]$Port, $ProcessId, $Address = '127.0.0.1') {
    [pscustomobject]@{ LocalPort = $Port; OwningProcess = $ProcessId; LocalAddress = $Address }
}
$cases = 0
$failures = @()
$failQuery = $false
function Case($Name, $G, $S, $Snapshot, [bool]$Accept = $false) {
    $script:cases++
    $script:fixture = $Snapshot
    $script:queries = 0
    $script:badQuery = $false
    $reason = $null
    try { Assert-Listeners $G $S } catch { $reason = $_.Exception.Message }
    if (($null -eq $reason) -ne $Accept -or $script:badQuery -or $script:queries -gt 1 -or
        ($Accept -and $script:queries -ne 1)) {
        $script:failures += "$Name (expected success=$Accept, queries=$script:queries) $reason"
    }
}

$gw = [pscustomobject]@{ Id = 101; HasExited = $false }
$hostProcess = [pscustomobject]@{ Id = 202; HasExited = $false }
$lan = '192.0.2.23'
$foreign = @((Listener 4000 ([uint32]303) $lan), (Listener 6112 ([uint32]303) $lan))
$gatewayRows = @(foreach ($p in 6112,6113,6380) { Listener $p ([uint32]101) })
$ready = $gatewayRows + (Listener 4000 ([uint32]202))
Case 'empty preflight' $null $null @() $true
Case 'gateway preflight' $null $null $foreign $true
Case 'server preflight' $gw $null ($foreign + $gatewayRows) $true
Case 'both ready' $gw $hostProcess ($ready + $foreign) $true
Case 'clean ready' $gw $hostProcess $ready $true
Case 'server down' $gw $null ($gatewayRows + $foreign) $true
Case 'both down' $null $null $foreign $true
Case 'leftover server' $gw $null ($ready + $foreign)
Case 'leftover gateway' $null $null ($gatewayRows + $foreign)
Case 'missing gateway' $gw $null $foreign
Case 'missing server' $gw $hostProcess ($gatewayRows + $foreign)
Case 'foreign server instead' $gw $hostProcess ($gatewayRows + (Listener 4000 303))
Case 'gateway on game LAN port' $gw $null ($gatewayRows + (Listener 4000 101 $lan))
Case 'LAN cannot replace loopback' $gw $hostProcess ($gatewayRows + (Listener 4000 202 $lan))
Case 'exited child' $gw ([pscustomobject]@{Id=202;HasExited=$true}) $ready
Case 'duplicate process identity' $gw $gw ($gatewayRows + (Listener 4000 101))
Case 'missing child identity' ([pscustomobject]@{HasExited=$false}) $null $gatewayRows
Case 'missing exit state' $gw ([pscustomobject]@{Id=202}) $ready
Case 'invalid exit state' $gw ([pscustomobject]@{Id=202;HasExited=$null}) $ready
Case 'zero child identity' $gw ([pscustomobject]@{Id=0;HasExited=$false}) ($gatewayRows + (Listener 4000 0))
Case 'missing PID' $null $null @([pscustomobject]@{LocalPort=4000;LocalAddress=$lan})
Case 'missing address' $null $null @([pscustomobject]@{LocalPort=4000;OwningProcess=303})
Case 'missing port' $null $null @([pscustomobject]@{LocalAddress=$lan;OwningProcess=303})
Case 'unexpected port' $null $null (Listener 9999 303 $lan)
foreach ($bad in $null,0,-1,'303','',1.5,$true,[uint32]::MaxValue) {
    Case "invalid foreign PID $bad" $gw $hostProcess ($ready + (Listener 4000 $bad $lan))
}
foreach ($p in 4000,6112,6113,6380) {
    Case "foreign LAN $p" $null $null (Listener $p 303 '10.0.0.3') $true
    Case "foreign coexistence $p" $gw $hostProcess ($ready + (Listener $p 303 '172.16.0.2')) $true
    Case "missing $p" $gw $hostProcess @($ready | Where-Object LocalPort -ne $p)
    Case "duplicate owner $p" $gw $hostProcess ($ready + @($ready | Where-Object LocalPort -eq $p))
    foreach ($childId in 101,202) {
        Case "child $childId also on LAN $p" $gw $hostProcess ($ready + (Listener $p $childId $lan))
    }
    foreach ($addr in '127.0.0.1','127.0.0.2','127.255.255.255','0.0.0.0','::','::1','::ffff:127.0.0.1',
        '::ffff:192.0.2.23','fe80::1%12','*','localhost','', $null,'0.1.2.3','224.0.0.1','255.255.255.255',
        '192.0.2.999','192.0.2','192.0.02.23','192.0.2.23 ','3221226007','0xC0000217') {
        $extra = Listener $p 303 $addr
        Case "gateway preflight $p [$addr]" $null $null ($foreign + $extra)
        Case "server preflight $p [$addr]" $gw $null ($gatewayRows + $foreign + $extra)
        Case "ready $p [$addr]" $gw $hostProcess ($ready + $foreign + $extra)
        Case "shutdown $p [$addr]" $null $null ($foreign + $extra)
    }
}
$failQuery = $true
Case 'CIM unavailable' $null $null @()
if ($failures.Count) { throw "$($failures.Count) of $cases failed: $($failures -join [Environment]::NewLine)" }
"PASS $cases synthetic cases on PowerShell $($PSVersionTable.PSVersion)"
