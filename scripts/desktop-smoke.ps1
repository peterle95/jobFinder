param([switch]$StartupOnly)
# Build with a disposable identifier: Windows Known Folders ignore APPDATA env overrides.
# Restore the normal build afterward; never load the user's jobFinder configuration.
$ErrorActionPreference = 'Stop'
if (-not [Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    throw 'Desktop smoke is unavailable in this noninteractive Windows session. Run npm run desktop:smoke from an interactive Windows desktop; no UI checks ran.'
}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$exe = Join-Path $PSScriptRoot '../src-tauri/target/debug/jobfinder.exe'
$tempParent = [IO.Path]::GetTempPath()
if (-not (Test-Path -LiteralPath $tempParent)) { throw 'Temporary parent directory is missing.' }
$root = Join-Path $tempParent ('jobfinder-smoke-' + [guid]::NewGuid())
$identifier = 'local.jobfinder.smoke' + [guid]::NewGuid().ToString('N')
$configParent = [Environment]::GetFolderPath('ApplicationData')
$webviewParent = [Environment]::GetFolderPath('LocalApplicationData')
foreach ($parent in @($configParent, $webviewParent)) {
    if (-not (Test-Path -LiteralPath $parent)) { throw 'Windows app data parent is missing.' }
}
$configDirectory = Join-Path $configParent $identifier
$webviewDirectory = Join-Path $webviewParent $identifier
foreach ($folder in @($configDirectory, $webviewDirectory)) {
    if (Test-Path -LiteralPath $folder) { throw 'Disposable app identifier unexpectedly exists.' }
}
$process = $null
$restoreBuild = $false
try {
    [IO.Directory]::CreateDirectory($root) | Out-Null
    # A disposable runner discards the entire build directory after this job.
    $restoreBuild = $env:GITHUB_ACTIONS -ne 'true'
    $overlay = @{ identifier = $identifier } | ConvertTo-Json -Compress
    & npm run tauri -- build --debug --no-bundle --config $overlay
    if ($LASTEXITCODE -ne 0) { throw 'Building the disposable desktop smoke app failed.' }
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $root
    $start.Environment['PATH'] = ''
    $start.Environment['JOBFINDER_OPENCODE_PATH'] = Join-Path $root 'absent-opencode.exe'
    $start.Environment.Remove('JEV_API') | Out-Null
    # Test the default profile location. Custom WEBVIEW2_USER_DATA_FOLDER values
    # are rejected at startup before any window starts (unit-tested); clearing
    # here selects the default folder under test, it does not weaken that check.
    $start.Environment.Remove('WEBVIEW2_USER_DATA_FOLDER') | Out-Null
    $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = '--force-renderer-accessibility'
    $process = [Diagnostics.Process]::Start($start)
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    $names = @()
    $openedSettings = $false
    do {
        if ($process.HasExited) { throw "Desktop exited early: $($process.ExitCode)" }
        $process.Refresh()
        if ($process.MainWindowHandle -ne 0) {
            $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            $elements = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
            $names = @($elements | ForEach-Object { $_.Current.Name })
            # The production shell starts on the Evaluation desk; open Settings
            # through the real control rather than assuming the old startup page.
            if (-not $openedSettings) {
                $settings = $elements | Where-Object { $_.Current.Name -eq 'Settings' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button } | Select-Object -First 1
                if ($settings) {
                    if ($StartupOnly) {
                        'PASS: isolated desktop app rendered the Settings button.'
                        return
                    }
                    ([System.Windows.Automation.InvokePattern]$settings.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)).Invoke()
                    $openedSettings = $true
                }
            }
            if (($names -contains 'Make yourself at home') -and ($names -match 'Save valid local settings before verifying Evaluation storage')) { break }
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($StartupOnly) { throw 'Desktop did not render the Settings button within 30 seconds.' }
    foreach ($expected in @('Make yourself at home', 'Save & check setup', 'General information repository', 'Decision-engine key', 'English Primary CV', 'Advanced local settings')) {
        if ($names -notcontains $expected) { throw "Production shell control missing: $expected" }
    }
    foreach ($expected in @('No saved configuration', 'OpenCode was not found', 'Save the repository and career materials first', 'Save valid local settings before verifying Evaluation storage')) {
        if (-not ($names -match [regex]::Escape($expected))) { throw "First-run diagnostic missing: $expected" }
    }
    if (Test-Path -LiteralPath (Join-Path $configDirectory 'config.json')) {
        throw 'First-run checks unexpectedly persisted configuration.'
    }
    if (-not (Test-Path -LiteralPath $webviewDirectory)) {
        throw 'Expected default WebView2 persistence directory was not created.'
    }
} finally {
    try {
        if ($process -and -not $process.HasExited) {
            $process.Kill($true)
            $process.WaitForExit()
        }
        if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
        foreach ($folder in @($configDirectory, $webviewDirectory)) {
            if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
        }
    } finally {
        if ($restoreBuild) {
            & npm run tauri -- build --debug --no-bundle
            if ($LASTEXITCODE -ne 0) { throw 'Restoring the normal desktop build failed.' }
        }
    }
}
'PASS: isolated development shell rendered setup controls and four real IPC diagnostics; default WebView2 folder verified; normal build restored.'
