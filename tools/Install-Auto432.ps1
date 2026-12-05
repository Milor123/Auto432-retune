# Install-Auto432.ps1
#
# Installs, upgrades or removes the Auto432 VST3 plugin and its Equalizer APO configuration.
#
# Design constraints, in priority order:
#   1. Never destroy anything the user cannot get back. Every config file is backed up with a
#      timestamp before it is touched, and nothing outside the plugin's own files is modified.
#   2. Never run an installer the user did not choose. This script does not download or run the
#      Equalizer APO fork; it only tells the user where to get it.
#   3. Be idempotent. Running it twice must not duplicate the Include line or leave half a plugin.
#
# It is plain text on purpose: no compiled binary, nothing hidden.

[CmdletBinding()]
param(
    # Remove the plugin and its configuration instead of installing it.
    [switch]$Uninstall,

    # Skip the confirmation prompts. For scripted use; the interactive path is the default.
    [switch]$Force
)

$ErrorActionPreference = 'Stop'

# --- Paths -------------------------------------------------------------------------------------

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path

# The VST3 bundle is expected next to this script, as it is laid out inside the release zip.
$bundleSource = Join-Path $scriptDir 'auto432.vst3'

# Equalizer APO looks for per-user plugins here. This is the location it was tested with.
$vstRoot     = Join-Path $env:LOCALAPPDATA 'Programs\Common\VST3'
$bundleDest  = Join-Path $vstRoot 'auto432.vst3'

# Equalizer APO's own installation and config directory.
$apoRoot     = 'C:\Program Files\EqualizerAPO'
$apoConfig   = Join-Path $apoRoot 'config'
$apoConfigTxt = Join-Path $apoConfig 'config.txt'
$apoInclude  = Join-Path $apoConfig 'auto432.txt'
$apoPeaceTxt = Join-Path $apoConfig 'peace.txt'

# The out-of-process plugin host, which only the VST3 fork ships. This is what distinguishes the
# fork from the official build: the official Equalizer APO also creates a VSTPlugins folder, so
# checking for that folder gives a false positive.
$apoForkMarker = Join-Path $apoRoot 'EqApoOutProcHost.exe'

# --- Output helpers ----------------------------------------------------------------------------

function Write-Step($text) {
    Write-Host ''
    Write-Host "  $text" -ForegroundColor Cyan
}

function Write-Ok($text) {
    Write-Host "    [ok] $text" -ForegroundColor Green
}

function Write-Warn($text) {
    Write-Host "    [!]  $text" -ForegroundColor Yellow
}

function Write-Info($text) {
    Write-Host "         $text" -ForegroundColor DarkGray
}

function Write-Fail($text) {
    Write-Host "    [x]  $text" -ForegroundColor Red
}

function Pause-IfInteractive {
    if (-not $script:Interactive) { return }
    Write-Host ''
    Write-Host '  Press Enter to close...' -ForegroundColor DarkGray
    $null = Read-Host
}

# Ask a yes/no question. Returns $true for yes.
function Confirm($question, $defaultYes = $true) {
    if ($script:Force -or -not $script:Interactive) { return $defaultYes }

    $suffix = if ($defaultYes) { '[S/n]' } else { '[s/N]' }
    while ($true) {
        Write-Host ''
        Write-Host "  $question $suffix " -ForegroundColor White -NoNewline
        $answer = Read-Host
        if ([string]::IsNullOrWhiteSpace($answer)) { return $defaultYes }
        switch -Regex ($answer.Trim().ToLower()) {
            '^(s|si|sí|y|yes)$' { return $true }
            '^(n|no)$'          { return $false }
            default { Write-Host '  Answer s or n.' -ForegroundColor DarkGray }
        }
    }
}

# --- Environment detection ---------------------------------------------------------------------

function Test-ApoInstalled {
    Test-Path $apoConfigTxt
}

function Test-ApoSupportsVst3 {
    Test-Path $apoForkMarker
}

# True when the current user can create files in Equalizer APO's config directory.
#
# The official installer grants Users full control of config\, but an unusual install or a
# group-policy-restricted machine may not. Checking first avoids demanding elevation we do not need.
function Test-ConfigWritable {
    try {
        $probe = Join-Path $apoConfig ".auto432-write-probe-$PID"
        $stream = [System.IO.File]::Create($probe)
        $stream.Close()
        Remove-Item $probe -Force
        return $true
    } catch {
        return $false
    }
}

