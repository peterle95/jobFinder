param(
    [Parameter(Mandatory, Position = 0)]
    [string]$Target
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Target -PathType Leaf)) { throw 'Signing target is missing.' }
if ([string]::IsNullOrWhiteSpace($env:JOBFINDER_CODESIGN_CERTIFICATE_BASE64) -or [string]::IsNullOrWhiteSpace($env:JOBFINDER_CODESIGN_PASSWORD)) {
    throw 'Release signing credentials are unavailable.'
}

$certificate = [IO.Path]::GetTempFileName()
try {
    [IO.File]::WriteAllBytes($certificate, [Convert]::FromBase64String($env:JOBFINDER_CODESIGN_CERTIFICATE_BASE64))
    $signtool = (Get-Command signtool.exe -ErrorAction Stop).Source
    & $signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /f $certificate /p $env:JOBFINDER_CODESIGN_PASSWORD $Target
    if ($LASTEXITCODE -ne 0) { throw 'Authenticode signing failed.' }
} finally {
    if (Test-Path -LiteralPath $certificate) { Remove-Item -LiteralPath $certificate -Force }
}
