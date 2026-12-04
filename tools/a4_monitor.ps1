# Live A4 monitor: shows the tuning of whatever is playing on this PC.
#
# Prints a single line, always in the same place, with the estimated A4 and what the plugin would do
# with it. Ctrl+C to stop.

param(
    [string]$Device = "",
    [double]$Seconds = 0
)

$ErrorActionPreference = "Stop"

# The monitor emits invariant-culture numbers ("432.34"), so parse them the same way regardless of
# the machine's regional settings.
$inv = [System.Globalization.CultureInfo]::InvariantCulture

$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$monitor = Join-Path $root "tools\a4_monitor.py"

if (-not (Test-Path $monitor)) {
    Write-Host "  Cannot find tools\a4_monitor.py" -ForegroundColor Red
    exit 1
}

# --- Pick how to run Python. `uv` runs the script from its inline metadata, installing nothing.
$uv = Get-Command uv -ErrorAction SilentlyContinue
$venvPython = Join-Path $root ".venv\Scripts\python.exe"

$runner = $null
$baseArgs = @()
$isUv = $false

if ($uv) {
    $runner = $uv.Source
    $baseArgs = @("run", $monitor)
    $isUv = $true
} elseif (Test-Path $venvPython) {
    $runner = $venvPython
    $baseArgs = @($monitor)
} else {
    Write-Host ""
    Write-Host "  This monitor needs uv or Python 3.14. Both are optional: the plugin does not use them." -ForegroundColor Yellow
    Write-Host ""
    Write-Host "  Easiest way, one command in PowerShell:" -ForegroundColor White
    Write-Host ""
    Write-Host "    irm https://astral.sh/uv/install.ps1 | iex" -ForegroundColor Cyan
    Write-Host ""
    Write-Host "  Then re-open this shortcut. uv downloads Python and the dependencies by itself." -ForegroundColor White
    Write-Host ""
    exit 1
}

function Start-Monitor {
    param([string[]]$ExtraArgs, [switch]$Capture)

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $runner
    $quoted = $baseArgs + $ExtraArgs | ForEach-Object {
        if ($_ -match '\s') { '"' + $_ + '"' } else { $_ }
    }
    $psi.Arguments = ($quoted -join " ")
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    # `uv` does not forward its child's stdout when it has no console, so it keeps one.
    $psi.CreateNoWindow = -not $isUv
    $psi.WorkingDirectory = $root

    $proc = [System.Diagnostics.Process]::Start($psi)
    if ($Capture) {
        $out = $proc.StandardOutput.ReadToEnd()
        $proc.WaitForExit()
        return $out
    }
    return $proc
}

# --- If no device was given and there is more than one, offer a menu.
if ($Device -eq "") {
    $list = Start-Monitor -ExtraArgs @("--list") -Capture
    $speakers = $list -split "`r?`n" | Where-Object { $_.Trim() -ne "" }

    if ($speakers.Count -gt 1) {
        Write-Host ""
        Write-Host "  Which audio output should I listen to?" -ForegroundColor Cyan
        Write-Host ""
        for ($i = 0; $i -lt $speakers.Count; $i++) {
            Write-Host ("    [{0}] {1}" -f ($i + 1), $speakers[$i].Trim())
        }
        Write-Host ""
        Write-Host "    [Enter] use the default output" -ForegroundColor DarkGray
        Write-Host ""

        $choice = Read-Host "  Number"
        if ($choice -match '^\d+$') {
            $idx = [int]$choice - 1
            if ($idx -ge 0 -and $idx -lt $speakers.Count) {
                # The monitor matches on a name substring; the full name is always unambiguous.
                $Device = $speakers[$idx].Trim()
            }
        }
        Write-Host ""
    }
}

Write-Host ""
Write-Host "  Auto432 - tuning monitor" -ForegroundColor Cyan
Write-Host "  Ctrl+C to stop." -ForegroundColor DarkGray
Write-Host ""

$extra = @("--plain")
if ($Device -ne "") { $extra += "--device"; $extra += $Device }
if ($Seconds -gt 0) { $extra += "--seconds"; $extra += "$Seconds" }

$proc = Start-Monitor -ExtraArgs $extra

# A simple level bar, no dependencies.
function Get-LevelBar([double]$conf) {
    $n = [int][math]::Round(($conf / 0.6) * 20)
    $n = [math]::Max(0, [math]::Min(20, $n))
    return ("#" * $n) + ("." * (20 - $n))
}

try {
    while ($true) {
        $line = $proc.StandardOutput.ReadLine()
        if ($null -eq $line) { break }

        $parts = $line.Split("|")
        if ($parts.Count -lt 4) { continue }

        $a4 = 0.0
        $conf = 0.0
        [void][double]::TryParse($parts[0], [System.Globalization.NumberStyles]::Float, $inv, [ref]$a4)
        [void][double]::TryParse($parts[1], [System.Globalization.NumberStyles]::Float, $inv, [ref]$conf)
        $state = $parts[3]

        $bar = Get-LevelBar $conf

        if ($a4 -le 0) {
            $hzText = "   --   "
            $color = "DarkGray"
        } else {
            $hzText = $a4.ToString("0.00", $inv).PadLeft(7)
            if ($state -like "retuning*") { $color = "Cyan" }
            elseif ($state -like "already at*") { $color = "Green" }
            elseif ($state -like "in the grey zone*") { $color = "Yellow" }
            elseif ($state -like "out of range*") { $color = "DarkYellow" }
            else { $color = "DarkGray" }
        }

        [Console]::Write("`r")
        Write-Host -NoNewline ("  A4 {0} Hz   conf {1} [{2}]  {3}   " -f `
            $hzText, $conf.ToString("0.00", $inv), $bar, $state) -ForegroundColor $color
    }
}
finally {
    try {
        if (-not $proc.HasExited) { $proc.Kill() }
    } catch {
        # Already finished on its own.
    }
    Write-Host ""
    Write-Host ""
}

$err = $proc.StandardError.ReadToEnd()
if ($err -and $err -notmatch "data discontinuity") {
    Write-Host $err -ForegroundColor DarkRed
}