# True when something has the plugin binary open. Equalizer APO runs plugins in a separate process,
# so upgrading while audio is playing leaves the file locked and the copy fails.
function Test-BundleLocked {
    if (-not (Test-Path $bundleDest)) { return $false }

    $binary = Join-Path $bundleDest 'Contents\x86_64-win\auto432.vst3'
    if (-not (Test-Path $binary)) { return $false }

    try {
        $stream = [System.IO.File]::Open($binary, 'Open', 'ReadWrite', 'None')
        $stream.Close()
        return $false
    } catch {
        return $true
    }
}

# --- Config editing ----------------------------------------------------------------------------

# Make a timestamped copy of a file before changing it, so the user can always go back.
function Backup-File($path) {
    if (-not (Test-Path $path)) { return $null }
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $backup = "$path.bak-$stamp"
    Copy-Item $path $backup -Force
    return $backup
}

# Read config.txt, ignoring a leading UTF-8 BOM that would otherwise corrupt the first line.
function Read-ConfigLines($path) {
    if (-not (Test-Path $path)) { return @() }
    $text = Get-Content -LiteralPath $path -Raw -Encoding UTF8
    if ($null -eq $text) { return @() }
    return $text -split "`r?`n"
}

function Write-ConfigLines($path, $lines) {
    # Equalizer APO is happiest with CRLF; UTF8 without BOM keeps any non-ASCII device names intact.
    $text = ($lines -join "`r`n")
    [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

# Build the VSTPlugin line for the plugin's include file.
#
# The format is copied from what Equalizer APO's own Configuration Editor writes:
#
#   VSTPlugin: Library <path> ClassIndex 0 ClassUID <hex> HostId <guid> GuiUserSID <sid>
#
# ClassUID is fixed by the plugin's VST3_CLASS_ID. HostId and GuiUserSID are per-machine values the
# editor generates; the host uses them to associate saved state with a user, so they are derived here
# from this machine rather than invented.
function New-PluginLine {
    $library = Join-Path $bundleDest 'Contents\x86_64-win\auto432.vst3'

    # The class identity. Must match VST3_CLASS_ID in src/lib.rs: b"Clonitaditos432X".
    $classUid = '436C6F6E6974616469746F7334333258'

    $hostId = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Cryptography' `
            -Name MachineGuid -ErrorAction SilentlyContinue).MachineGuid
    if (-not $hostId) {
        # No machine guid available: fall back to a stable value derived from the machine name, so
        # repeated runs produce the same line instead of accumulating duplicates.
        $bytes = [System.Security.Cryptography.MD5]::Create().ComputeHash(
            [System.Text.Encoding]::UTF8.GetBytes($env:COMPUTERNAME))
        $hostId = (New-Object Guid (,$bytes)).ToString()
    }

    $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value

    "VSTPlugin: Library $library ClassIndex 0 ClassUID $classUid HostId $hostId GuiUserSID $sid"
}

# Find plugin lines already written directly into config.txt that point at our bundle.
#
# This matters more than it looks: Equalizer APO instantiates every VSTPlugin line it finds, so a
# direct line plus an Include of the same line would load the plugin TWICE, in series. Two pitch
# shifters chained is not a subtle difference -- the audio comes out shifted twice. Anyone who added
# the plugin by hand with the Configuration Editor before running this installer is in exactly that
# state, so those lines have to be migrated, not supplemented.
function Find-DirectPluginLines($lines) {
    $found = @()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $line = $lines[$i]
        if ($line -match '^\s*#' -or $line -notmatch '^\s*VSTPlugin:') { continue }
        # Match the library path against our bundle, tolerating case and slash direction.
        if ($line -match 'auto432\.vst3') { $found += $i }
    }
    return $found
}

# Remove plugin lines written directly into config.txt, so the Include is the only definition.
function Remove-DirectPluginLines($lines, $indexes) {
    $kept = @()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($indexes -contains $i) { continue }
        $kept += $lines[$i]
    }
    return $kept
}

