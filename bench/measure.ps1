#Requires -Version 7
<#
.SYNOPSIS
  E2 benchmark: installer and install size, idle memory, cold start, and CPU and
  memory under auto-read load, for one build of ModbusX (Rust/GPUI or Electron).

.DESCRIPTION
  Every figure is taken over the whole process tree (the started process and
  all its descendants, found through CIM Win32_Process.ParentProcessId).

  size  Installer bytes (-Installer file or -InstallerBytes) and the bytes of
        the install directory (-InstallDir; defaults to the exe's directory,
        or for a rust cargo build the exe alone).
  idle  Start, wait 30 s, then sample WorkingSet64 and PrivateMemorySize64
        summed over the tree once a second, 10 times; the run's value is the
        median. -Runs runs.
  cold  Time from Start-Process until MainWindowHandle != 0 and the window
        title is non-empty. -ColdRuns runs after one discarded warm-up launch;
        the median is reported. The first start after a reboot is NOT taken
        (this script never reboots) and is written as "not measured".
  load  Simulator at TCP 127.0.0.1:5502, unit 1, FC3, address 0, count 125,
        auto-read every 50 ms, log collapsed, client area 1280x800 in the
        foreground. Settle 10 s, then sample once a second for 60 s.
        CPU% = delta(tree TotalProcessorTime) / wall / logical cores * 100.
        Mean and p95 of CPU%, working set and private bytes per run.

  No run ever touches the user's own settings or a serial port:
  - rust:     MODBUSX_CONFIG points at a TCP-only config written under
              %TEMP%\modbusx-bench; the file is re-read and checked to be mode
              TCP before every launch.
  - electron: --user-data-dir points at %TEMP%\modbusx-bench\electron-ud, so
              the user's %APPDATA%\ModbusX is never read or written. The TCP
              config is put into that profile's localStorage over the
              DevTools protocol (--remote-debugging-port, load runs and the
              one-off profile setup only) and checked before Connect.

  Starting auto-read:
  - rust: a discarded discovery launch finds the Connect and Auto buttons
    through UI Automation and stores their client coordinates; measured runs
    then click them with posted WM_LBUTTONDOWN/UP messages, so UI Automation
    (AccessKit) is never activated in a measured process before sampling ends.
    After sampling, UI Automation confirms the Auto button reads "Stop".
  - electron: button.click() over the DevTools protocol, then the socket is
    closed before sampling; "Stop" is confirmed the same way afterwards.

