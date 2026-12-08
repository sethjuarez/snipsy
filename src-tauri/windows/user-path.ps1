# Adds or removes a folder on the current user's PATH (HKCU\Environment).
# Run by the NSIS installer hooks (hooks.nsh) as:
#   SNIPSY_PATH_DIR=<install dir> powershell -File user-path.ps1 add|remove
# Reads the raw (unexpanded) value and keeps its registry type, so entries like
# %USERPROFILE%\bin survive. Matching ignores case, a trailing backslash and
# environment variables, so reinstalls and updates never duplicate the entry.
# SNIPSY_PATH_KEY overrides the HKCU subkey (tests only).
param([Parameter(Mandatory = $true)][ValidateSet('add', 'remove')][string]$Mode)

$ErrorActionPreference = 'Stop'

$dir = "$env:SNIPSY_PATH_DIR".Trim().TrimEnd('\')
if (-not $dir) { throw 'SNIPSY_PATH_DIR is not set.' }
$subKey = if ($env:SNIPSY_PATH_KEY) { $env:SNIPSY_PATH_KEY } else { 'Environment' }

function Test-SameDir([string]$entry) {
    $expanded = [Environment]::ExpandEnvironmentVariables($entry.Trim()).TrimEnd('\')
    return [bool]$expanded -and ($expanded -ieq $dir)
}

$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($subKey)
try {
    $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
    $old = ''
    if ($key.GetValueNames() -contains 'Path') {
        $kind = $key.GetValueKind('Path')
        $old = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    }
    $parts = @($old -split ';')
    $matching = @($parts | Where-Object { Test-SameDir $_ })

    if ($Mode -eq 'add') {
        if ($matching.Count -gt 0) { exit 0 }
        $trimmed = $old.TrimEnd(';')
        $new = if ($trimmed) { "$trimmed;$dir" } else { $dir }
    } else {
        if ($matching.Count -eq 0) { exit 0 }
        $new = (@($parts | Where-Object { -not (Test-SameDir $_) })) -join ';'
    }
    $key.SetValue('Path', $new, $kind)
} finally {
    $key.Close()
}
