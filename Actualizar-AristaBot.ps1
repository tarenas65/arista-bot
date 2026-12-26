param([switch]$Build)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$target = Join-Path $root 'rust\target\release\arista-bot.exe'
$releaseExe = Join-Path $root 'release\arista-bot.exe'
$icon = Join-Path $root 'arista-bot.ico'

if ($Build) {
	Push-Location $root
	try {
		cargo build --release --manifest-path rust\Cargo.toml
		if ($LASTEXITCODE -ne 0) { throw "cargo build fallo con codigo $LASTEXITCODE" }
	} finally {
		Pop-Location
	}
}

if (-not (Test-Path $target)) { throw "No existe $target" }
Copy-Item $target $releaseExe -Force

$shortcuts = @(
	(Join-Path ([Environment]::GetFolderPath('Desktop')) 'Arista Bot.lnk'),
	(Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs\Arista Bot.lnk')
)

foreach ($lnk in $shortcuts) {
	$dir = Split-Path $lnk -Parent
	if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
	$shell = New-Object -ComObject WScript.Shell
	$shortcut = $shell.CreateShortcut($lnk)
	$shortcut.TargetPath = $releaseExe
	$shortcut.WorkingDirectory = Join-Path $root 'release'
	$shortcut.IconLocation = "$icon,0"
	$shortcut.Description = 'Arista Bot Automation Console'
	$shortcut.Save()

	try {
		$folder = $shell.Namespace((Split-Path $lnk -Parent))
		$item = $folder.ParseName((Split-Path $lnk -Leaf))
		$verbs = @($item.Verbs() | ForEach-Object { $_ })
		$pin = $verbs | Where-Object { $_.Name -match 'Pin|Anclar|barra de tareas|taskbar' } | Select-Object -First 1
		if ($pin) { $pin.DoIt(); Write-Host "Acceso directo anclado: $lnk" }
	} catch {
		Write-Warning "Windows no permitió anclar automáticamente: $lnk"
	}
}

$processes = Get-Process -Name arista-bot -ErrorAction SilentlyContinue
if ($processes) {
	Write-Warning 'Arista Bot estaba activo. Se conserva el acceso directo nuevo, pero debes reiniciarlo manualmente.'
}

Write-Host "Ejecutable actualizado: $releaseExe"
Write-Host "Icono: $icon"
Write-Host "Accesos directos: $($shortcuts -join '; ')"
