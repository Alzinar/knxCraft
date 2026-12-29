<#
Simulated KNXnet/IP tunnelling interface (UDP, tunnelling v1) for Windows PowerShell 5.1.

Records every KNXnet/IP frame a client (ETS or KnxCraft) sends, as JSON lines.
There is no bus behind it: L_Data.req is confirmed locally and never forwarded.
Datagrams from other computers are dropped, and replies only go to this computer.
Not implemented: multicast discovery, TCP, KNX Secure, bus monitor, simulated bus devices.
#>
param(
    [string]$ListenAddress = '127.0.0.1',
    [int]$Port = 3671,
    [string]$LogFile = '',
    [int]$DurationSeconds = 0   # 0 = until Ctrl+C
)
$ErrorActionPreference = 'Stop'

$InterfaceAddress = 0xFFFA      # 15.15.250
$TunnelAddress = 0xFFFB         # 15.15.251
$DeviceName = 'KnxCraft Simulator'

if (-not $LogFile) {
    $LogFile = Join-Path $PSScriptRoot ('captures\capture-{0:yyyyMMdd-HHmmss}.jsonl' -f (Get-Date))
}
$LogFile = [IO.Path]::GetFullPath($LogFile)
[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($LogFile))
$log = New-Object IO.StreamWriter($LogFile, $true, (New-Object Text.UTF8Encoding($false)))
$log.AutoFlush = $true

$localIps = @('127.0.0.1') + @([Net.Dns]::GetHostAddresses([Net.Dns]::GetHostName()) |
    Where-Object { $_.AddressFamily -eq 'InterNetwork' } | ForEach-Object { $_.ToString() })
if ($localIps -notcontains $ListenAddress) { throw "ListenAddress must be an IPv4 address of this computer: $ListenAddress" }

$ServiceNames = @{
    0x0201='SEARCH_REQUEST'; 0x0202='SEARCH_RESPONSE'; 0x0203='DESCRIPTION_REQUEST'; 0x0204='DESCRIPTION_RESPONSE'
    0x0205='CONNECT_REQUEST'; 0x0206='CONNECT_RESPONSE'; 0x0207='CONNECTIONSTATE_REQUEST'; 0x0208='CONNECTIONSTATE_RESPONSE'
    0x0209='DISCONNECT_REQUEST'; 0x020A='DISCONNECT_RESPONSE'; 0x020B='SEARCH_REQUEST_EXTENDED'; 0x020C='SEARCH_RESPONSE_EXTENDED'
    0x0310='DEVICE_CONFIGURATION_REQUEST'; 0x0311='DEVICE_CONFIGURATION_ACK'
    0x0420='TUNNELLING_REQUEST'; 0x0421='TUNNELLING_ACK'
}

function Get-U16([byte[]]$b, [int]$i) { ([int]$b[$i] -shl 8) -bor [int]$b[$i + 1] }
function ConvertTo-Hex([byte[]]$b) { [BitConverter]::ToString($b).Replace('-', ' ') }
function Format-Individual([int]$a) { '{0}.{1}.{2}' -f ($a -shr 12), (($a -shr 8) -band 15), ($a -band 255) }
function Format-Group([int]$a) { '{0}/{1}/{2}' -f ($a -shr 11), (($a -shr 8) -band 7), ($a -band 255) }

function Get-CemiInfo([byte[]]$c) {
    if ($c.Length -lt 2) { return $null }
    $names = @{ 0x11='L_Data.req'; 0x2E='L_Data.con'; 0x29='L_Data.ind'; 0xFC='M_PropRead.req'; 0xFB='M_PropRead.con'
                0xF6='M_PropWrite.req'; 0xF5='M_PropWrite.con'; 0xF1='M_Reset.req' }
    $info = [ordered]@{ message = $names[[int]$c[0]] }
    if (-not $info.message) { $info.message = '0x{0:X2}' -f $c[0] }
    if (@(0x11, 0x2E, 0x29) -contains [int]$c[0]) {
        $o = 2 + [int]$c[1]
        if ($c.Length -ge $o + 8) {
            $dst = Get-U16 $c ($o + 4)
            $info.source = Format-Individual (Get-U16 $c ($o + 2))
            if ($c[$o + 1] -band 0x80) { $info.group = Format-Group $dst } else { $info.device = Format-Individual $dst }
            $info.length = [int]$c[$o + 6]
            $info.tpdu = ConvertTo-Hex ([byte[]]$c[($o + 7)..($c.Length - 1)])
        }
    } elseif ($c.Length -ge 7) {
        $info.objectType = Get-U16 $c 1; $info.objectInstance = [int]$c[3]; $info.property = [int]$c[4]
    }
    $info
}

