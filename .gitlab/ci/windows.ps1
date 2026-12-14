$ErrorActionPreference = 'Stop'
. C:/miwork-ci/tools/enter-environment.ps1

if ($env:FILEFORGE_PLATFORM -eq 'win32-arm64') {
    $state = Get-Content C:/miwork-ci/environment.json -Raw | ConvertFrom-Json
    & $state.devShell -Arch arm64 -HostArch amd64 -SkipAutomaticLocation
    if (-not $? -or $env:VSCMD_ARG_TGT_ARCH -ne 'arm64') {
        throw 'Install and enable Visual Studio ARM64 C++ tools'
    }
    Get-Command cl.exe, link.exe -ErrorAction Stop | Out-Null
}
$env:RUSTFLAGS = '-C target-feature=+crt-static'
$env:FILEFORGE_PREPARED_RUST = '1'
$env:CARGO_HOME = Join-Path $env:CI_PROJECT_DIR 'target/gitlab-ci/cargo'
$env:TEMP = Join-Path $env:CI_PROJECT_DIR 'target/gitlab-ci/tmp'
$env:TMP = $env:TEMP
New-Item -ItemType Directory -Force $env:TEMP | Out-Null

if ($env:CORE_SIGNING -ne 'unsigned' -and $env:CORE_WINDOWS_SIGNING -ne 'unsigned') {
    if (-not $env:FILEFORGE_WINDOWS_CERT_SHA1) {
        $env:FILEFORGE_WINDOWS_CERT_SHA1 = if ($env:MIWORK_SIGN_SHA1) {
            $env:MIWORK_SIGN_SHA1
        } else {
            $env:MIWORK_WINDOWS_CERT_THUMBPRINT
        }
    }
    $fingerprint = ([string]$env:FILEFORGE_WINDOWS_CERT_SHA1).Trim()
    if ($fingerprint -and $fingerprint -notmatch '^[A-Fa-f0-9]{40}$') {
        throw 'Invalid FILEFORGE_WINDOWS_CERT_SHA1'
    }
    $locations = @('CurrentUser', 'LocalMachine')
    if ($env:FILEFORGE_WINDOWS_CERT_STORE) {
        if ($env:FILEFORGE_WINDOWS_CERT_STORE -notin $locations) {
            throw 'FILEFORGE_WINDOWS_CERT_STORE must be CurrentUser or LocalMachine'
        }
        $locations = @($env:FILEFORGE_WINDOWS_CERT_STORE)
    }
    $now = Get-Date
    $certificates = @(foreach ($location in $locations) {
        Get-ChildItem "Cert:\$location\My" -CodeSigningCert |
            Where-Object {
                $_.HasPrivateKey -and $_.NotBefore -le $now -and $_.NotAfter -gt $now -and
                (-not $fingerprint -or $_.Thumbprint -eq $fingerprint)
            } |
            ForEach-Object { [pscustomobject]@{ Thumbprint = $_.Thumbprint; Location = $location } }
    })
    $identities = @($certificates | Group-Object Thumbprint)
    if ($identities.Count -eq 0) {
        if ($fingerprint) { throw 'The configured Windows signing certificate is unavailable to the runner account' }
        throw 'The runner account has no valid Windows code-signing certificate with a private key'
    }
    if ($identities.Count -ne 1) {
        throw 'Select one usable Windows code-signing certificate via FILEFORGE_WINDOWS_CERT_SHA1'
    }
    $identity = $identities[0].Group[0]
    $env:FILEFORGE_WINDOWS_CERT_SHA1 = $identity.Thumbprint
    $env:FILEFORGE_WINDOWS_CERT_STORE = $identity.Location
}

# Avoid the Microsoft Store alias. An isolated, verified Python is safe to use
# on the same runner account as MiWork, for either cross-build target.
$fileforgePython = $null
$pythonLauncher = (Get-Command py.exe -ErrorAction SilentlyContinue).Source
$pythonCandidates = @($env:FILEFORGE_PYTHON)
if ($pythonLauncher -and $pythonLauncher -notmatch '[\\/]WindowsApps[\\/]') {
    foreach ($version in @('-3.13', '-3.12', '-3.11')) {
        $candidate = & $pythonLauncher $version -c 'import sys; print(sys.executable)' 2>$null
        if ($LASTEXITCODE -eq 0) { $pythonCandidates += $candidate }
    }
}
$pythonCandidates += @(Get-Command python.exe -All -ErrorAction SilentlyContinue |
    Select-Object -ExpandProperty Source)
foreach ($candidate in ($pythonCandidates | Where-Object { $_ } | Select-Object -Unique)) {
    if ($candidate -match '[\\/]WindowsApps[\\/]' -or -not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
    & $candidate -c 'import tomllib' 2>$null
    if ($LASTEXITCODE -eq 0) { $fileforgePython = $candidate; break }
}
if (-not $fileforgePython) {
    $toolDir = Join-Path $env:CI_PROJECT_DIR 'target/gitlab-ci/python'
    New-Item -ItemType Directory -Force $toolDir | Out-Null
    $asset = '20261110/cpython-3.12.16+20261110-x86_64-pc-windows-msvc-install_only_stripped.tar.gz'
    $mirror = "https://registry.npmmirror.com/-/binary/python-build-standalone/$asset"
    $upstream = "https://github.com/astral-sh/python-build-standalone/releases/download/$asset"
    $sha = '355ee61b8207b91574491b1c6dc9b0ebb4408fc56bfafe498f3ef439314b52dc'
    $archive = Join-Path $toolDir 'cpython.tar.gz'
    $download = @('--proto', '=https', '--tlsv1.2', '--fail', '--silent', '--show-error',
        '--location', '--connect-timeout', '10')
    & curl.exe @download --max-time 45 -o $archive $mirror
    if ($LASTEXITCODE -ne 0) { & curl.exe @download --max-time 90 -o $archive $upstream }
    if ($LASTEXITCODE -ne 0) { throw 'FileForge Python download failed' }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $sha) {
        throw 'FileForge Python checksum mismatch'
    }
    & tar.exe -xzf $archive -C $toolDir
    if ($LASTEXITCODE -ne 0) { throw 'FileForge Python extraction failed' }
    $fileforgePython = Join-Path $toolDir 'python/python.exe'
}
