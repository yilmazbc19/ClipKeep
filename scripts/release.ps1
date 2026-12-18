$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

Write-Host ""
Write-Host "==========================================" -ForegroundColor Cyan
Write-Host "   ClipKeep Otomatik Surum Yayinlayici    " -ForegroundColor Cyan
Write-Host "==========================================" -ForegroundColor Cyan
Write-Host ""

# 1. Mevcut surumu package.json icinden oku
$pkgPath = Join-Path $repoRoot "package.json"
$pkgRaw = Get-Content $pkgPath -Raw -Encoding UTF8
if ($pkgRaw -notmatch '"version"\s*:\s*"(\d+)\.(\d+)\.(\d+)"') {
    Write-Host "HATA: package.json icinde surum numarasi bulunamadi!" -ForegroundColor Red
    exit 1
}
$major = [int]$Matches[1]
$minor = [int]$Matches[2]
$patch = [int]$Matches[3]
$oldVer = "$major.$minor.$patch"
$newVer = "$major.$minor.$($patch + 1)"
$tag = "v$newVer"

Write-Host "Mevcut surum : $oldVer" -ForegroundColor Gray
Write-Host "Yeni surum   : $newVer ($tag)" -ForegroundColor Green
Write-Host ""

# 2. Degisiklik kontrolu
$changes = git status --porcelain
if (-not $changes) {
    $ans = Read-Host "Bekleyen kod degisikligi yok. Yine de $tag olarak yayinlansin mi? (E/H)"
    if ($ans -notin @("E", "e", "Y", "y")) {
        Write-Host "Iptal edildi." -ForegroundColor Yellow
        exit 0
    }
}

$note = Read-Host "Kisa guncelleme notu (bos birakirsan 'Yeni guncelleme' yazilir)"
if ([string]::IsNullOrWhiteSpace($note)) {
    $note = "Yeni guncelleme"
}

# 3. Tum surum dosyalarini guncelle
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

$pkgUpdated = [regex]::Replace($pkgRaw, '"version"\s*:\s*"\d+\.\d+\.\d+"', "`"version`": `"$newVer`"", 1)
[System.IO.File]::WriteAllText($pkgPath, $pkgUpdated, $utf8NoBom)

$cargoPath = Join-Path $repoRoot "src-tauri\Cargo.toml"
$cargoRaw = Get-Content $cargoPath -Raw -Encoding UTF8
$cargoUpdated = [regex]::Replace($cargoRaw, '(?m)^version\s*=\s*"\d+\.\d+\.\d+"', "version = `"$newVer`"", 1)
[System.IO.File]::WriteAllText($cargoPath, $cargoUpdated, $utf8NoBom)

$tauriConfPath = Join-Path $repoRoot "src-tauri\tauri.conf.json"
$tauriConfRaw = Get-Content $tauriConfPath -Raw -Encoding UTF8
$tauriConfUpdated = [regex]::Replace($tauriConfRaw, '"version"\s*:\s*"\d+\.\d+\.\d+"', "`"version`": `"$newVer`"", 1)
[System.IO.File]::WriteAllText($tauriConfPath, $tauriConfUpdated, $utf8NoBom)

$ipcPath = Join-Path $repoRoot "src\lib\ipc.ts"
$ipcRaw = Get-Content $ipcPath -Raw -Encoding UTF8
$ipcUpdated = [regex]::Replace($ipcRaw, 'export const APP_VERSION = "\d+\.\d+\.\d+";', "export const APP_VERSION = `"$newVer`";", 1)
[System.IO.File]::WriteAllText($ipcPath, $ipcUpdated, $utf8NoBom)

Write-Host ""
Write-Host "Surum dosyalari $newVer olarak guncellendi." -ForegroundColor Green

# 4. Git commit, tag ve push
git add -A
if ($LASTEXITCODE -ne 0) { throw "git add basarisiz oldu." }

git commit -m "chore(release): $tag - $note"
if ($LASTEXITCODE -ne 0) { throw "git commit basarisiz oldu." }

git tag $tag
if ($LASTEXITCODE -ne 0) { throw "git tag basarisiz oldu." }

Write-Host "GitHub'a gonderiliyor..." -ForegroundColor Cyan
git push origin main $tag
if ($LASTEXITCODE -ne 0) { throw "git push basarisiz oldu." }

Write-Host ""
Write-Host "BASARILI! $tag GitHub'a gonderildi." -ForegroundColor Green
Write-Host "GitHub Actions birkaç dakika icinde yeni ClipKeep-Setup.exe dosyasini yayinlayacak:" -ForegroundColor Gray
Write-Host "https://github.com/yilmazbc19/ClipKeep/releases" -ForegroundColor Cyan
Write-Host ""
