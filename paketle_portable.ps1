$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$exePath = Join-Path $root "panom-windows.exe"
if (-not (Test-Path $exePath)) {
  $exePath = Join-Path $root "src-tauri\target\release\panom-windows.exe"
}
if (-not (Test-Path $exePath)) {
  throw "panom-windows.exe bulunamadi. Once 'pnpm tauri build --no-bundle' calistirin."
}
$outDir = Join-Path $root "dist-release"
$stageDir = Join-Path $outDir "panom-windows-portable"
$zipPath = Join-Path $outDir "panom-windows-portable.zip"

if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

Copy-Item -Path $exePath -Destination (Join-Path $stageDir "panom-windows.exe") -Force
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText((Join-Path $stageDir "portable.flag"), "portable=1`n", $utf8NoBom)
[System.IO.File]::WriteAllText((Join-Path $stageDir "README-PORTABLE.txt"), @"
Panom Windows - Tasinabilir (Portable) Surum
=============================================
1. portable.flag dosyasi ayni klasorde bulundugu surece tum veritabani, kasa ve ayarlar
   bu klasorun icindeki data\ altinda saklanir (Windows kayit defteri/AppData kirletilmez).
2. Baslatmak icin panom-windows.exe dosyasini calistirin.
3. Sessiz tepsi baslangici icin: panom-windows.exe --minimized
"@, $utf8NoBom)

Compress-Archive -Path "$stageDir\*" -DestinationPath $zipPath -CompressionLevel Optimal
Remove-Item -Recurse -Force $stageDir
$hash = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash
$bytes = (Get-Item $zipPath).Length
Write-Output "PORTABLE_ZIP=$zipPath"
Write-Output "PORTABLE_BYTES=$bytes"
Write-Output "PORTABLE_SHA256=$hash"