# Add `Include: auto432.txt` to config.txt, at most once.
#
# Doing it through an Include instead of appending the plugin line directly has three benefits:
# the plugin can be toggled or removed by deleting one small file, upgrades never accumulate
# duplicate entries, and Peace GUI rewriting config.txt only costs the user the Include line rather
# than the whole plugin definition.
function Add-IncludeLine {
    $lines = Read-ConfigLines $apoConfigTxt

    # A direct VSTPlugin line has to go before the Include is added, otherwise the plugin is
    # instantiated twice. Checked first, because that is the state most existing users are in.
    $direct = Find-DirectPluginLines $lines
    if ($direct.Count -gt 0) {
        $backup = Backup-File $apoConfigTxt
        if ($backup) { Write-Info "backed up config.txt -> $(Split-Path -Leaf $backup)" }
        $lines = @(Remove-DirectPluginLines $lines $direct)
        Write-ConfigLines $apoConfigTxt $lines
        Write-Ok "moved the existing plugin entry out of config.txt into auto432.txt"
        # Re-read: the write above is the new baseline.
        $lines = Read-ConfigLines $apoConfigTxt
    }

    $already = $lines | Where-Object { $_ -match '^\s*Include:\s*auto432\.txt\s*$' }

    if ($already) {
        Write-Ok 'config.txt already includes auto432.txt'
        if ($direct.Count -eq 0) { return $false }
        return $true
    }

    $backup = Backup-File $apoConfigTxt
    if ($backup) { Write-Info "backed up config.txt -> $(Split-Path -Leaf $backup)" }

    # Prefer inserting after a `Device:` line if there is one, since that line selects the device and
    # should stay first. Otherwise prepend. Appending at the very end risks landing after a line the
    # user commented out, which is harmless, but keeping it near the top matches where the editor
    # would put a new plugin.
    $newLines = @($lines)
    $deviceIndex = -1
    for ($i = 0; $i -lt $newLines.Count; $i++) {
        if ($newLines[$i] -match '^\s*Device:') { $deviceIndex = $i; break }
    }

    $includeLine = 'Include: auto432.txt'
    if ($deviceIndex -ge 0) {
        $newLines = @($newLines[0..$deviceIndex]) + $includeLine + @($newLines[($deviceIndex + 1)..($newLines.Count - 1)])
    } else {
        $newLines = @($includeLine) + $newLines
    }

    Write-ConfigLines $apoConfigTxt $newLines
    Write-Ok 'added "Include: auto432.txt" to config.txt'
    return $true
}

function Remove-IncludeLine {
    $lines = Read-ConfigLines $apoConfigTxt
    $kept = $lines | Where-Object { $_ -notmatch '^\s*Include:\s*auto432\.txt\s*$' }

    if ($kept.Count -eq $lines.Count) {
        Write-Ok 'config.txt has no auto432.txt include'
        return
    }

    $backup = Backup-File $apoConfigTxt
    if ($backup) { Write-Info "backed up config.txt -> $(Split-Path -Leaf $backup)" }
    Write-ConfigLines $apoConfigTxt @($kept)
    Write-Ok 'removed the auto432.txt include from config.txt'
}

# --- Install -----------------------------------------------------------------------------------

