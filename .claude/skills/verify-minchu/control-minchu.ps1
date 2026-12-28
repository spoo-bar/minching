# Drives a real Minchu window with real key presses and clicks, one command per call.
# Usage and rules: SKILL.md beside this file. ASCII only, because Windows PowerShell 5.1
# reads a file without a byte order mark as ANSI.
param(
    [Parameter(Position = 0)][string]$Command = 'help',
    [Parameter(Position = 1, ValueFromRemainingArguments = $true)][string[]]$Rest = @(),
    [string]$Name = 'run',
    [string]$Exe,
    [string]$Arguments,
    [string]$Match,
    [switch]$Empty,
    [switch]$Keep,
    [switch]$Global,
    [switch]$Control,
    [switch]$Double,
    [switch]$FromWindow
)
$ErrorActionPreference = 'Stop'
$patience = 10
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
$root = Join-Path $target 'verify-minchu'
$scratch = Join-Path $root 'scratch'
$notes = Join-Path $scratch 'notes'
$state = Join-Path $scratch 'state'
$runFile = Join-Path $scratch 'run.json'
$utf8 = New-Object System.Text.UTF8Encoding $false

# The last note is the newest one, so Minchu opens it first.
$seed = @(
    @('2020-01-01.md', "# First day"),
    @('2020-01-05.md', "# Second day"),
    @('Flour.md', "# Flour`n#baking #balcony"),
    @('Bread.md', "# Bread`nRye flour #baking"),
    @('Plan.md', "# Plan`nBuy [[shopping]], then [[Soup: hot]]"),
    @('Shopping.md', "# Shopping`n- [ ] milk`n[ ] eggs")
)

