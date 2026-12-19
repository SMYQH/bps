$ErrorActionPreference = "Stop"
$root = Join-Path $PSScriptRoot "../release"
$zip = Join-Path $root "Smarter-GPT-x64-portable.zip"
$installer = Join-Path $root "Smarter-GPT-x64-setup.exe"
if (!(Test-Path $zip) -or !(Test-Path $installer)) { throw "Missing Windows artifacts" }
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    $names = $archive.Entries.FullName | Sort-Object
    $expected = 'portable.flag,Smarter GPT.exe'
    if (Test-Path (Join-Path $PSScriptRoot '../target/release/WebView2Loader.dll')) { $expected += ',WebView2Loader.dll' }
    if (($names -join ',') -cne $expected) { throw "Unexpected portable content" }
    $buffer = [IO.MemoryStream]::new()
    $archive.GetEntry('Smarter GPT.exe').Open().CopyTo($buffer)
    $reader = [IO.BinaryReader]::new($buffer)
    $buffer.Position = 60
    $buffer.Position = $reader.ReadInt32() + 4
    if ($reader.ReadUInt16() -ne 0x8664) { throw "Expected AMD64 PE" }
    $buffer.Position = 0
    if ((Get-FileHash -InputStream $buffer).Hash -ne (Get-FileHash (Join-Path $PSScriptRoot '../target/release/smarter-gpt.exe')).Hash) { throw "Portable executable differs from build" }
} finally { $archive.Dispose() }
$files = Get-ChildItem $root -Force
foreach ($file in $files) {
    if ($file.Name -cnotin @("Smarter-GPT-x64-portable.zip","Smarter-GPT-x64-setup.exe","Smarter-GPT-x64-setup.exe.sig","latest.json")) { throw "Unexpected release file" }
}
Write-Output 'Portable AMD64 and artifact allowlist passed.'
