# Download build metadata only. Never install a runtime or alter system settings.
$ErrorActionPreference = 'Stop'
$package = 'microsoft.windowsappsdk.interactiveexperiences'
$version = '1.8.260708001'
$sha256 = '496EEA92D353B5D3601B67353F06DCADD6D2D9B635575ACEBE6E42587DBFAD76'
$root = Join-Path $env:LOCALAPPDATA "Pell/SDK/$version"
if (Test-Path "$root/ready") { return }
$stage = "$root-$([Guid]::NewGuid())"
New-Item -ItemType Directory -Path $stage | Out-Null
$archive = "$stage/sdk.zip"
Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$package/$version/$package.$version.nupkg" -OutFile $archive
if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $sha256) { throw 'SDK checksum mismatch' }
Expand-Archive -LiteralPath $archive -DestinationPath "$stage/content"
New-Item -ItemType File -Path "$stage/content/ready" | Out-Null
Move-Item -LiteralPath "$stage/content" -Destination $root
Remove-Item -LiteralPath $archive
Remove-Item -LiteralPath $stage