.EXAMPLE
  ./bench/measure.ps1 -Exe target/release/modbusx-rs.exe -Label rust -Version 0.1.0 `
      -Installer dist/modbusx-rs_0.1.0_x64-setup.exe -SimScript ../main/scripts/modbus-sim.js
#>
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Label,
    [ValidateSet('auto', 'rust', 'electron')][string]$Kind = 'auto',
    [string]$Version = '',
    [int]$Runs = 3,
    [int]$ColdRuns = 5,
    [string]$OutDir = (Join-Path $PSScriptRoot 'results'),
    [ValidateSet('size', 'idle', 'cold', 'load')][string[]]$Metrics = @('size', 'idle', 'cold', 'load'),
    [string]$Installer,
    [long]$InstallerBytes = 0,
    [string]$InstallerNote = '',
    # Install directory, or a single file to count (default: the exe's directory; for rust the exe).
    [string]$InstallDir,
    # modbus-sim.js from the Electron checkout; started on 5502 when nothing listens there.
    [string]$SimScript,
    [int]$DevToolsPort = 9333
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$Exe = (Resolve-Path $Exe).Path
if ($Kind -eq 'auto') { $Kind = if ((Split-Path $Exe -Leaf) -like 'modbusx-rs*') { 'rust' } else { 'electron' } }
# A cargo build has no install directory: count the exe alone (all a packaged install adds is its uninstaller).
if (-not $InstallDir) { $InstallDir = if ($Kind -eq 'rust') { $Exe } else { Split-Path $Exe } }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$work = Join-Path $env:TEMP 'modbusx-bench'
New-Item -ItemType Directory -Force $work | Out-Null
$cores = [Environment]::ProcessorCount

$TcpConfig = [ordered]@{
    settings         = [ordered]@{ mode = 'TCP'; slaveId = 1; timeout = 1000; ipAddress = '127.0.0.1'; port = 5502
        serialPort = ''; baudRate = 115200; dataBits = 8; parity = 'none'; stopBits = 1
    }
    standardFc       = '3'; customFcValue = ''; address = '0'; addrFormat = 'DEC'; addrBase = 0; countParam = '125'
    dataFormat       = 'UINT16'; customFcMode = $false; autoReadInterval = 50; showRawLog = $false; theme = 'light'
}
$TcpJson = $TcpConfig | ConvertTo-Json -Depth 4 -Compress
$RustConfig = Join-Path $work 'rs-config.json'
$ElectronProfile = Join-Path $work 'electron-ud'

# Guarded so the script can run twice in one PowerShell session.
if (-not ('BenchWin' -as [type])) {
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class BenchWin {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hgt, uint f);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte sc, uint f, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
}
'@
}

# ---------------------------------------------------------------- helpers

# Paths in the CSVs: relative to the repo when inside it, %USERPROFILE% otherwise.
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path.TrimEnd('\') + '\'
function Hide-Home([string]$s) {
    if (-not $s) { return $s }
    if ($s.StartsWith($RepoRoot, [StringComparison]::OrdinalIgnoreCase)) { return $s.Substring($RepoRoot.Length) }
    $s.Replace($env:USERPROFILE, '%USERPROFILE%')
}

function Get-Median([double[]]$v) {
    $s = @($v | Sort-Object); $n = $s.Count
    if ($n -eq 0) { return [double]::NaN }
    if ($n % 2) { return $s[($n - 1) / 2] }
    ($s[$n / 2 - 1] + $s[$n / 2]) / 2
}

function Get-P95([double[]]$v) {
    # Nearest-rank.
    $s = @($v | Sort-Object); if ($s.Count -eq 0) { return [double]::NaN }
    $s[[Math]::Ceiling(0.95 * $s.Count) - 1]
}

function Get-Mean([double[]]$v) { ($v | Measure-Object -Average).Average }

function Get-TreeIds([int]$RootId) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId
    $kids = @{}
    foreach ($p in $all) {
        $pp = [int]$p.ParentProcessId
        if (-not $kids.ContainsKey($pp)) { $kids[$pp] = [Collections.Generic.List[int]]::new() }
        $kids[$pp].Add([int]$p.ProcessId)
    }
    $ids = [Collections.Generic.List[int]]::new(); $queue = [Collections.Generic.Queue[int]]::new()
    if ($all.ProcessId -contains $RootId) { $queue.Enqueue($RootId) }
    while ($queue.Count) {
        $id = $queue.Dequeue(); $ids.Add($id)
        # A pid can be reused by an unrelated process; guard against loops.
        if ($kids.ContainsKey($id)) { foreach ($k in $kids[$id]) { if (-not $ids.Contains($k) -and $k -ne $id) { $queue.Enqueue($k) } } }
    }
    , $ids
}

# One snapshot of the tree: per-pid CPU seconds, summed working set and private bytes.
function Get-TreeSample([int]$RootId) {
    $cpu = @{}; $ws = 0L; $priv = 0L; $n = 0
    foreach ($id in (Get-TreeIds $RootId)) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if (-not $p) { continue }
        try { $cpu[$id] = $p.TotalProcessorTime.TotalSeconds } catch { continue }
        $ws += $p.WorkingSet64; $priv += $p.PrivateMemorySize64; $n++
    }
    [pscustomobject]@{ Cpu = $cpu; Ws = $ws; Priv = $priv; Procs = $n }
}

function Stop-Tree([int]$RootId) {
    $ids = Get-TreeIds $RootId
    foreach ($id in $ids) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    $deadline = [DateTime]::Now.AddSeconds(15)
    while ([DateTime]::Now -lt $deadline) {
        if (-not ($ids | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue })) { break }
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep -Seconds 2
}

function Assert-NotRunning {
    $name = [IO.Path]::GetFileNameWithoutExtension($Exe)
    if (Get-Process -Name $name -ErrorAction SilentlyContinue) {
        throw "$name is already running; close it first so runs do not share a process."
    }
}

function Write-RustConfig {
    Set-Content -Path $RustConfig -Value ($TcpConfig | ConvertTo-Json -Depth 4) -Encoding utf8NoBOM
}

function Assert-RustConfigTcp {
    $c = Get-Content $RustConfig -Raw | ConvertFrom-Json
    if ($c.settings.mode -ne 'TCP' -or $c.settings.ipAddress -ne '127.0.0.1' -or $c.settings.port -ne 5502) {
        throw "Config $RustConfig is not TCP 127.0.0.1:5502; refusing to launch."
    }
}

function Start-App([switch]$DevTools) {
    Assert-NotRunning
    if ($Kind -eq 'rust') {
        Assert-RustConfigTcp
        # Set only for the child: restore whatever the calling shell had.
        $old = $env:MODBUSX_CONFIG
        try {
            $env:MODBUSX_CONFIG = $RustConfig
            return Start-Process -FilePath $Exe -PassThru
        } finally { $env:MODBUSX_CONFIG = $old }
    }
    $a = @("--user-data-dir=`"$ElectronProfile`"")
    if ($DevTools) { $a += "--remote-debugging-port=$DevToolsPort" }
    Start-Process -FilePath $Exe -ArgumentList $a -PassThru
}

