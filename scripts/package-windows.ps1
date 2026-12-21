param([switch]$SkipBuild, [switch]$TestSigning)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Join-Path $PSScriptRoot '..')
if (![Environment]::Is64BitOperatingSystem -or $env:OS -ne 'Windows_NT') { throw "Windows x64 required" }
$version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
$releaseTag = $env:GITHUB_REF_NAME
if ($env:GITHUB_REF_TYPE -eq 'tag') {
    if ($releaseTag -notmatch '^v(?<version>\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$') {
        throw "Invalid release tag: $releaseTag"
    }
    $version = $Matches.version
}
$signed = !!$env:TAURI_SIGNING_PRIVATE_KEY
if ($signed -ne (!!$env:SMARTER_GPT_UPDATE_PUBKEY)) { throw 'Supply both signing keys or neither.' }
if ($TestSigning -and !$signed) { throw 'Missing test signing keys.' }
if (!$SkipBuild) {
    if ($signed -or $env:GITHUB_REF_TYPE -eq 'tag') {
        $override = @{ version = $version }
        if ($signed) {
            $override.bundle = @{ createUpdaterArtifacts = $true }
            $override.plugins = @{ updater = @{ pubkey = $env:SMARTER_GPT_UPDATE_PUBKEY } }
        }
        $override = $override | ConvertTo-Json -Depth 4 -Compress
        $configPath = Join-Path $PWD 'target/release-config.json'
        New-Item -ItemType Directory -Force -Path target | Out-Null
        Set-Content -LiteralPath $configPath -Value $override -Encoding utf8
        pnpm tauri build --config $configPath
    } else {
        pnpm tauri build
    }
}
$stage = New-Item -ItemType Directory -Force -Path "target/package-$([guid]::NewGuid())"
$folder = if ($TestSigning) { 'target/signing-test' } else { 'release' }
$dest = New-Item -ItemType Directory -Force -Path $folder
$setup = "Smarter-GPT-x64-setup.exe"
$file = Get-Item "target/release/bundle/nsis/Smarter GPT_$($version)_x64-setup.exe"
Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $dest $setup)
Copy-Item -LiteralPath 'target/release/smarter-gpt.exe' -Destination (Join-Path $stage 'Smarter GPT.exe')
Set-Content -Path (Join-Path $stage 'portable.flag') -Value $version
$files = @((Join-Path $stage 'Smarter GPT.exe'), (Join-Path $stage 'portable.flag'))
if (Test-Path 'target/release/WebView2Loader.dll') {
    $files += 'target/release/WebView2Loader.dll'
}
Compress-Archive -LiteralPath $files -DestinationPath (Join-Path $dest 'Smarter-GPT-x64-portable.zip') -Force
if ($signed) {
    $sig = Get-Item "$($file.FullName).sig"
    Copy-Item -LiteralPath $sig.FullName -Destination (Join-Path $dest "$setup.sig")
    @{
        version = $version
        pub_date = [DateTime]::UtcNow.ToString('o')
        platforms = @{
            'windows-x86_64' = @{
                signature = (Get-Content -LiteralPath $sig.FullName -Raw).Trim()
                url = "https://github.com/SMYQH/bps/releases/download/v$version/$setup"
            }
        }
    } | ConvertTo-Json -Depth 6 | Set-Content -Path (Join-Path $dest 'latest.json') -Encoding utf8
} elseif ((Test-Path release/latest.json) -or (Test-Path "release/$setup.sig")) {
    throw "Stale update metadata. Use a fresh release directory."
}
Get-ChildItem $dest | Select-Object Name,Length