function Write-Frame([string]$direction, $endpoint, [byte[]]$frame, [string]$note) {
    $entry = [ordered]@{ time = (Get-Date).ToString('o'); direction = $direction; peer = "$endpoint" }
    if ($frame.Length -ge 6) {
        $svc = Get-U16 $frame 2
        $entry.service = $ServiceNames[$svc]
        if (-not $entry.service) { $entry.service = '0x{0:X4}' -f $svc }
        if (@(0x0310, 0x0420) -contains $svc -and $frame.Length -gt 11) {
            $entry.cemi = Get-CemiInfo ([byte[]]$frame[10..($frame.Length - 1)])
        }
    }
    if ($note) { $entry.note = $note }
    $entry.hex = ConvertTo-Hex $frame
    $log.WriteLine((ConvertTo-Json $entry -Compress -Depth 4))
    Write-Host ('{0} {1,-5} {2} {3}' -f (Get-Date -Format 'HH:mm:ss.fff'), $direction, $entry.service, $note)
}

function Send-Frame([int]$service, [byte[]]$body, $endpoint) {
    $len = 6 + $body.Length
    [byte[]]$frame = [byte[]](6, 0x10, ($service -shr 8), ($service -band 255), ($len -shr 8), ($len -band 255)) + $body
    [void]$sock.SendTo($frame, $endpoint)
    Write-Frame 'sent' $endpoint $frame ''
}

# HPAI -> endpoint. 0.0.0.0/port 0 (NAT mode) and foreign addresses fall back to the sender.
function Get-Endpoint([byte[]]$f, [int]$i, $sender) {
    if ($f.Length -lt $i + 8 -or $f[$i] -ne 8 -or $f[$i + 1] -ne 1) { return $sender }
    $ip = '{0}.{1}.{2}.{3}' -f $f[$i + 2], $f[$i + 3], $f[$i + 4], $f[$i + 5]
    $p = Get-U16 $f ($i + 6)
    if ($p -eq 0 -or $localIps -notcontains $ip) { return $sender }
    New-Object Net.IPEndPoint([Net.IPAddress]::Parse($ip), $p)
}

[byte[]]$hpai = [byte[]](8, 1) + [Net.IPAddress]::Parse($ListenAddress).GetAddressBytes() + [byte[]](($Port -shr 8), ($Port -band 255))
$nameBytes = New-Object byte[] 30
$ascii = [Text.Encoding]::ASCII.GetBytes($DeviceName)
[Array]::Copy($ascii, $nameBytes, $ascii.Length)
# Device info: TP medium, serial 00FA00000001, multicast 224.0.23.12, locally administered MAC
[byte[]]$dibs = [byte[]](0x36, 1, 2, 0, ($InterfaceAddress -shr 8), ($InterfaceAddress -band 255), 0, 0,
    0, 0xFA, 0, 0, 0, 1, 224, 0, 23, 12, 2, 0, 0, 0, 0, 1) + $nameBytes +
    [byte[]](8, 2, 2, 1, 3, 1, 4, 1)     # service families: core, device management, tunnelling (v1)

$channels = @{}

function Get-FreeChannel { foreach ($n in 1..255) { if (-not $channels.ContainsKey($n)) { return $n } } }