function Wait-Window($Proc, [int]$TimeoutMs = 30000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $Proc.Refresh()
        if ($Proc.MainWindowHandle -ne [IntPtr]::Zero -and $Proc.MainWindowTitle) { return $Proc.MainWindowHandle }
        Start-Sleep -Milliseconds 5
    }
    throw "No main window from pid $($Proc.Id) within $TimeoutMs ms"
}

# Client area exactly 1280x800 physical pixels at the current position, then foreground.
function Set-Window([IntPtr]$h) {
    [void][BenchWin]::ShowWindow($h, 9)  # SW_RESTORE
    $w = New-Object BenchWin+RECT; $c = New-Object BenchWin+RECT
    [void][BenchWin]::GetWindowRect($h, [ref]$w); [void][BenchWin]::GetClientRect($h, [ref]$c)
    $dx = ($w.R - $w.L) - $c.R; $dy = ($w.B - $w.T) - $c.B
    [void][BenchWin]::SetWindowPos($h, [IntPtr]::Zero, 40, 40, 1280 + $dx, 800 + $dy, 0x0004)  # NOZORDER
    # A synthetic Alt press lets this process move the foreground.
    [BenchWin]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [BenchWin]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    [void][BenchWin]::SetForegroundWindow($h)
    Start-Sleep -Milliseconds 500
    [void][BenchWin]::GetClientRect($h, [ref]$c)
    "$($c.R)x$($c.B)"
}

function Test-Foreground([int]$RootId) {
    $fp = 0; [void][BenchWin]::GetWindowThreadProcessId([BenchWin]::GetForegroundWindow(), [ref]$fp)
    (Get-TreeIds $RootId).Contains([int]$fp)
}

function Click-Client([IntPtr]$h, [int]$x, [int]$y) {
    $l = [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))
    [void][BenchWin]::PostMessage($h, 0x0200, [IntPtr]::Zero, $l)  # WM_MOUSEMOVE
    Start-Sleep -Milliseconds 50
    [void][BenchWin]::PostMessage($h, 0x0201, [IntPtr]1, $l)       # WM_LBUTTONDOWN
    Start-Sleep -Milliseconds 50
    [void][BenchWin]::PostMessage($h, 0x0202, [IntPtr]::Zero, $l)  # WM_LBUTTONUP
}

# UI Automation (rust only, outside measured windows).
function Get-UiaButtons([IntPtr]$h) {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($h)
    $cond = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
}

function Find-RustTargets {
    $p = Start-App
    try {
        $h = Wait-Window $p
        $size = Set-Window $h
        Start-Sleep -Seconds 2
        $buttons = Get-UiaButtons $h
        $names = @($buttons | ForEach-Object { $_.Current.Name })
        if ($names -notcontains 'Expand log pane') { throw "Log pane is not collapsed (buttons: $($names -join ', '))" }
        $t = @{ size = $size }
        foreach ($name in 'Connect', 'Auto') {
            $b = $buttons | Where-Object { $_.Current.Name -eq $name } | Select-Object -First 1
            if (-not $b) { throw "No '$name' button (buttons: $($names -join ', '))" }
            $r = $b.Current.BoundingRectangle
            $pt = New-Object BenchWin+POINT; $pt.X = [int]($r.X + $r.Width / 2); $pt.Y = [int]($r.Y + $r.Height / 2)
            [void][BenchWin]::ScreenToClient($h, [ref]$pt)
            $t[$name] = $pt
        }
        $t
    } finally { Stop-Tree $p.Id }
}