if (-not ('MinchuVerify.Native' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
namespace MinchuVerify {
    public static class Native {
        [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
        [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
        [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
        [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
        [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
        [StructLayout(LayoutKind.Sequential)] public struct INPUT { uint type; UNION u;
            public static INPUT Key(ushort vk, ushort scan, uint flags) { var i = new INPUT(); i.type = 1; i.u.ki.vk = vk; i.u.ki.scan = scan; i.u.ki.flags = flags; return i; }
            public static INPUT Mouse(uint flags) { var i = new INPUT(); i.u.mi.flags = flags; return i; }
        }
        delegate bool EnumProc(IntPtr window, IntPtr data);
        [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr data);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
        [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
        [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
        [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr window, StringBuilder text, int size);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr window, StringBuilder text, int size);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string cls, string title);
        [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out RECT rect);
        [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref POINT point);
        [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
        [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
        [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
        [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
        [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint kind);
        [DllImport("dwmapi.dll")] public static extern int DwmFlush();
        [DllImport("kernel32.dll")] static extern IntPtr GetStdHandle(int which);
        [DllImport("kernel32.dll")] static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);

        // Otherwise Windows reports scaled positions to this process.
        public static void SeeRealPixels() { SetThreadDpiAwarenessContext(new IntPtr(-4)); }
        // Otherwise Minchu holds the caller's output pipe open and the caller never returns.
        public static void KeepOutputPrivate() { foreach (int n in new[] { -10, -11, -12 }) SetHandleInformation(GetStdHandle(n), 1, 0); }
        public static uint ProcessOf(IntPtr window) { uint p; GetWindowThreadProcessId(window, out p); return p; }
        public static string Title(IntPtr window) { var t = new StringBuilder(300); GetWindowTextW(window, t, 300); return t.ToString(); }
        static string Class(IntPtr window) { var t = new StringBuilder(300); GetClassNameW(window, t, 300); return t.ToString(); }
        public static bool MenuIsOpen() { return FindWindowW("#32768", null) != IntPtr.Zero; }
        public static IntPtr[] Windows(uint process) {
            var found = new List<IntPtr>();
            EnumWindows((w, d) => {
                RECT r;
                if (ProcessOf(w) == process && IsWindowVisible(w) && Class(w) != "#32768" && GetClientRect(w, out r) && r.Right > 0 && r.Bottom > 0) found.Add(w);
                return true;
            }, IntPtr.Zero);
            return found.ToArray();
        }
        // Windows lets a thread choose the front window only while it shares the input state of
        // the thread that has it now.
        public static void BringForward(IntPtr window) {
            uint ignored, ours = GetCurrentThreadId(), theirs = GetWindowThreadProcessId(GetForegroundWindow(), out ignored);
            bool attached = AttachThreadInput(ours, theirs, true);
            SetForegroundWindow(window);
            if (attached) AttachThreadInput(ours, theirs, false);
        }
        public static void Send(INPUT[] inputs) {
            uint sent = SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
            if (sent != inputs.Length) throw new Exception("Windows refused the input. Is the desktop locked, or an elevated window in front?");
        }
    }
}
'@
}
[MinchuVerify.Native]::SeeRealPixels()

function Wait-Until([string]$what, [scriptblock]$condition) {
    $deadline = (Get-Date).AddSeconds($patience)
    while (-not (& $condition)) {
        if ((Get-Date) -gt $deadline) {
            throw "Waited $patience s until $what. In front is '$([MinchuVerify.Native]::Title([MinchuVerify.Native]::GetForegroundWindow()))'."
        }
        Start-Sleep -Milliseconds 20
    }
}

function Get-Run {
    if (Test-Path $runFile) { Get-Content -Raw $runFile | ConvertFrom-Json }
}

# A process id can be reused, so the start time must match too.
function Get-App($run) {
    if (-not $run) { return }
    $process = Get-Process -Id $run.Id -ErrorAction SilentlyContinue
    if ($process -and "$($process.StartTime.Ticks)" -eq $run.Started) { $process }
}

function Get-LiveRun {
    $run = Get-Run
    if (-not (Get-App $run)) { throw 'No Minchu from this driver is running. Start one with: launch' }
    $run
}

function Get-Evidence($run) { Join-Path (Join-Path $root 'evidence') $run.Name }

function Write-Step([string]$text) {
    Write-Output $text
    $run = Get-Run
    if ($run) {
        $line = "$(Get-Date -Format 'HH:mm:ss.fff') $text`n"
        [IO.File]::AppendAllText((Join-Path (Get-Evidence $run) 'steps.log'), $line, $utf8)
    }
}

function Get-Trace($run) {
    $stream = [IO.File]::Open($run.Trace, 'Open', 'Read', 'ReadWrite')
    try { $text = (New-Object IO.StreamReader $stream, $utf8).ReadToEnd() } finally { $stream.Dispose() }
    , @($text -split "`r?`n" | Where-Object { $_ })
}

function Get-Latest($run, [string]$prefix) {
    Get-Trace $run | ForEach-Object { $_ } | Where-Object { $_.StartsWith("$prefix ") -or $_ -eq $prefix } |
        Select-Object -Last 1
}

function Wait-Idle($run) {
    $deadline = (Get-Date).AddSeconds($patience)
    $size = -1
    $since = Get-Date
    while (((Get-Date) - $since).TotalMilliseconds -lt 300) {
        $now = (Get-Trace $run).Count
        if ($now -ne $size) { $size = $now; $since = Get-Date }
        if ((Get-Date) -gt $deadline) { throw "Minchu still draws after $patience s, so it is never idle" }
        Start-Sleep -Milliseconds 30
    }
}

function Test-InFront($run) {
    [MinchuVerify.Native]::ProcessOf([MinchuVerify.Native]::GetForegroundWindow()) -eq $run.Id
}

# The window that has the focus, or the topmost one of this Minchu if another app has it.
function Get-Front($run) {
    if (Test-InFront $run) { return [MinchuVerify.Native]::GetForegroundWindow() }
    $windows = [MinchuVerify.Native]::Windows($run.Id)
    if (-not $windows) { throw 'Minchu shows no window. It may only run beside the clock.' }
    $windows[0]
}

function Set-Front($run) {
    if (Test-InFront $run) { return }
    $window = Get-Front $run
    Wait-Until 'Minchu is in front' {
        [MinchuVerify.Native]::BringForward($window)
        Start-Sleep -Milliseconds 50
        Test-InFront $run
    }
}

function Send-Inputs($run, $inputs) {
    if (-not $Global -and -not (Test-InFront $run)) { throw 'Another window took the focus from Minchu' }
    [MinchuVerify.Native]::Send([MinchuVerify.Native+INPUT[]]$inputs)
}

$codes = @{
    ctrl = 0x11; alt = 0x12; shift = 0x10; enter = 0x0D; escape = 0x1B; tab = 0x09
    backspace = 0x08; delete = 0x2E; insert = 0x2D; left = 0x25; up = 0x26; right = 0x27
    down = 0x28; home = 0x24; end = 0x23; pageup = 0x21; pagedown = 0x22; space = 0x20
    f4 = 0x73; f10 = 0x79
}
# Without the extended flag these are the keys of the number pad.
$extended = 0x25, 0x26, 0x27, 0x28, 0x24, 0x23, 0x21, 0x22, 0x2E, 0x2D

function Send-Keys($run, [string]$combination) {
    $keys = @(foreach ($key in $combination.ToLower().Split('+')) {
            if ($codes.ContainsKey($key)) { $codes[$key] }
            elseif ($key -match '^[a-z0-9]$') { [int][char]$key.ToUpper() }
            else { throw "Unknown key '$key'. Known: a-z, 0-9, $(($codes.Keys | Sort-Object) -join ', ')" }
        })
    $inputs = foreach ($up in 0, 2) {
        if ($up) { [array]::Reverse($keys) }
        foreach ($code in $keys) {
            $flags = $up -bor [int]($extended -contains $code)
            [MinchuVerify.Native+INPUT]::Key($code, [MinchuVerify.Native]::MapVirtualKeyW($code, 0), $flags)
        }
    }
    Send-Inputs $run $inputs
    if ($combination -eq 'shift+f10') {
        Wait-Until 'a menu opens' { [MinchuVerify.Native]::MenuIsOpen() }
        Start-Sleep -Milliseconds 300
    }
}

function Send-Text($run, [string]$text) {
    foreach ($unit in $text.ToCharArray()) {
        if ($unit -eq "`n") { Send-Keys $run 'enter'; continue }
        Send-Inputs $run @(
            [MinchuVerify.Native+INPUT]::Key(0, $unit, 4)
            [MinchuVerify.Native+INPUT]::Key(0, $unit, 6))
    }
}

# Same numbers as column() in tests/app/main.rs.
function Get-Layout([IntPtr]$window) {
    $size = New-Object MinchuVerify.Native+RECT
    [void][MinchuVerify.Native]::GetClientRect($window, [ref]$size)
    $scale = [MinchuVerify.Native]::GetDpiForWindow($window) / 96
    $width = $size.Right / $scale
    $left, $top = if ($width -lt 700) { 32, 64 } else { (($width - 620) / 2), 104 }
    [pscustomobject]@{
        Scale = $scale; Width = $width; Height = $size.Bottom / $scale; Left = $left; Top = $top
        PixelWidth = $size.Right; PixelHeight = $size.Bottom
    }
}

function Move-Mouse([IntPtr]$window, [double]$x, [double]$y) {
    $layout = Get-Layout $window
    if (-not $FromWindow) { $x += $layout.Left; $y += $layout.Top }
    $point = New-Object MinchuVerify.Native+POINT
    $point.X = [int]($x * $layout.Scale)
    $point.Y = [int]($y * $layout.Scale)
    [void][MinchuVerify.Native]::ClientToScreen($window, [ref]$point)
    [void][MinchuVerify.Native]::SetCursorPos($point.X, $point.Y)
}

function Get-NotePath([string]$file) {
    Join-Path $notes $file.Replace('{today}', (Get-Date -Format 'yyyy-MM-dd'))
}

function Expand-Text([string]$text) { $text.Replace('\n', "`n") }

function Show-Text([string]$text) { "'" + $text.Replace("`n", '\n') + "'" }

function Read-Note([string]$path) {
    try { [IO.File]::ReadAllText($path, $utf8) } catch [IO.IOException] { $null }
}

# Only files that were deleted from this driver's own folder.
function Get-Recycled {
    $bin = (New-Object -ComObject Shell.Application).Namespace(10)
    foreach ($item in $bin.Items()) {
        if ("$($item.ExtendedProperty('System.Recycle.DeletedFrom'))".StartsWith($scratch, 'OrdinalIgnoreCase')) { $item }
    }
}

function Get-Exe {
    $path = if ($Exe) { $Exe } else { Join-Path $target 'debug\minchu.exe' }
    if (-not (Test-Path $path)) { throw "$path does not exist. Build it with: cargo build --locked --bin minchu" }
    (Resolve-Path $path).Path
}

function Start-App {
    if (Get-App (Get-Run)) { throw 'A Minchu from this driver already runs. Finish it with: clean' }
    $path = Get-Exe
    if ($Name -notmatch '^[\w-]+$') { throw '-Name may have only letters, digits, - and _' }
    if (-not $Keep) {
        if (Test-Path $scratch) { Remove-Scratch }
        New-Item -ItemType Directory -Force $notes | Out-Null
        if (-not $Empty) {
            $age = $seed.Count
            foreach ($note in $seed) {
                $file = Join-Path $notes $note[0]
                [IO.File]::WriteAllText($file, $note[1], $utf8)
                (Get-Item $file).LastWriteTime = (Get-Date).AddMinutes(-$age)
                $age--
            }
        }
    }
    $evidence = Join-Path (Join-Path $root 'evidence') $Name
    if (-not $Keep -and (Test-Path $evidence)) { Remove-Item -Recurse -Force $evidence }
    New-Item -ItemType Directory -Force $evidence | Out-Null

    $trace = Join-Path $scratch "trace-$(Get-Date -Format 'HHmmssfff').log"
    $options = "--state-dir `"$state`" --notes-dir `"$notes`" --trace $Arguments".Trim()
    [MinchuVerify.Native]::KeepOutputPrivate()
    $app = Start-Process $path $options -RedirectStandardOutput $trace -PassThru
    $run = [pscustomobject]@{
        Id = $app.Id; Started = "$($app.StartTime.Ticks)"; Exe = $path; Trace = $trace; Name = $Name
    }
    [IO.File]::WriteAllText($runFile, ($run | ConvertTo-Json), $utf8)
    Wait-Until 'Minchu prints ready' { Get-Latest $run 'ready' }
    $hidden = $Arguments -match '--(tray|quick)'
    if (-not $hidden) {
        Wait-Until 'the main window shows' { [MinchuVerify.Native]::Windows($run.Id) }
        Set-Front $run
        Wait-Until 'Minchu has read the notes' { Get-Latest $run 'library' }
    }
    Wait-Idle $run
    Write-Step "launch: $path $options (process $($app.Id)), evidence in $evidence"
}

function Stop-App {
    $run = Get-Run
    $app = Get-App $run
    if (-not $app) { return }
    & $run.Exe --state-dir $state --quit | Out-Null
    if ($app.WaitForExit($patience * 1000)) { Write-Step 'quit: Minchu ended by itself'; return }
    $app.Kill()
    $app.WaitForExit()
    Write-Step 'quit: FAIL Minchu did not quit when asked and was killed'
}

function Remove-Scratch {
    foreach ($item in @(Get-Recycled)) {
        $file = $item.Path
        $about = Join-Path (Split-Path $file) ((Split-Path -Leaf $file) -replace '^\$R', '$I')
        Remove-Item -LiteralPath $file, $about -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -Recurse -Force $scratch
}

function Test-App {
    $script:bad = 0
    function Check([bool]$good, [string]$text) {
        if (-not $good) { $script:bad++ }
        "$(if ($good) { 'ok  ' } else { 'FAIL' }) $text"
    }
    $run = Get-Run
    $app = Get-App $run
    $lines = @(
        Check ([bool]$app) "this driver's Minchu runs$(if ($app) { " (process $($app.Id))" })"
        if ($app) {
            $sources = 'src', 'assets', 'build.rs', 'Cargo.toml', 'Cargo.lock' | ForEach-Object { Join-Path $repo $_ }
            $newest = Get-ChildItem -Recurse -File $sources | Sort-Object LastWriteTime | Select-Object -Last 1
            $built = (Get-Item $run.Exe).LastWriteTime
            Check ($app.StartTime -gt $built -and $built -ge $newest.LastWriteTime) "the exe is newer than $($newest.Name): $($run.Exe)"
            Check ([bool](Get-Latest $run 'ready')) 'it is ready'
            Check $app.Responding 'it answers Windows'
            $front = [MinchuVerify.Native]::Windows($run.Id)
            Check $true "$(@($front).Count) visible window(s), theme: $(Get-Latest $run 'mode')"
            if ($front) {
                $layout = Get-Layout (Get-Front $run)
                Check ($layout.PixelWidth -gt 0) ('front window {0:n0} x {1:n0} at {2:p0}, text column at {3:n0}, {4:n0}' -f $layout.Width, $layout.Height, $layout.Scale, $layout.Left, $layout.Top)
            }
        }
        $others = @(Get-Process minchu -ErrorAction SilentlyContinue | Where-Object { -not $app -or $_.Id -ne $app.Id })
        Check ($others.Count -eq 0) "no other Minchu holds Ctrl+Alt+N$(if ($others) { ": process $($others.Id -join ', ') is not ours, so leave it alone and ask the user to quit it" })"
        Check ([MinchuVerify.Native]::GetForegroundWindow() -ne [IntPtr]::Zero) 'the desktop is unlocked and takes input'
    )
    Write-Step ("doctor:`n" + ($lines -join "`n"))
    if ($script:bad) { throw "$($script:bad) check(s) failed" }
}

switch ($Command) {
    'launch' { Start-App }
    'doctor' { Test-App }
    'type' {
        $run = Get-LiveRun
        Set-Front $run
        Send-Text $run (Expand-Text $Rest[0])
        Wait-Idle $run
        Write-Step "type $(Show-Text (Expand-Text $Rest[0]))"
    }
    'keys' {
        $run = Get-LiveRun
        if (-not $Global) { Set-Front $run }
        foreach ($combination in $Rest) { Send-Keys $run $combination }
        Wait-Idle $run
        Write-Step "keys $($Rest -join ' ')$(if ($Global) { ' (from any app)' })"
    }
    { $_ -in 'click', 'move' } {
        $run = Get-LiveRun
        Set-Front $run
        Move-Mouse (Get-Front $run) $Rest[0] $Rest[1]
        if ($Command -eq 'click') {
            $press = [MinchuVerify.Native+INPUT]::Mouse(2), [MinchuVerify.Native+INPUT]::Mouse(4)
            if ($Double) { $press += $press }
            if ($Control) {
                $press = @([MinchuVerify.Native+INPUT]::Key(0x11, 0, 0)) + $press + [MinchuVerify.Native+INPUT]::Key(0x11, 0, 2)
            }
            Send-Inputs $run $press
        }
        Wait-Idle $run
        Write-Step "$Command $Rest$(if ($Control) { ' with Ctrl' })$(if ($Double) { ' twice' })"
    }
    'open' {
        $run = Get-LiveRun
        $argument = if (-not $Rest) { '' } elseif ($Rest[0].StartsWith('--')) { $Rest[0] } else { "`"$(Get-NotePath $Rest[0])`"" }
        $second = Start-Process $run.Exe "--state-dir `"$state`" --notes-dir `"$notes`" $argument" -PassThru
        if (-not $second.WaitForExit($patience * 1000)) { throw 'The second start did not hand over to the first' }
        Wait-Idle $run
        Write-Step "open $argument"
    }
    'write-file' {
        $path = Get-NotePath $Rest[0]
        New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
        [IO.File]::WriteAllText($path, (Expand-Text $Rest[1]), $utf8)
        $run = Get-Run
        if (Get-App $run) { Wait-Idle $run }
        Write-Step "write-file $($Rest[0]): $(Show-Text (Expand-Text $Rest[1])) (as another program)"
    }
    'expect-file' {
        $path = Get-NotePath $Rest[0]
        $script:found = $null
        $wanted = if ($Match) { "text that matches $Match" } else { Show-Text (Expand-Text $Rest[1]) }
        try {
            Wait-Until "$($Rest[0]) is $wanted" {
                $script:found = Read-Note $path
                if ($null -eq $script:found) { $false }
                elseif ($Match) { $script:found -cmatch $Match }
                else { $script:found -ceq (Expand-Text $Rest[1]) }
            }
        } catch {
            $is = if ($null -eq $script:found) { 'missing' } else { Show-Text $script:found }
            Write-Step "expect-file: FAIL $($Rest[0]) is $is instead of $wanted"
            throw
        }
        Write-Step "expect-file: ok $($Rest[0]) is $(Show-Text $script:found)"
    }
    'expect-no-file' {
        Wait-Until "$($Rest[0]) is gone" { -not (Test-Path -LiteralPath (Get-NotePath $Rest[0])) }
        Write-Step "expect-no-file: ok $($Rest[0]) does not exist"
    }
    'expect-recycled' {
        Wait-Until "$($Rest[0]) is in the Recycle Bin" {
            Get-Recycled | Where-Object { (Read-Note $_.Path) -ceq (Expand-Text $Rest[0]) }
        }
        Write-Step "expect-recycled: ok the Recycle Bin has a note with $(Show-Text (Expand-Text $Rest[0]))"
    }
    'expect-trace' {
        $run = Get-LiveRun
        $wanted = "$($Rest[0]) $($Rest[1])"
        try { Wait-Until "the trace says $wanted" { (Get-Latest $run $Rest[0]) -ceq $wanted } }
        catch { Write-Step "expect-trace: FAIL '$(Get-Latest $run $Rest[0])' instead of '$wanted'"; throw }
        Write-Step "expect-trace: ok $wanted"
    }
    'expect-windows' {
        $run = Get-LiveRun
        Wait-Until "$($Rest[0]) window(s) show" { @([MinchuVerify.Native]::Windows($run.Id)).Count -eq $Rest[0] }
        $titles = [MinchuVerify.Native]::Windows($run.Id) | ForEach-Object { "'$([MinchuVerify.Native]::Title($_))'" }
        Write-Step "expect-windows: ok $($Rest[0]) $($titles -join ', ')"
    }
    'files' {
        Get-ChildItem -File $notes | Sort-Object Name | ForEach-Object { Write-Step "$($_.Name): $(Show-Text (Read-Note $_.FullName))" }
    }
    'trace' { Get-Trace (Get-Run) | ForEach-Object { $_ } }
    'shot' {
        $run = Get-LiveRun
        Set-Front $run
        Wait-Idle $run
        [void][MinchuVerify.Native]::DwmFlush()
        $window = Get-Front $run
        $layout = Get-Layout $window
        $origin = New-Object MinchuVerify.Native+POINT
        [void][MinchuVerify.Native]::ClientToScreen($window, [ref]$origin)
        Add-Type -AssemblyName System.Drawing
        $bitmap = New-Object System.Drawing.Bitmap $layout.PixelWidth, $layout.PixelHeight
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($origin.X, $origin.Y, 0, 0, $bitmap.Size)
        $file = Join-Path (Get-Evidence $run) "$($Rest[0]).png"
        $bitmap.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
        $graphics.Dispose()
        $bitmap.Dispose()
        Write-Step "shot $file"
    }
    'quit' { Stop-App }
    'clean' {
        $run = Get-Run
        Stop-App
        if ($run) {
            $evidence = Get-Evidence $run
            Copy-Item (Join-Path $scratch 'trace-*.log') $evidence
            $copy = Join-Path $evidence 'notes'
            if (Test-Path $copy) { Remove-Item -Recurse -Force $copy }
            Copy-Item -Recurse $notes $copy
        }
        if (Test-Path $scratch) { Remove-Scratch }
        Write-Output "clean: removed $scratch, kept $(if ($run) { $evidence } else { Join-Path $root 'evidence' })"
    }
    default {
        Write-Output 'Commands: launch doctor type keys click move open write-file expect-file expect-no-file expect-recycled expect-trace expect-windows files trace shot quit clean. See SKILL.md.'
        if ($Command -ne 'help') { throw "Unknown command '$Command'" }
    }
}
