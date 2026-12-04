# irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex
[CmdletBinding()]
param(
    [switch]$DryRun,
    [switch]$NoWizard,
    [switch]$SkipJoin,
    [switch]$SkipServices,
    [switch]$SkipMcp
)

& {
    $ErrorActionPreference = 'Stop'
    $api = 'https://api.github.com/repos/huy100408/SentFinder/releases/latest'
    $releases = 'https://github.com/huy100408/SentFinder/releases'
    $installerName = 'SentFinder-windows-x64-setup.exe'
    $cliName = 'sentfinder-windows-x64.exe'
    $DryRun = $DryRun -or $env:SENTFINDER_DRY_RUN -eq '1'
    $NoWizard = $NoWizard -or $env:SENTFINDER_NO_WIZARD -eq '1'
    if ($DryRun) { Write-Host 'Dry run: no asset downloads, installation, PATH changes, or scheduled tasks.' -ForegroundColor Cyan }
    $headers = @{ Accept = 'application/vnd.github+json'; 'X-GitHub-Api-Version' = '2022-11-28' }
    $tls = [Net.ServicePointManager]::SecurityProtocol
    try {
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            [Net.ServicePointManager]::SecurityProtocol = $tls -bor [Net.SecurityProtocolType]::Tls12
        }
        Write-Host "Checking GitHub Releases API: $api" -ForegroundColor Cyan
        try {
            $release = Invoke-RestMethod -Uri $api -Headers $headers -UserAgent 'SentFinder-Installer' -TimeoutSec 30
        } catch {
            $response = $_.Exception.Response
            if ($response -and [int]$response.StatusCode -eq 404) {
                $message = "No published SentFinder release found (GitHub API HTTP 404). Draft releases are not downloadable. See $releases"
                if ($DryRun) { Write-Warning $message; return }
                throw $message
            }
            throw
        }
        Write-Host "Latest published release: $($release.tag_name)" -ForegroundColor Green
        $assets = @{}
        foreach ($item in $release.assets) { $assets[$item.name] = $item.browser_download_url }
        $required = @($installerName, "$installerName.sha256", $cliName, "$cliName.sha256")
        $missing = @($required | Where-Object { -not $assets[$_] })
        if ($missing.Count -gt 0) {
            $message = "Release $($release.tag_name) is missing: $($missing -join ', '). See $releases"
            if ($DryRun) { Write-Warning $message; return }
            throw $message
        }
        if ($DryRun) {
            foreach ($name in $required) { Write-Host "  $name -> $($assets[$name])" }
            return
        }
        if (-not $env:LOCALAPPDATA) { throw 'This installer requires a Windows user profile.' }

        function Save-VerifiedAsset([string]$name) {
            $path = Join-Path $scratch $name
            $checksum = "$path.sha256"
            Invoke-WebRequest -UseBasicParsing -Uri $assets["$name.sha256"] -OutFile $checksum -TimeoutSec 60
            Invoke-WebRequest -UseBasicParsing -Uri $assets[$name] -OutFile $path -TimeoutSec 600
            $expected = ((Get-Content -LiteralPath $checksum -Raw).Trim() -split '\s+')[0]
            if ($expected -notmatch '^[a-f0-9]{64}$' -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $expected) {
                throw "SHA-256 mismatch for $name. Nothing was installed."
            }
            return $path
        }

        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $taskPrefix = 'SentFinder-' + $identity.User.Value + '-'
        $root = Join-Path $env:LOCALAPPDATA 'SentFinder'
        $bin = Join-Path $root 'bin'
        $cli = Join-Path $bin 'sentfinder.exe'
        $scratch = Join-Path ([IO.Path]::GetTempPath()) ('sentfinder-' + [Guid]::NewGuid().ToString('N'))
        [void](New-Item -ItemType Directory -Path $scratch)
        $restartTasks = @()
        try {
            Write-Host 'Downloading and verifying the app and CLI...' -ForegroundColor Cyan
            $setup = Save-VerifiedAsset $installerName
            $downloadedCli = Save-VerifiedAsset $cliName
            if (Get-Command Get-ScheduledTask -ErrorAction SilentlyContinue) {
                $restartTasks = @(Get-ScheduledTask -TaskPath '\' -TaskName "$taskPrefix*" -ErrorAction SilentlyContinue |
                    Where-Object State -eq 'Running')
                foreach ($task in $restartTasks) { Stop-ScheduledTask -InputObject $task }
            }
            # NSIS requires /D= to be the final argument, with an unquoted path even if it has spaces.
            $installer = Start-Process -FilePath $setup -ArgumentList "/S /D=$root" -Wait -PassThru
            if ($installer.ExitCode -ne 0) { throw "SentFinder desktop installer exited with code $($installer.ExitCode). Close the app and retry." }
            [void](New-Item -ItemType Directory -Path $bin -Force)
            Copy-Item -LiteralPath $downloadedCli -Destination $cli -Force
        } finally {
            foreach ($task in $restartTasks) { Start-ScheduledTask -InputObject $task -ErrorAction Continue }
            Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
        }
    } finally {
        if ($PSVersionTable.PSEdition -eq 'Desktop') { [Net.ServicePointManager]::SecurityProtocol = $tls }
    }

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    function Test-BinInPath([string]$pathValue) {
        return @($pathValue -split ';' | Where-Object {
            [Environment]::ExpandEnvironmentVariables($_.Trim().Trim('"')).TrimEnd('\', '/') -eq $bin
        }).Count -gt 0
    }
    if (-not (Test-BinInPath $userPath)) {
        $newPath = (@($userPath, $bin) | Where-Object { $_ }) -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    }
    if (-not (Test-BinInPath $env:Path)) { $env:Path = "$bin;$env:Path" }
    Write-Host "Installed SentFinder and $cli" -ForegroundColor Green
    if ($NoWizard -or ($SkipJoin -and $SkipServices -and $SkipMcp)) { return }

    function Ask-Yes([string]$question) {
        return (Read-Host "$question [y/N]") -match '^y(es)?$'
    }

    # Quote a Windows native argv member (Start-Process accepts a command-line string).
    function Quote-Native([string]$value) {
        return '"' + (($value -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"'
    }

    function Join-Workspace([string]$code) {
        $stdout = [IO.Path]::GetTempFileName()
        $stderr = [IO.Path]::GetTempFileName()
        $process = $null
        try {
            $arguments = 'join ' + (Quote-Native $code) + ' ' + (Quote-Native $workspace)
            $process = Start-Process -FilePath $cli -ArgumentList $arguments -PassThru -WindowStyle Hidden `
                -RedirectStandardOutput $stdout -RedirectStandardError $stderr
            for ($i = 0; $i -lt 120; $i++) {
                if (Select-String -LiteralPath $stdout -Pattern '^Joined\.' -Quiet -ErrorAction SilentlyContinue) { return $true }
                if ($process.HasExited) { return $false }
                Start-Sleep -Milliseconds 500
            }
            return $false
        } finally {
            if ($process -and -not $process.HasExited) {
                Stop-Process -InputObject $process -ErrorAction SilentlyContinue
                [void]$process.WaitForExit(3000)
            }
            Remove-Item -LiteralPath $stdout, $stderr -Force -ErrorAction SilentlyContinue
        }
    }

    function Quote-Literal([string]$value) { return "'" + $value.Replace("'", "''") + "'" }

    function Set-LoginTask([string]$suffix, [string[]]$cliArgs) {
        $taskName = $taskPrefix + $suffix
        $path = Quote-Literal $env:Path
        $quotedArgs = ($cliArgs | ForEach-Object { Quote-Literal $_ }) -join ', '
        $command = '$env:Path = ' + $path + '; $sfArgs = @(' + $quotedArgs + '); & ' +
            (Quote-Literal $cli) + ' @sfArgs; exit $LASTEXITCODE'
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
        $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $action = New-ScheduledTaskAction -Execute $powershell -WorkingDirectory $workspace `
            -Argument "-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand $encoded"
        $trigger = New-ScheduledTaskTrigger -AtLogOn -User $identity.Name
        $principal = New-ScheduledTaskPrincipal -UserId $identity.Name -LogonType Interactive -RunLevel Limited
        $settings = New-ScheduledTaskSettingsSet -Hidden -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
        [void](Register-ScheduledTask -TaskPath '\' -TaskName $taskName -Action $action -Trigger $trigger `
            -Principal $principal -Settings $settings -Force -Description "SentFinder $suffix for $workspace")
        Write-Host "Configured $taskName for your next sign-in." -ForegroundColor Green
    }

    Write-Host 'Optional setup: connect a workspace and configure background jobs.' -ForegroundColor Cyan
    try { $workspace = Read-Host 'Workspace folder (absolute path; Enter to skip)' } catch { return }
    if (-not $workspace) { return }
    if ($workspace -notmatch '^(?:[a-z]:[\\/]|\\\\)') { Write-Warning 'Use an absolute Windows path.'; return }
    $workspace = [IO.Path]::GetFullPath($workspace)
    $metadata = Join-Path $workspace '.sentfinder\workspace.json'
    if (-not $SkipJoin -and -not (Test-Path -LiteralPath $metadata -PathType Leaf)) {
        $secret = Read-Host 'Join code from your other device (Enter to skip)' -AsSecureString
        if ($secret.Length -gt 0) {
            $ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secret)
            try {
                Write-Host 'Connecting (up to 60 seconds)...' -ForegroundColor Cyan
                $joined = Join-Workspace ([Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr))
            } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr) }
            if (-not $joined) { Write-Warning 'Join did not complete. Check the code and that the host is online.'; return }
            Write-Host "Joined $workspace" -ForegroundColor Green
        }
        $secret.Dispose()
    }
    if (-not (Test-Path -LiteralPath $metadata -PathType Leaf)) {
        Write-Warning 'No workspace here yet. Create or join one in the app, then rerun the wizard.'
        return
    }
    if (-not $SkipServices -and (Ask-Yes 'Run workspace sync at login? Do not enable if the app already syncs this folder')) {
        Set-LoginTask 'serve' @('serve', $workspace)
    }
    if ($SkipServices -and $SkipMcp) { return }
    foreach ($agent in @('hermes', 'claude', 'codex')) {
        $app = Get-Command $agent -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $app) { continue }
        Write-Host "Found $agent at $($app.Source)" -ForegroundColor Cyan
        $handle = Read-Host "Handle for $agent (Enter = $agent, or type skip)"
        if ($handle -eq 'skip') { continue }
        if (-not $handle) { $handle = $agent }
        $handle = $handle -replace '^@', ''
        if ($handle -notmatch '^[a-z0-9_][a-z0-9_.-]*$') { Write-Warning 'Invalid agent handle; skipped.'; continue }
        if (-not $SkipMcp) {
            $mcp = "$(Quote-Literal $cli) mcp $(Quote-Literal $workspace) --agent $(Quote-Literal $handle)"
            Write-Host "To connect $agent to this workspace, run this command (existing config is left untouched):"
            switch ($agent) {
                'hermes' { Write-Host "hermes mcp add sentfinder --command $(Quote-Literal $cli) --args mcp $(Quote-Literal $workspace) --agent $(Quote-Literal $handle)" }
                'claude' { Write-Host "claude mcp add --scope user --transport stdio sentfinder '--' $mcp" }
                'codex'  { Write-Host "codex mcp add sentfinder '--' $mcp" }
            }
        }
        if (-not $SkipServices -and (Ask-Yes "Start $agent automatically when @$handle gets new inbox items")) {
            $agentArgs = switch ($agent) {
                'hermes' { 'chat', '-Q', '-q' }
                'claude' { '--allowedTools', 'mcp__sentfinder', '-p' }
                'codex'  { 'exec' }
            }
            Set-LoginTask "autopilot-$agent" (@('autopilot', $workspace, '--agent', $handle, '--', $app.Source) + $agentArgs)
        }
    }
}
