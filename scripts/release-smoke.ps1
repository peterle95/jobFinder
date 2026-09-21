# Requires release-signing environment variables and an interactive Windows desktop.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = Join-Path $PSScriptRoot '..'
$temp = Join-Path ([IO.Path]::GetTempPath()) ('jobfinder-release-smoke-' + [guid]::NewGuid())
$identifier = 'local.jobfinder.release-smoke.' + [guid]::NewGuid().ToString('N')
$productName = 'jobFinder Release Smoke ' + [guid]::NewGuid().ToString('N')
$configDirectory = Join-Path ([Environment]::GetFolderPath('ApplicationData')) $identifier
$webviewDirectory = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) $identifier

function Assert-Launch([bool]$requireSavedConfig = $false) {
    $process = Start-Process -FilePath (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) "$productName\jobfinder.exe") -PassThru
    try {
        $deadline = [DateTime]::UtcNow.AddSeconds(30)
        do {
            if ($process.HasExited) { throw "Installed app exited early: $($process.ExitCode)" }
            $process.Refresh()
            if ($process.MainWindowHandle -ne 0) {
                $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
                $names = @($window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name })
                if (($names -contains 'Make yourself at home') -and (!$requireSavedConfig -or $names -match 'Saved nonsecret settings and directory boundaries are valid')) { return }
            }
            Start-Sleep -Milliseconds 250
        } while ([DateTime]::UtcNow -lt $deadline)
        throw 'Installed app did not render the setup shell.'
    } finally {
        if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() }
    }
}

function Build-Installer([string]$version) {
    $overlay = @{ identifier = $identifier; productName = $productName; version = $version } | ConvertTo-Json -Compress
    & npm run tauri -- build --bundles nsis --ci --ignore-version-mismatches --config $overlay | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "Building $version installer failed." }
    $installer = Join-Path (Join-Path $root 'src-tauri/target/release/bundle/nsis') "${productName}_${version}_x64-setup.exe"
    if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) { throw "Installer for $version was not produced." }
    if ((Get-AuthenticodeSignature -LiteralPath $installer).Status -ne 'Valid') { throw "Installer for $version is not validly signed." }
    return $installer
}

try {
    New-Item -ItemType Directory -Path $temp | Out-Null
    $first = Join-Path $temp 'first-setup.exe'
    Copy-Item -LiteralPath (Build-Installer '0.1.0') -Destination $first
    & $first /S
    if ($LASTEXITCODE -ne 0) { throw 'Initial installer run failed.' }
    Assert-Launch
    $sources = Join-Path $temp 'sources'
    $working = Join-Path $temp 'working'
    New-Item -ItemType Directory -Path $sources, $working | Out-Null
    New-Item -ItemType Directory -Path $configDirectory -Force | Out-Null
    $config = Join-Path $configDirectory 'config.json'
    $expectedConfig = @{
        schemaVersion = 2
        repository = $sources; workingDirectory = $working; careerMaterialPaths = @()
        dbHost = '127.0.0.1'; dbPort = 5432; dbName = 'disposable'; dbUser = 'test_user'
    } | ConvertTo-Json -Compress
    [IO.File]::WriteAllText($config, $expectedConfig)
    & (Build-Installer '0.1.1') /S
    if ($LASTEXITCODE -ne 0) { throw 'Upgrade installer run failed.' }
    if (-not (Test-Path -LiteralPath $config) -or [IO.File]::ReadAllText($config) -ne $expectedConfig) { throw 'Upgrade changed saved configuration.' }
    Assert-Launch $true
} finally {
    $uninstaller = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) "$productName\uninstall.exe"
    if (Test-Path -LiteralPath $uninstaller) { & $uninstaller /S }
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
    if (Test-Path -LiteralPath $configDirectory) { Remove-Item -LiteralPath $configDirectory -Recurse -Force }
    if (Test-Path -LiteralPath $webviewDirectory) { Remove-Item -LiteralPath $webviewDirectory -Recurse -Force }
}
'PASS: signed NSIS installer launched and completed an in-place upgrade without removing per-user configuration.'
