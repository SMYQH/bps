param([switch]$TestSigning)
$ErrorActionPreference = "Stop"
function Test-ApplicationManifest([IO.Stream]$Stream) {
    $Stream.Position = 0
    $pe = [System.Reflection.PortableExecutable.PEReader]::new(
        $Stream, [System.Reflection.PortableExecutable.PEStreamOptions]::LeaveOpen)
    try {
        $resources = $pe.GetSectionData($pe.PEHeaders.PEHeader.ResourceTableDirectory.RelativeVirtualAddress)
        $reader = $resources.GetReader()
        # Follow the PE resource tree by type, name and language. Windows resource
        # APIs can hide duplicate entries with the same ID and language.
        $offset = 0
        foreach ($id in @(24, 1, $null)) {
            $reader.Offset = $offset + 12
            $count = $reader.ReadUInt16() + $reader.ReadUInt16()
            $entries = @(for ($i = 0; $i -lt $count; $i++) {
                $key = $reader.ReadUInt32()
                $value = $reader.ReadUInt32()
                if ($null -eq $id -or $key -eq $id) { $value }
            })
            if ($entries.Count -ne 1 -or ($id -ne 24 -and $count -ne 1)) {
                throw "Expected exactly one application manifest resource"
            }
            $offset = $entries[0] -band 0x7fffffff
        }
        $reader.Offset = $offset
        $data = $pe.GetSectionData($reader.ReadInt32()).GetReader()
        [xml]$manifest = $data.ReadUTF8($reader.ReadInt32())
        $assembly = $manifest.assembly
        $controls = $assembly.dependency.dependentAssembly.assemblyIdentity
        $level = $assembly.trustInfo.security.requestedPrivileges.requestedExecutionLevel
        if ($controls.name -ne 'Microsoft.Windows.Common-Controls' -or $controls.version -ne '6.0.0.0' -or
            $level.level -ne 'asInvoker' -or $level.uiAccess -ne 'false' -or
            $assembly.application.windowsSettings.longPathAware.InnerText -ne 'true') {
            throw "Missing Common Controls v6, asInvoker or longPathAware in application manifest"
        }
    } finally { $pe.Dispose() }
}

$root = Join-Path $PSScriptRoot $(if ($TestSigning) { "../target/signing-test" } else { "../release" })
$zip = Join-Path $root "Smarter-GPT-x64-portable.zip"
$installer = Join-Path $root "Smarter-GPT-x64-setup.exe"
if (!(Test-Path $zip) -or !(Test-Path $installer)) { throw "Missing Windows artifacts" }
$version = (Get-Content -Raw (Join-Path $PSScriptRoot '../src-tauri/tauri.conf.json') | ConvertFrom-Json).version
if ($env:GITHUB_REF_TYPE -eq 'tag') {
    if ($env:GITHUB_REF_NAME -cnotmatch '^v(.+)$') { throw 'Missing release version' }
    $version = $Matches[1]
}
$exe = Join-Path $PSScriptRoot '../target/release/smarter-gpt.exe'
foreach ($binary in @($installer, $exe)) {
    if ((Get-Item -LiteralPath $binary).VersionInfo.ProductVersion -cne $version) {
        throw "Expected version $version in $binary"
    }
}
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    $names = $archive.Entries.FullName | Sort-Object
    $expected = 'portable.flag,Smarter GPT.exe'
    if (Test-Path (Join-Path $PSScriptRoot '../target/release/WebView2Loader.dll')) { $expected += ',WebView2Loader.dll' }
    if (($names -join ',') -cne $expected) { throw "Unexpected portable content" }
    $flag = [IO.StreamReader]::new($archive.GetEntry('portable.flag').Open())
    try {
        if ($flag.ReadToEnd().Trim() -cne $version) { throw "Unexpected portable version" }
    } finally { $flag.Dispose() }
    $buffer = [IO.MemoryStream]::new()
    $archive.GetEntry('Smarter GPT.exe').Open().CopyTo($buffer)
    $reader = [IO.BinaryReader]::new($buffer)
    $buffer.Position = 60
    $buffer.Position = $reader.ReadInt32() + 4
    if ($reader.ReadUInt16() -ne 0x8664) { throw "Expected AMD64 PE" }
    Test-ApplicationManifest $buffer
    $buffer.Position = 0
    if ((Get-FileHash -InputStream $buffer).Hash -ne (Get-FileHash (Join-Path $PSScriptRoot '../target/release/smarter-gpt.exe')).Hash) { throw "Portable executable differs from build" }
} finally { $archive.Dispose() }
$files = Get-ChildItem $root -Force
foreach ($file in $files) {
    if ($file.Name -cnotin @("Smarter-GPT-x64-portable.zip","Smarter-GPT-x64-setup.exe","Smarter-GPT-x64-setup.exe.sig","latest.json")) { throw "Unexpected release file" }
}
$manifest = Join-Path $root 'latest.json'
$signature = "$installer.sig"
if (($TestSigning -and !(Test-Path -LiteralPath $manifest)) -or
    (Test-Path -LiteralPath $manifest) -ne (Test-Path -LiteralPath $signature)) {
    throw 'Incomplete updater artifacts'
}
if (Test-Path -LiteralPath $manifest) {
    $feed = Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json
    $platform = $feed.platforms.'windows-x86_64'
    if ($feed.version -cne $version -or !$platform.signature -or $platform.signature -cne (Get-Content -LiteralPath $signature -Raw).Trim() -or
        $platform.url -cne "https://github.com/SMYQH/bps/releases/download/v$($feed.version)/Smarter-GPT-x64-setup.exe") {
        throw 'Invalid Windows updater metadata'
    }
    Push-Location (Join-Path $PSScriptRoot '..')
    try {
        cargo run --locked --quiet -p smarter-gpt --example verify_update -- $installer $signature
        if ($LASTEXITCODE) { throw 'Invalid installer signature' }
    } finally { Pop-Location }
}
Write-Output 'Portable AMD64, application manifest, updater metadata and artifact allowlist passed.'
