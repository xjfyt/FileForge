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

if ($env:CORE_SIGNING -ne 'unsigned' -and $env:CORE_WINDOWS_SIGNING -ne 'unsigned' -and
    -not $env:FILEFORGE_WINDOWS_CERT_SHA1) {
    $now = Get-Date
    $certificates = @(foreach ($location in @('CurrentUser', 'LocalMachine')) {
        Get-ChildItem "Cert:\$location\My" -CodeSigningCert |
            Where-Object { $_.HasPrivateKey -and $_.NotBefore -le $now -and $_.NotAfter -gt $now } |
            ForEach-Object { [pscustomobject]@{ Thumbprint = $_.Thumbprint; Location = $location } }
    })
    $identities = @($certificates | Group-Object Thumbprint)
    if ($identities.Count -ne 1) {
        throw 'Select one usable Windows code-signing certificate via FILEFORGE_WINDOWS_CERT_SHA1'
    }
    $identity = $identities[0].Group[0]
    $env:FILEFORGE_WINDOWS_CERT_SHA1 = $identity.Thumbprint
    $env:FILEFORGE_WINDOWS_CERT_STORE = $identity.Location
}
