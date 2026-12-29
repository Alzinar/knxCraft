# Runs the simulator on a spare loopback port and checks its answers byte by byte.
$ErrorActionPreference = 'Stop'
$port = 36711
$logFile = Join-Path ([IO.Path]::GetTempPath()) ("knxip-sim-test-{0}.jsonl" -f [Guid]::NewGuid())
$script:failed = 0

$job = Start-Job -ArgumentList (Join-Path $PSScriptRoot 'knxip-sim.ps1'), $port, $logFile -ScriptBlock {
    param($path, $port, $log)
    & ([scriptblock]::Create([IO.File]::ReadAllText($path))) -Port $port -LogFile $log -DurationSeconds 25
}
$udp = New-Object Net.Sockets.UdpClient('127.0.0.1', 0)
if (-not $udp) { throw 'no client socket' }
$udp.Client.ReceiveTimeout = 3000
$server = New-Object Net.IPEndPoint([Net.IPAddress]::Loopback, $port)

function Send-Hex([string]$hex) {
    [byte[]]$b = $hex.Trim() -split '\s+' | ForEach-Object { [Convert]::ToByte($_, 16) }
    [void]$udp.Client.SendTo($b, $server)
}
function Receive-Hex {
    $buffer = New-Object byte[] 2048
    try { $n = $udp.Client.Receive($buffer) } catch { return '(no answer)' }
    [BitConverter]::ToString($buffer, 0, $n).Replace('-', ' ')
}
function Assert-Answer([string]$name, [string]$expected) {
    $actual = Receive-Hex
    if ($actual -like $expected) { "ok    $name" } else { $script:failed++; "FAIL  $name`n  expected $expected`n  actual   $actual" }
}

try {
    $deadline = (Get-Date).AddSeconds(15)
    while (-not (Get-NetUDPEndpoint -LocalPort $port -ErrorAction SilentlyContinue)) {
        if ((Get-Date) -gt $deadline) { throw "simulator did not start: $(Receive-Job $job 2>&1 | Out-String)" }
        Start-Sleep -Milliseconds 200
    }
    $nat = '08 01 00 00 00 00 00 00'
    Send-Hex "06 10 02 03 00 0E $nat"
    Assert-Answer 'description' '06 10 02 04 00 44 36 01 02 00 FF FA*08 02 02 01 03 01 04 01'
    Send-Hex "06 10 02 05 00 1A $nat $nat 04 04 80 00"
    Assert-Answer 'bus monitor layer refused' '06 10 02 06 00 08 00 29'
    Send-Hex "06 10 02 05 00 1A $nat $nat 04 04 02 00"
    Assert-Answer 'tunnel connect' '06 10 02 06 00 14 01 00 08 01 7F 00 00 01 8F 67 04 04 FF FB'
    Send-Hex "06 10 02 05 00 1A $nat $nat 04 04 02 00"
    Assert-Answer 'second tunnel refused' '06 10 02 06 00 08 00 24'
    # GroupValueWrite 1 to 1/2/3
    $write = '06 10 04 20 00 15 04 01 00 00 11 00 BC E0 00 00 0A 03 01 00 81'
    Send-Hex $write
    Assert-Answer 'group write acknowledged' '06 10 04 21 00 0A 04 01 00 00'
    Assert-Answer 'group write confirmed' '06 10 04 20 00 15 04 01 00 00 2E 00 BC E0 FF FB 0A 03 01 00 81'
    Send-Hex '06 10 04 21 00 0A 04 01 00 00'
    Send-Hex $write
    Assert-Answer 'repeat only acknowledged' '06 10 04 21 00 0A 04 01 00 00'
    Send-Hex "06 10 02 07 00 10 01 00 $nat"
    Assert-Answer 'connection state (no second confirm before it)' '06 10 02 08 00 08 01 00'
    Send-Hex "06 10 02 05 00 18 $nat $nat 02 03"
    Assert-Answer 'management connect' '06 10 02 06 00 12 02 00 08 01 7F 00 00 01 8F 67 02 03'
    Send-Hex '06 10 03 10 00 11 04 02 00 00 FC 00 00 01 53 10 01'
    Assert-Answer 'property read acknowledged' '06 10 03 11 00 0A 04 02 00 00'
    Assert-Answer 'mask version' '06 10 03 10 00 13 04 02 00 00 FB 00 00 01 53 10 01 07 B0'
    Send-Hex '06 10 03 10 00 11 04 02 01 00 FC 00 00 01 C8 10 01'
    Assert-Answer 'unknown property acknowledged' '06 10 03 11 00 0A 04 02 01 00'
    Assert-Answer 'unknown property refused' '06 10 03 10 00 12 04 02 01 00 FB 00 00 01 C8 00 01 07'
    Send-Hex "06 10 02 09 00 10 01 00 $nat"
    Assert-Answer 'disconnect' '06 10 02 0A 00 08 01 00'
    Send-Hex "06 10 02 07 00 10 01 00 $nat"
    Assert-Answer 'closed channel unknown' '06 10 02 08 00 08 01 21'

    $endpoints = @(Get-NetUDPEndpoint -LocalPort $port)
    if ($endpoints.Count -eq 1 -and $endpoints[0].LocalAddress -eq '127.0.0.1') { 'ok    bound to 127.0.0.1 only' } else { $script:failed++; 'FAIL  binding' }
} finally {
    Stop-Job $job
    $jobOutput = Receive-Job $job 2>&1 | Out-String
    Remove-Job $job -Force
    $udp.Close()
}
$entries = @(Get-Content $logFile | ForEach-Object { ConvertFrom-Json $_ })
$logged = @($entries | Where-Object { $_.direction -eq 'recv' -and $_.cemi.group -eq '1/2/3' })
if ($logged.Count -eq 2 -and $logged[0].hex -eq $write) { 'ok    group write recorded in log' } else { $script:failed++; 'FAIL  log' }
if ($entries | Where-Object { $_.error }) { $script:failed++; 'FAIL  simulator logged an error' }
Remove-Item $logFile
if ($script:failed) { "$($script:failed) check(s) failed"; $jobOutput; exit 1 }
'all checks passed'
