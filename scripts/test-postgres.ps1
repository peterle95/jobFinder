# Run the whole suite once against a fresh loopback-only cluster.
$ErrorActionPreference = 'Stop'
$bin = (Get-ChildItem "$env:ProgramFiles\PostgreSQL" -Directory |
    Where-Object { Test-Path "$($_.FullName)\bin\initdb.exe" } |
    Sort-Object { [int]$_.Name } -Descending | Select-Object -First 1).FullName
if (!$bin) { throw 'PostgreSQL server binaries are required.' }
$dir = New-TemporaryFile
$password = [guid]::NewGuid().ToString('N')
$data = "$($dir.FullName)-pg"
$port = Get-Random -Minimum 20000 -Maximum 40000
$started = $false
try {
    Set-Content $dir.FullName $password -Encoding ascii
    & "$bin\bin\initdb.exe" -D $data -U postgres --auth=scram-sha-256 --pwfile=$dir --locale=C --encoding=UTF8
    if ($LASTEXITCODE) { throw 'initdb failed' }
    # This cluster is discarded after one run; avoid flushing every fixture write to disk.
    & "$bin\bin\pg_ctl.exe" -D $data -l "$data\server.log" -o "-F -h 127.0.0.1 -p $port" -w start
    if ($LASTEXITCODE) { throw 'PostgreSQL startup failed' }
    $started = $true
    $env:JOBFINDER_TEST_DATABASE_URL = "postgres://postgres:$password@127.0.0.1:$port/postgres"
    cargo test --locked --manifest-path src-tauri/Cargo.toml -j 2
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
} finally {
    Remove-Item Env:JOBFINDER_TEST_DATABASE_URL -ErrorAction SilentlyContinue
    Remove-Item $dir.FullName
    if ($started) {
        & "$bin\bin\pg_ctl.exe" -D $data -m fast -w stop
        if ($LASTEXITCODE) { throw 'PostgreSQL shutdown failed' }
    }
    if (Test-Path $data) { Remove-Item -Recurse -Force -LiteralPath $data }
}