function Invoke-Connect([byte[]]$f, $sender) {
    $control = Get-Endpoint $f 6 $sender
    $type = if ($f.Length -ge 24) { [int]$f[23] } else { 0 }
    $status = 0
    if (@(3, 4) -notcontains $type) { $status = 0x22 }                                          # connection type
    elseif ($type -eq 4 -and ($f.Length -lt 26 -or $f[24] -ne 2)) { $status = 0x29 }            # tunnelling layer
    elseif ($type -eq 4 -and @($channels.Values | Where-Object { $_.Type -eq 4 }).Count) { $status = 0x24 }  # no more connections
    if ($status) { Send-Frame 0x0206 ([byte[]](0, $status)) $control; return }
    $id = Get-FreeChannel
    $channels[$id] = @{ Type = $type; Control = $control; Data = (Get-Endpoint $f 14 $sender); Rx = 0; Tx = 0; Seen = (Get-Date) }
    [byte[]]$crd = if ($type -eq 4) { 4, 4, ($TunnelAddress -shr 8), ($TunnelAddress -band 255) } else { 2, 3 }
    Send-Frame 0x0206 ([byte[]]([byte[]]($id, 0) + $hpai + $crd)) $control
}

function Send-Cemi([int]$id, [int]$service, [byte[]]$cemi) {
    $ch = $channels[$id]
    Send-Frame $service ([byte[]]([byte[]](4, $id, $ch.Tx, 0) + $cemi)) $ch.Data
    $ch.Tx = ($ch.Tx + 1) -band 255
}

function Get-PropertyAnswer([byte[]]$c) {
    if ($c.Length -lt 7) { return $null }
    $type = Get-U16 $c 1; $prop = [int]$c[4]
    [byte[]]$value = @()
    if ($type -eq 0 -and $prop -eq 83) { $value = 0x07, 0xB0 }                                             # mask version 07B0
    elseif ($type -eq 0 -and $prop -eq 56) { $value = 0, 15 }                                              # max APDU length
    elseif ($type -eq 0 -and $prop -eq 57) { $value = , [byte]($InterfaceAddress -shr 8) }                 # subnet address
    elseif ($type -eq 0 -and $prop -eq 58) { $value = , [byte]($InterfaceAddress -band 255) }              # device address
    elseif ($type -eq 0 -and $prop -eq 11) { $value = 0, 0xFA, 0, 0, 0, 1 }                                # serial number
    elseif ($type -eq 11 -and $prop -eq 52) { $value = [byte]($InterfaceAddress -shr 8), [byte]($InterfaceAddress -band 255) }
    [byte[]]$answer = $c[0..6]
    $answer[0] = if ($c[0] -eq 0xFC) { 0xFB } else { 0xF5 }
    if ($c[0] -eq 0xFC -and $value.Length) { return , ([byte[]]($answer + $value)) }
    $answer[5] = $answer[5] -band 0x0F                                                                     # zero elements = error
    $code = if ($c[0] -eq 0xFC) { 7 } else { 5 }                                                           # void DP / read only
    , ([byte[]]($answer + [byte]$code))
}

function Invoke-Data([byte[]]$f, [int]$service, $sender) {
    if ($f.Length -lt 11) { return }
    $id = [int]$f[7]; $seq = [int]$f[8]
    $type = if ($service -eq 0x0420) { 4 } else { 3 }
    if (-not $channels.ContainsKey($id) -or $channels[$id].Type -ne $type) {
        Send-Frame ($service + 1) ([byte[]](4, $id, $seq, 0x21)) $sender; return
    }
    $ch = $channels[$id]; $ch.Seen = Get-Date
    if ($seq -eq (($ch.Rx + 255) -band 255)) { Send-Frame ($service + 1) ([byte[]](4, $id, $seq, 0)) $ch.Data; return }  # repeat
    if ($seq -ne $ch.Rx) { return }
    Send-Frame ($service + 1) ([byte[]](4, $id, $seq, 0)) $ch.Data
    $ch.Rx = ($ch.Rx + 1) -band 255
    [byte[]]$cemi = $f[10..($f.Length - 1)]
    if ($service -eq 0x0420 -and $cemi[0] -eq 0x11 -and $cemi.Length -ge 10 + $cemi[1]) {
        $o = 2 + [int]$cemi[1]
        $cemi[0] = 0x2E
        $cemi[$o] = $cemi[$o] -band 0xFE                                                                   # confirm: no error
        if ((Get-U16 $cemi ($o + 2)) -eq 0) { $cemi[$o + 2] = $TunnelAddress -shr 8; $cemi[$o + 3] = $TunnelAddress -band 255 }
        Send-Cemi $id $service $cemi
    } elseif ($service -eq 0x0310 -and @(0xFC, 0xF6) -contains [int]$cemi[0]) {
        $answer = Get-PropertyAnswer $cemi
        if ($answer) { Send-Cemi $id $service $answer }
    }
}