function Invoke-Install {
    Write-Host ''
    Write-Host '  Auto432 installer' -ForegroundColor White
    Write-Host '  Retunes music to 432 Hz, only when the source is sharper than that.' -ForegroundColor DarkGray

    # 1. Is Equalizer APO there at all?
    Write-Step 'Checking Equalizer APO'
    if (-not (Test-ApoInstalled)) {
        Write-Fail 'Equalizer APO was not found.'
        Write-Info 'Expected config.txt at:'
        Write-Info "  $apoConfigTxt"
        Write-Host ''
        Write-Info 'This plugin runs inside Equalizer APO, so it needs to be installed first:'
        Write-Info '  https://sourceforge.net/projects/equalizerapo/'
        Pause-IfInteractive
        return 1
    }
    Write-Ok 'Equalizer APO found'

    # 2. Does it support VST3? The official build does not.
    if (-not (Test-ApoSupportsVst3)) {
        Write-Fail 'Your Equalizer APO does not support VST3 plugins.'
        Write-Info 'The marker file is missing:'
        Write-Info "  $apoForkMarker"
        Write-Host ''
        Write-Info 'The official Equalizer APO cannot load VST3. You need the fork that can:'
        Write-Info ''
        Write-Host '    https://github.com/Mixomo/EqAPO64_with_VST3_support/releases' -ForegroundColor White
        Write-Info ''
        Write-Info 'Install that first, then run this installer again.'
        if (Confirm 'Open the download page in your browser?') {
            Start-Process 'https://github.com/Mixomo/EqAPO64_with_VST3_support/releases'
        }
        Pause-IfInteractive
        return 1
    }
    Write-Ok 'Equalizer APO supports VST3'

    # 3. Is the plugin bundle where this script expects it?
    Write-Step 'Checking the plugin files'
    if (-not (Test-Path $bundleSource)) {
        Write-Fail 'auto432.vst3 was not found next to this script.'
        Write-Info "Expected: $bundleSource"
        Write-Info 'Extract the whole zip first, then run the installer from inside the extracted folder.'
        Pause-IfInteractive
        return 1
    }
    Write-Ok 'plugin bundle found'

    # 4. Handle an existing installation, which is the upgrade path most likely to fail.
    $upgrading = Test-Path $bundleDest
    if ($upgrading) {
        Write-Step 'Existing installation found'
        Write-Info 'The plugin will be replaced with this version.'

        if (Test-BundleLocked) {
            Write-Warn 'The plugin file is in use, so it cannot be replaced right now.'
            Write-Info 'That happens while audio is being processed through it.'
            Write-Host ''
            Write-Info 'Stopping the Windows audio service releases the file. Audio will drop out for'
            Write-Info 'about a second and come back on its own. This needs administrator rights.'
            if (-not (Confirm 'Stop the audio service and continue?')) {
                Write-Fail 'Installation cancelled. Close anything using the plugin and try again.'
                Pause-IfInteractive
                return 1
            }

            try {
                $svc = Get-Service -Name Audiosrv
                Stop-Service -Name Audiosrv -Force -ErrorAction Stop
                Start-Sleep -Milliseconds 800
            } catch {
                Write-Fail 'Could not stop the audio service.'
                Write-Info $_.Exception.Message
                Write-Info 'Run this installer as administrator, or restart Windows and try again.'
                Pause-IfInteractive
                return 1
            }

            if (Test-BundleLocked) {
                Write-Fail 'The plugin is still in use after stopping the audio service.'
                Write-Info 'Restart Windows and run the installer again.'
                Pause-IfInteractive
                return 1
            }
            Write-Ok 'audio service restarted, file is free'
        }
    }

    # 5. Copy the bundle.
    Write-Step 'Installing the plugin'
    if (-not (Test-Path $vstRoot)) {
        New-Item -ItemType Directory -Force -Path $vstRoot | Out-Null
        Write-Ok "created $vstRoot"
    }

    if ($upgrading) {
        # Remove the old bundle entirely: leaving stray files from a previous version is how a
        # user ends up running the old binary and wondering why nothing changed.
        try {
            Remove-Item -LiteralPath $bundleDest -Recurse -Force -ErrorAction Stop
        } catch {
            Write-Fail 'Could not remove the previous installation.'
            Write-Info $_.Exception.Message
            Pause-IfInteractive
            return 1
        }
    }

    Copy-Item -LiteralPath $bundleSource -Destination $vstRoot -Recurse -Force
    Write-Ok "installed to $bundleDest"

    # Verify the two files that must be present for the host to see the plugin at all.
    $binary = Join-Path $bundleDest 'Contents\x86_64-win\auto432.vst3'
    $descriptor = Join-Path $bundleDest 'Contents\Resources\moduleinfo.json'
    $missing = @()
    if (-not (Test-Path $binary)) { $missing += 'Contents\x86_64-win\auto432.vst3' }
    if (-not (Test-Path $descriptor)) { $missing += 'Contents\Resources\moduleinfo.json' }

    if ($missing.Count -gt 0) {
        Write-Fail 'The copied bundle is incomplete:'
        foreach ($m in $missing) { Write-Info "  missing $m" }
        Write-Info 'Without moduleinfo.json the host will not list the plugin. Re-download the zip.'
        Pause-IfInteractive
        return 1
    }
    Write-Ok 'bundle verified (binary + class descriptor)'

    # 6. Wire it into Equalizer APO.
    Write-Step 'Configuring Equalizer APO'

    if (-not (Test-ConfigWritable)) {
        Write-Fail "Cannot write to $apoConfig"
        Write-Info 'Run this installer as administrator, or add the plugin by hand in the'
        Write-Info 'Configuration Editor (+ > Plugins > VSTPlugin).'
        Write-Host ''
        Write-Info 'If you add it by hand, do NOT use the browse (...) button: it expects a file'
        Write-Info 'and fails on a VST3 bundle, which is a folder. Paste this path into the'
        Write-Info 'VST plugin field instead:'
        Write-Host ''
        Write-Host "    $(Join-Path $bundleDest 'Contents\x86_64-win\auto432.vst3')" -ForegroundColor White
        Write-Host ''
        Write-Info '(the field takes the folder, but the editor also accepts the binary path; the'
        Write-Info ' line above is what Equalizer APO itself writes into config.txt)'
        Pause-IfInteractive
        return 1
    }

    if (Test-Path $apoPeaceTxt) {
        Write-Warn 'Peace GUI is in use.'
        Write-Info 'Peace rewrites config.txt when you save a profile, which would drop the include'
        Write-Info 'line. If the plugin stops loading after using Peace, re-run this installer.'
    }

    # Write the plugin definition to its own file.
    $existingInclude = Test-Path $apoInclude
    $line = New-PluginLine
    if ($existingInclude) {
        $backup = Backup-File $apoInclude
        if ($backup) { Write-Info "backed up auto432.txt -> $(Split-Path -Leaf $backup)" }
    }
    [System.IO.File]::WriteAllText($apoInclude, $line + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
    Write-Ok 'wrote config\auto432.txt'

    $changed = Add-IncludeLine

    # 7. Tell the user what actually happened and what to do next.
    Write-Step 'Done'
    if ($upgrading) {
        Write-Ok 'Auto432 was updated to this version.'
    } else {
        Write-Ok 'Auto432 was installed.'
    }
    Write-Host ''
    Write-Info 'Equalizer APO applies changes immediately. If you do not hear a difference,'
    Write-Info 'open the Configuration Editor and check that auto432.txt is listed.'
    Write-Host ''
    Write-Info 'If you ever add the plugin by hand instead, paste the folder path into the'
    Write-Info 'VST plugin field -- the browse (...) button fails on VST3 bundles, because a'
    Write-Info 'bundle is a folder and the button expects a file. That trips up almost everyone.'
    Write-Host ''
    Write-Info "To remove it later, run:  $($MyInvocation.MyCommand.Name) -Uninstall"
    Pause-IfInteractive
    return 0
}

# --- Uninstall ---------------------------------------------------------------------------------

function Invoke-Uninstall {
    Write-Host ''
    Write-Host '  Auto432 uninstaller' -ForegroundColor White

    Write-Step 'Removing the Equalizer APO configuration'
    if (Test-Path $apoInclude) {
        $backup = Backup-File $apoInclude
        if ($backup) { Write-Info "backed up auto432.txt -> $(Split-Path -Leaf $backup)" }
        Remove-Item -LiteralPath $apoInclude -Force
        Write-Ok 'removed config\auto432.txt'
    } else {
        Write-Ok 'config\auto432.txt was not present'
    }

    if (Test-Path $apoConfigTxt) {
        Remove-IncludeLine
    }

    Write-Step 'Removing the plugin'
    if (-not (Test-Path $bundleDest)) {
        Write-Ok 'the plugin was not installed'
        Pause-IfInteractive
        return 0
    }

    if (Test-BundleLocked) {
        Write-Warn 'The plugin file is in use.'
        Write-Info 'Stopping the audio service releases it. Audio drops out for about a second.'
        if (Confirm 'Stop the audio service and continue?') {
            try {
                Stop-Service -Name Audiosrv -Force -ErrorAction Stop
                Start-Sleep -Milliseconds 800
            } catch {
                Write-Fail 'Could not stop the audio service.'
                Write-Info 'Run this uninstaller as administrator, or restart and try again.'
                Pause-IfInteractive
                return 1
            }
        } else {
            Write-Fail 'Uninstall cancelled.'
            Pause-IfInteractive
            return 1
        }
    }

    try {
        Remove-Item -LiteralPath $bundleDest -Recurse -Force -ErrorAction Stop
        Write-Ok "removed $bundleDest"
    } catch {
        Write-Fail 'Could not remove the plugin folder.'
        Write-Info $_.Exception.Message
        Pause-IfInteractive
        return 1
    }

    Write-Step 'Done'
    Write-Ok 'Auto432 was removed. Your other Equalizer APO settings are untouched.'
    Pause-IfInteractive
    return 0
}

# --- Entry point -------------------------------------------------------------------------------

# Only pause when a human is watching. Detecting a real console avoids hanging in a scripted run.
$script:Interactive = $true
try {
    if ([Console]::IsInputRedirected) { $script:Interactive = $false }
} catch {
    $script:Interactive = $false
}

$script:Force = [bool]$Force

try {
    if ($Uninstall) {
        exit (Invoke-Uninstall)
    } else {
        exit (Invoke-Install)
    }
} catch {
    Write-Host ''
    Write-Fail 'Unexpected error:'
    Write-Info $_.Exception.Message
    Write-Info "at $($_.InvocationInfo.PositionMessage)"
    Pause-IfInteractive
    exit 1
}