# DevTools protocol (electron only).
function Invoke-Cdp([string]$Expr) {
    $j = Invoke-RestMethod "http://127.0.0.1:$DevToolsPort/json" -TimeoutSec 5
    $ws = ($j | Where-Object { $_.type -eq 'page' } | Select-Object -First 1).webSocketDebuggerUrl
    $ct = [Threading.CancellationTokenSource]::new(15000).Token
    $c = [System.Net.WebSockets.ClientWebSocket]::new()
    try {
        $c.ConnectAsync([uri]$ws, $ct).Wait()
        $msg = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Expr; returnByValue = $true; awaitPromise = $true } } |
            ConvertTo-Json -Depth 5 -Compress
        $b = [Text.Encoding]::UTF8.GetBytes($msg)
        $c.SendAsync([ArraySegment[byte]]::new($b), 'Text', $true, $ct).Wait()
        $buf = [byte[]]::new(1MB); $ms = [IO.MemoryStream]::new()
        do { $r = $c.ReceiveAsync([ArraySegment[byte]]::new($buf), $ct).Result; $ms.Write($buf, 0, $r.Count) } while (-not $r.EndOfMessage)
        $c.CloseAsync('NormalClosure', '', $ct).Wait()
    } finally { $c.Dispose() }
    ([Text.Encoding]::UTF8.GetString($ms.ToArray()) | ConvertFrom-Json).result.result.value
}

function Wait-Cdp([string]$Expr, [int]$TimeoutMs = 15000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        try { if ((Invoke-Cdp $Expr) -eq $true) { return } } catch { }
        Start-Sleep -Milliseconds 250
    }
    throw "Timed out waiting for: $Expr"
}

$JsButton = { param($text) "[...document.querySelectorAll('button')].find(b => b.textContent.trim() === '$text')" }

# Puts the TCP config into the isolated profile's localStorage and reloads.
function Set-ElectronConfig {
    Wait-Cdp "document.readyState === 'complete' && !!$(& $JsButton 'Connect')"
    $js = $TcpJson.Replace("'", "\'")
    [void](Invoke-Cdp "localStorage.setItem('modbus_debugger_config', '$js'); location.reload(); true")
    Start-Sleep -Seconds 1
    Wait-Cdp "document.readyState === 'complete' && !!$(& $JsButton 'Connect')"
    $saved = Invoke-Cdp "localStorage.getItem('modbus_debugger_config')" | ConvertFrom-Json
    $mode = Invoke-Cdp "!!$(& $JsButton 'TCP') && !$(& $JsButton 'RTU')"
    if ($saved.settings.mode -ne 'TCP' -or $saved.settings.port -ne 5502 -or $mode -ne $true) {
        throw 'Electron profile is not in TCP mode on 5502; refusing to connect.'
    }
}

function Prepare-ElectronProfile {
    $p = Start-App -DevTools
    try { [void](Wait-Window $p); Set-ElectronConfig } finally { Stop-Tree $p.Id }
}

