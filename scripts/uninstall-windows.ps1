# Removes the current user's app, CLI, and SentFinder tasks; preserves workspace data.
& {
    $ErrorActionPreference = 'Stop'
    if (-not $env:LOCALAPPDATA) { throw 'This uninstaller requires a Windows user profile.' }
    $root = Join-Path $env:LOCALAPPDATA 'SentFinder'
    $bin = Join-Path $root 'bin'
    $cli = Join-Path $bin 'sentfinder.exe'
    $uninstaller = Join-Path $root 'uninstall.exe'
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $prefix = 'SentFinder-' + $identity.User.Value + '-'
    if (Get-Command Get-ScheduledTask -ErrorAction SilentlyContinue) {
        foreach ($suffix in @('serve', 'autopilot-hermes', 'autopilot-claude', 'autopilot-codex')) {
            $task = Get-ScheduledTask -TaskPath '\' -TaskName "$prefix$suffix" -ErrorAction SilentlyContinue
            if ($task) {
                if ($task.State -eq 'Running') { Stop-ScheduledTask -InputObject $task }
                Unregister-ScheduledTask -InputObject $task -Confirm:$false
            }
        }
    }
    # Launch-at-login entry written by the app (tauri-plugin-autostart) or by the installer.
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    foreach ($name in @('SentFinder', 'sentfinder-app')) {
        if (Get-ItemProperty -LiteralPath $runKey -Name $name -ErrorAction SilentlyContinue) {
            Remove-ItemProperty -LiteralPath $runKey -Name $name -ErrorAction SilentlyContinue
        }
    }
    Get-Process -Name 'sentfinder-app' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        $result = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
        if ($result.ExitCode -ne 0) { throw "Desktop uninstaller exited with code $($result.ExitCode). Close the app and retry." }
    }
    if (Test-Path -LiteralPath $cli -PathType Leaf) { Remove-Item -LiteralPath $cli -Force }
    function Remove-BinFromPath([string]$value) {
        return ($value -split ';' | Where-Object {
            [Environment]::ExpandEnvironmentVariables($_.Trim().Trim('"')).TrimEnd('\', '/') -ne $bin
        }) -join ';'
    }
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($userPath) {
        $newPath = Remove-BinFromPath $userPath
        if ($newPath -ne $userPath) { [Environment]::SetEnvironmentVariable('Path', $newPath, 'User') }
    }
    $env:Path = Remove-BinFromPath $env:Path
    Write-Host 'Workspace data and manual MCP entries were left untouched.' -ForegroundColor Green
}
