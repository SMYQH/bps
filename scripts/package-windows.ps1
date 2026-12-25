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
$folder = if ($TestSigning) { 'target/signing-test' } else { 'release' }
$setup = "Smarter-GPT-x64-setup.exe"
$portable = 'Smarter-GPT-x64-portable.zip'
$artifacts = @($setup, $portable, "$setup.sig", 'latest.json')
$target = (Resolve-Path -LiteralPath 'target').Path
$stage = New-Item -ItemType Directory -Path (Join-Path $target "package-$([guid]::NewGuid())")
try {
    $dest = New-Item -ItemType Directory -Path (Join-Path $stage 'output')
    $file = Get-Item "target/release/bundle/nsis/Smarter GPT_$($version)_x64-setup.exe"
    Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $dest $setup)
    Copy-Item -LiteralPath 'target/release/smarter-gpt.exe' -Destination (Join-Path $stage 'Smarter GPT.exe')
    foreach ($binary in @((Join-Path $dest $setup), (Join-Path $stage 'Smarter GPT.exe'))) {
        $actual = (Get-Item -LiteralPath $binary).VersionInfo.ProductVersion
        if ($actual -cne $version) { throw "Expected version $version, found '$actual' in $binary" }
    }
    Set-Content -Path (Join-Path $stage 'portable.flag') -Value $version
    $files = @((Join-Path $stage 'Smarter GPT.exe'), (Join-Path $stage 'portable.flag'))
    if (Test-Path 'target/release/WebView2Loader.dll') {
        $files += 'target/release/WebView2Loader.dll'
    }
    Compress-Archive -LiteralPath $files -DestinationPath (Join-Path $dest $portable) -Force
    if ($signed) {
        $sig = Get-Item "$($file.FullName).sig"
        $stagedSignature = Join-Path $dest "$setup.sig"
        Copy-Item -LiteralPath $sig.FullName -Destination $stagedSignature
        cargo run --locked --quiet -p smarter-gpt --example verify_update -- (Join-Path $dest $setup) $stagedSignature
        if ($LASTEXITCODE) { throw 'Invalid installer signature' }
        @{
            version = $version
            pub_date = [DateTime]::UtcNow.ToString('o')
            platforms = @{
                'windows-x86_64' = @{
                    signature = (Get-Content -LiteralPath $stagedSignature -Raw).Trim()
                    url = "https://github.com/SMYQH/bps/releases/download/v$version/$setup"
                }
            }
        } | ConvertTo-Json -Depth 6 | Set-Content -Path (Join-Path $dest 'latest.json') -Encoding utf8
    }

    # Build everything before replacing a previous release. Never remove unrelated files.
    $out = New-Item -ItemType Directory -Force -Path $folder
    if ($out.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Invalid package directory" }
    $old = Get-ChildItem -LiteralPath $out.FullName -Force
    foreach ($entry in $old) {
        if ($entry.PSIsContainer -or $entry.Name -cnotin $artifacts -or
            ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected package entry: $($entry.Name)"
        }
    }
    # Keep the complete previous directory outside staging until publication succeeds.
    $backup = Join-Path $target "previous-release-$([guid]::NewGuid())"
    [IO.Directory]::Move($out.FullName, $backup)
    try {
        [IO.Directory]::Move($dest.FullName, $out.FullName)
    } catch {
        try { [IO.Directory]::Move($backup, $out.FullName) }
        catch { throw "Publication and rollback failed. Previous release retained at $backup" }
        throw
    }
    try {
        foreach ($entry in $old) {
            [IO.File]::Delete((Join-Path $backup $entry.Name))
        }
        [IO.Directory]::Delete($backup)
    } catch {
        Write-Warning "Published successfully. Previous files still in use at $backup"
    }
    Get-ChildItem -LiteralPath $out.FullName | Select-Object Name,Length
} finally {
    $path = (Resolve-Path -LiteralPath $stage.FullName).Path
    if ((Split-Path -Parent $path) -ne $target -or $path -ne $stage.FullName -or
        ($stage.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Invalid staging directory" }
    Remove-Item -LiteralPath $path -Force -Recurse
}