function Start-Simulator {
    if (Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort 5502 -State Listen -ErrorAction SilentlyContinue) { return $null }
    if (-not $SimScript) { throw 'Nothing listens on 127.0.0.1:5502; pass -SimScript path\to\modbus-sim.js' }
    $p = Start-Process node -ArgumentList "`"$((Resolve-Path $SimScript).Path)`"", '5502', '200' -PassThru -WindowStyle Hidden
    for ($i = 0; $i -lt 50; $i++) {
        if (Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort 5502 -State Listen -ErrorAction SilentlyContinue) { return $p }
        Start-Sleep -Milliseconds 100
    }
    throw 'Simulator did not start listening on 5502'
}

function Test-SimConnection([int]$RootId) {
    $ids = Get-TreeIds $RootId
    [bool](Get-NetTCPConnection -RemotePort 5502 -State Established -ErrorAction SilentlyContinue |
            Where-Object { $ids.Contains([int]$_.OwningProcess) })
}

function Get-DirBytes([string]$d) { (Get-ChildItem $d -Recurse -File -Force | Measure-Object Length -Sum).Sum -as [long] }

$summary = [Collections.Generic.List[object]]::new()
function Add-Summary($metric, $run, $value, $unit, $note = '') {
    $summary.Add([pscustomobject]@{ label = $Label; version = $Version; group = $script:group; metric = $metric; run = $run; value = $value; unit = $unit; note = $note })
}

# ---------------------------------------------------------------- environment

# LockApp or LogonUI here means the session is locked: no app window can be foreground.
function Get-ForegroundName {
    $fp = 0; [void][BenchWin]::GetWindowThreadProcessId([BenchWin]::GetForegroundWindow(), [ref]$fp)
    (Get-Process -Id $fp -ErrorAction SilentlyContinue).ProcessName
}

$cs = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$scheme = (powercfg /getactivescheme) -replace '^.*\((.*)\)\s*$', '$1'
$envRows = [ordered]@{
    label           = $Label
    kind            = $Kind
    version         = $Version
    exe             = Hide-Home $Exe
    machine         = "$($cs.Manufacturer) $($cs.Model)".Trim()
    cpu             = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
    logical_cores   = $cores
    ram_gb          = [Math]::Round($cs.TotalPhysicalMemory / 1GB, 1)
    gpu             = ((Get-CimInstance Win32_VideoController).Name -join '; ')
    os              = "$($os.Caption) $($os.Version)"
    power_plan      = $scheme
    display_scaling = "{0}%" -f ([BenchWin]::GetDpiForSystem() * 100 / 96)
    foreground_app  = $(Get-ForegroundName)
    measured_at     = (Get-Date).ToString('yyyy-MM-dd HH:mm')
}
$envRows | ForEach-Object { $_.GetEnumerator() | ForEach-Object { [pscustomobject]@{ key = $_.Key; value = $_.Value } } } |
    Export-Csv (Join-Path $OutDir "$Label-env.csv") -NoTypeInformation -Encoding utf8NoBOM

if ($Kind -eq 'rust') { Write-RustConfig } else { New-Item -ItemType Directory -Force $ElectronProfile | Out-Null }

# ---------------------------------------------------------------- size

if ('size' -in $Metrics) {
    $script:group = 'size'
    $rows = @()
    if ($Installer) {
        $f = Get-Item $Installer
        $rows += [pscustomobject]@{ item = 'installer'; name = $f.Name; bytes = $f.Length; note = $InstallerNote }
    } elseif ($InstallerBytes) {
        $rows += [pscustomobject]@{ item = 'installer'; name = ''; bytes = $InstallerBytes; note = $InstallerNote }
    } else {
        $rows += [pscustomobject]@{ item = 'installer'; name = ''; bytes = ''; note = 'not measured' }
    }
    $rows += [pscustomobject]@{ item = 'install_dir'; name = Hide-Home $InstallDir; bytes = (Get-DirBytes $InstallDir); note = '' }
    $rows | Export-Csv (Join-Path $OutDir "$Label-size.csv") -NoTypeInformation -Encoding utf8NoBOM
    foreach ($r in $rows) { Add-Summary $r.item 'all' $r.bytes 'bytes' $r.note }
    $rows | Format-Table | Out-String | Write-Host
}

if ($Kind -eq 'electron' -and ($Metrics | Where-Object { $_ -ne 'size' })) {
    Write-Host 'Preparing isolated Electron profile (TCP config)...'
    Prepare-ElectronProfile
}

# ---------------------------------------------------------------- idle

if ('idle' -in $Metrics) {
    $script:group = 'idle'
    $rows = [Collections.Generic.List[object]]::new()
    for ($run = 1; $run -le $Runs; $run++) {
        $p = Start-App
        try {
            [void](Wait-Window $p)
            Start-Sleep -Seconds 30
            for ($i = 1; $i -le 10; $i++) {
                $s = Get-TreeSample $p.Id
                $rows.Add([pscustomobject]@{ run = $run; sample = $i; ws_bytes = $s.Ws; private_bytes = $s.Priv; procs = $s.Procs })
                Start-Sleep -Milliseconds 1000
            }
        } finally { Stop-Tree $p.Id }
        $r = $rows | Where-Object run -eq $run
        Add-Summary 'idle_ws' $run (Get-Median $r.ws_bytes) 'bytes' 'median of 10'
        Add-Summary 'idle_private' $run (Get-Median $r.private_bytes) 'bytes' 'median of 10'
        Write-Host ("idle run {0}: ws {1:N1} MB, private {2:N1} MB" -f $run, ((Get-Median $r.ws_bytes) / 1MB), ((Get-Median $r.private_bytes) / 1MB))
    }
    $rows | Export-Csv (Join-Path $OutDir "$Label-idle.csv") -NoTypeInformation -Encoding utf8NoBOM
    $per = $summary | Where-Object { $_.metric -eq 'idle_ws' -and $_.run -ne 'median' }
    Add-Summary 'idle_ws' 'median' (Get-Median $per.value) 'bytes' 'median of runs'
    $per = $summary | Where-Object { $_.metric -eq 'idle_private' -and $_.run -ne 'median' }
    Add-Summary 'idle_private' 'median' (Get-Median $per.value) 'bytes' 'median of runs'
}

# ---------------------------------------------------------------- cold start

if ('cold' -in $Metrics) {
    $script:group = 'cold'
    $rows = [Collections.Generic.List[object]]::new()
    # Warm-up launch, discarded: the measured runs are warm-cache starts.
    $p = Start-App; try { [void](Wait-Window $p) } finally { Stop-Tree $p.Id }
    for ($run = 1; $run -le $ColdRuns; $run++) {
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $p = Start-App
        try {
            [void](Wait-Window $p)
            $ms = $sw.Elapsed.TotalMilliseconds
        } finally { Stop-Tree $p.Id }
        $rows.Add([pscustomobject]@{ run = $run; ms = [Math]::Round($ms, 1); note = 'warm file cache' })
        Write-Host ("cold run {0}: {1:N0} ms" -f $run, $ms)
    }
    $rows.Add([pscustomobject]@{ run = 'first_after_reboot'; ms = ''; note = 'not measured: no reboot during the session' })
    $rows | Export-Csv (Join-Path $OutDir "$Label-cold.csv") -NoTypeInformation -Encoding utf8NoBOM
    Add-Summary 'cold_start' 'median' (Get-Median ($rows | Where-Object { $_.run -is [int] }).ms) 'ms' "median of $ColdRuns"
    Add-Summary 'cold_start_first_after_reboot' 'all' '' 'ms' 'not measured'
}

# ---------------------------------------------------------------- load

if ('load' -in $Metrics) {
    $script:group = 'load'
    $sim = Start-Simulator
    try {
        $targets = if ($Kind -eq 'rust') { Find-RustTargets } else { $null }
        $rows = [Collections.Generic.List[object]]::new()
        for ($run = 1; $run -le $Runs; $run++) {
            $p = Start-App -DevTools:($Kind -eq 'electron')
            try {
                $h = Wait-Window $p
                $client = Set-Window $h
                Start-Sleep -Seconds 2
                if ($Kind -eq 'rust') {
                    Click-Client $h $targets.Connect.X $targets.Connect.Y
                    $deadline = [DateTime]::Now.AddSeconds(10)
                    while (-not (Test-SimConnection $p.Id)) {
                        if ([DateTime]::Now -gt $deadline) { throw 'Rust app did not connect to the simulator' }
                        Start-Sleep -Milliseconds 200
                    }
                    Start-Sleep -Milliseconds 500
                    Click-Client $h $targets.Auto.X $targets.Auto.Y
                } else {
                    Set-ElectronConfig
                    $collapsed = Invoke-Cdp "!!document.querySelector('[aria-label=`"Expand log pane`"]')"
                    if ($collapsed -ne $true) { throw 'Electron log pane is not collapsed' }
                    [void](Invoke-Cdp "$(& $JsButton 'Connect').click(); true")
                    Wait-Cdp "!!$(& $JsButton 'Disconnect')"
                    [void](Invoke-Cdp "$(& $JsButton 'Auto').click(); true")
                    Wait-Cdp "!!$(& $JsButton 'Stop')"
                    # Re-assert the foreground after the reload.
                    $client = Set-Window $h
                }
                Start-Sleep -Seconds 10
                $prev = Get-TreeSample $p.Id; $sw = [Diagnostics.Stopwatch]::StartNew(); $last = 0.0
                for ($i = 1; $i -le 60; $i++) {
                    Start-Sleep -Milliseconds ([Math]::Max(0, 1000 * $i - $sw.ElapsedMilliseconds))
                    $cur = Get-TreeSample $p.Id; $now = $sw.Elapsed.TotalSeconds
                    $d = 0.0
                    # A pid new in this interval is skipped: its whole lifetime would be counted.
                    foreach ($k in $cur.Cpu.Keys) { if ($prev.Cpu.ContainsKey($k)) { $d += $cur.Cpu[$k] - $prev.Cpu[$k] } }
                    $pct = 100.0 * $d / ($now - $last) / $cores
                    $rows.Add([pscustomobject]@{ run = $run; sample = $i; t_s = [Math]::Round($now, 3); cpu_pct = [Math]::Round($pct, 3)
                            ws_bytes = $cur.Ws; private_bytes = $cur.Priv; procs = $cur.Procs; foreground = (Test-Foreground $p.Id)
                        })
                    $prev = $cur; $last = $now
                }
                # Confirm auto-read was running through the whole window.
                $running = if ($Kind -eq 'rust') {
                    [bool](Get-UiaButtons $h | Where-Object { $_.Current.Name -eq 'Stop' })
                } else { (Invoke-Cdp "!!$(& $JsButton 'Stop')") -eq $true }
                $connected = Test-SimConnection $p.Id
                if (-not ($running -and $connected)) { throw "Run ${run}: auto-read running=$running connected=$connected" }
            } finally { Stop-Tree $p.Id }
            $r = $rows | Where-Object run -eq $run
            $fg = @($r | Where-Object foreground).Count
            $note = "client $client; foreground $fg/60"
            Add-Summary 'load_cpu_mean' $run (Get-Mean $r.cpu_pct) '%' $note
            Add-Summary 'load_cpu_p95' $run (Get-P95 $r.cpu_pct) '%' $note
            Add-Summary 'load_ws_mean' $run (Get-Mean $r.ws_bytes) 'bytes' $note
            Add-Summary 'load_ws_p95' $run (Get-P95 $r.ws_bytes) 'bytes' $note
            Add-Summary 'load_private_mean' $run (Get-Mean $r.private_bytes) 'bytes' $note
            Add-Summary 'load_private_p95' $run (Get-P95 $r.private_bytes) 'bytes' $note
            Write-Host ("load run {0}: cpu mean {1:N2}% p95 {2:N2}%, ws mean {3:N1} MB ({4})" -f $run,
                (Get-Mean $r.cpu_pct), (Get-P95 $r.cpu_pct), ((Get-Mean $r.ws_bytes) / 1MB), $note)
        }
        $rows | Export-Csv (Join-Path $OutDir "$Label-load.csv") -NoTypeInformation -Encoding utf8NoBOM
        foreach ($m in 'load_cpu_mean', 'load_cpu_p95', 'load_ws_mean', 'load_ws_p95', 'load_private_mean', 'load_private_p95') {
            $per = $summary | Where-Object { $_.metric -eq $m -and $_.run -ne 'median' }
            Add-Summary $m 'median' (Get-Median $per.value) $per[0].unit 'median of runs'
        }
    } finally {
        if ($sim) { Stop-Process -Id $sim.Id -Force -ErrorAction SilentlyContinue }
    }
}

# Re-running some metrics replaces only their rows in the summary.
$summaryPath = Join-Path $OutDir "$Label-summary.csv"
$kept = if (Test-Path $summaryPath) { @(Import-Csv $summaryPath | Where-Object { $_.group -notin $Metrics }) } else { @() }
@($kept) + @($summary) | Sort-Object { @('size', 'idle', 'cold', 'load').IndexOf($_.group) } -Stable |
    Export-Csv $summaryPath -NoTypeInformation -Encoding utf8NoBOM
$summary | Where-Object { $_.run -in 'median', 'all' } | Format-Table metric, value, unit, note | Out-String | Write-Host