function Invoke-Frame([byte[]]$f, $sender) {
    switch (Get-U16 $f 2) {
        0x0201 { Send-Frame 0x0202 ([byte[]]($hpai + $dibs)) (Get-Endpoint $f 6 $sender) }
        0x020B { Send-Frame 0x020C ([byte[]]($hpai + $dibs)) (Get-Endpoint $f 6 $sender) }
        0x0203 { Send-Frame 0x0204 $dibs (Get-Endpoint $f 6 $sender) }
        0x0205 { Invoke-Connect $f $sender }
        0x0207 {
            if ($f.Length -lt 8) { break }
            $id = [int]$f[6]; $status = 0x21
            if ($channels.ContainsKey($id)) { $status = 0; $channels[$id].Seen = Get-Date }
            Send-Frame 0x0208 ([byte[]]($id, $status)) (Get-Endpoint $f 8 $sender)
        }
        0x0209 {
            if ($f.Length -lt 8) { break }
            $id = [int]$f[6]; $status = 0x21
            if ($channels.ContainsKey($id)) { $status = 0; $channels.Remove($id) }
            Send-Frame 0x020A ([byte[]]($id, $status)) (Get-Endpoint $f 8 $sender)
        }
        0x0310 { Invoke-Data $f 0x0310 $sender }
        0x0420 { Invoke-Data $f 0x0420 $sender }
    }
}

$sock = New-Object Net.Sockets.Socket('InterNetwork', 'Dgram', 'Udp')
try {
    $sock.ExclusiveAddressUse = $true
    [void]$sock.IOControl(-1744830452, [byte[]](0, 0, 0, 0), $null)   # ignore ICMP port-unreachable resets
    $sock.Bind((New-Object Net.IPEndPoint([Net.IPAddress]::Parse($ListenAddress), $Port)))
    Write-Host "Listening on ${ListenAddress}:$Port, log: $LogFile"
    $end = if ($DurationSeconds) { (Get-Date).AddSeconds($DurationSeconds) } else { [DateTime]::MaxValue }
    $buffer = New-Object byte[] 2048
    while ((Get-Date) -lt $end) {
        foreach ($id in @($channels.Keys)) {
            if (((Get-Date) - $channels[$id].Seen).TotalSeconds -gt 120) { $channels.Remove($id) }
        }
        if (-not $sock.Poll(200000, 'SelectRead')) { continue }
        [Net.EndPoint]$sender = New-Object Net.IPEndPoint([Net.IPAddress]::Any, 0)
        $n = $sock.ReceiveFrom($buffer, [ref]$sender)
        if ($n -eq 0) { continue }
        [byte[]]$frame = $buffer[0..($n - 1)]
        if ($localIps -notcontains $sender.Address.ToString()) { Write-Frame 'drop' $sender $frame 'not from this computer'; continue }
        if ($n -lt 6 -or $frame[0] -ne 6 -or $frame[1] -ne 0x10 -or (Get-U16 $frame 4) -ne $n) {
            Write-Frame 'drop' $sender $frame 'invalid header'; continue
        }
        Write-Frame 'recv' $sender $frame ''
        try { Invoke-Frame $frame $sender } catch { Write-Host "ERROR: $_"; $log.WriteLine((ConvertTo-Json @{ error = "$_" } -Compress)) }
    }
} finally {
    $sock.Close()
    $log.Close()
}
