# Run after: npm run tauri -- build --debug --no-bundle
# Build with a disposable identifier: Windows Known Folders ignore APPDATA env overrides.
# Restore the normal build afterward; never load the user's jobFinder configuration.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$exe = Join-Path $PSScriptRoot '../src-tauri/target/debug/jobfinder.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw 'Build the no-bundle debug app first.' }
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
    $restoreBuild = $true
    $overlay = @{ identifier = $identifier } | ConvertTo-Json -Compress
    & npm run tauri -- build --debug --no-bundle --config $overlay
    if ($LASTEXITCODE -ne 0) { throw 'Building the disposable desktop smoke app failed.' }
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $root
    $start.Environment['PATH'] = ''
    # Test the default profile location. Custom WEBVIEW2_USER_DATA_FOLDER values
    # are rejected at startup before any window starts (unit-tested); clearing
    # here selects the default folder under test, it does not weaken that check.
    $start.Environment.Remove('WEBVIEW2_USER_DATA_FOLDER') | Out-Null
    $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = '--force-renderer-accessibility'
    $process = [Diagnostics.Process]::Start($start)
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    $names = @()
    $window = $null
    do {
        if ($process.HasExited) { throw "Desktop exited early: $($process.ExitCode)" }
        $process.Refresh()
        if ($process.MainWindowHandle -ne 0) {
            $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            $elements = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
            $names = @($elements | ForEach-Object { $_.Current.Name })
            if ($names -contains 'Evaluate one posting') { break }
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($names -notcontains 'Evaluate one posting') { throw 'Initial Evaluation screen did not render.' }
    $settings = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, 'Open settings'))
    if ($null -eq $settings) { throw 'Settings button was not available.' }
    ([System.Windows.Automation.InvokePattern]$settings.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)).Invoke()
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        if ($process.HasExited) { throw "Desktop exited early: $($process.ExitCode)" }
        $process.Refresh()
        if ($process.MainWindowHandle -ne 0) {
            $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            $elements = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
            $names = @($elements | ForEach-Object { $_.Current.Name })
            if (($names -contains 'Local workspace') -and ($names -match 'Save valid local settings before verifying Evaluation storage')) { break }
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    foreach ($expected in @('Local workspace', 'Save & check setup', 'Obsidian repository', 'OpenCode working directory', 'OpenCode executable', 'Career-material files')) {
        if ($names -notcontains $expected) { throw "Production shell control missing: $expected" }
    }
    $actualExecutable = $null
    foreach ($element in $elements) {
        if ($element.Current.Name -ne 'OpenCode executable') { continue }
        try {
            $actualExecutable = ([System.Windows.Automation.ValuePattern]$element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)).Current.Value
            break
        } catch {}
    }
    if ($actualExecutable -ne (Join-Path $env:APPDATA 'npm\node_modules\opencode-ai\bin\opencode.exe')) { throw 'OpenCode executable default is incorrect.' }
    foreach ($expected in @('No saved configuration', 'OpenCode executable was not found', 'Save valid local settings before checking PostgreSQL', 'Save valid local settings before verifying Evaluation storage')) {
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
            $deadline = [DateTime]::UtcNow.AddSeconds(10)
            while (Test-Path -LiteralPath $folder) {
                try { Remove-Item -LiteralPath $folder -Recurse -Force -ErrorAction Stop }
                catch {
                    if ([DateTime]::UtcNow -ge $deadline) { throw }
                    Start-Sleep -Milliseconds 250
                }
            }
        }
    } finally {
        if ($restoreBuild) {
            & npm run tauri -- build --debug --no-bundle
            if ($LASTEXITCODE -ne 0) { throw 'Restoring the normal desktop build failed.' }
        }
    }
}
'PASS: isolated development shell rendered setup controls and four real IPC diagnostics; default WebView2 folder verified; normal build restored.'
