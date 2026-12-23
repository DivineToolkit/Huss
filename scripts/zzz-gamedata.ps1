<#
Runs one step of the ZZZ game-data scan in scripts/zzz-gamedata.cs (compiled here with Add-Type) against the game's
own files, read in place. Called by scripts/zzz-prefab-index.py, which splits the work over processes; it can also be
run by hand.

  pwsh -NoProfile -File scripts/zzz-gamedata.ps1 <Data dir> scan    <blocks.txt> <out prefix>
      blocks.txt: one block key per line ("P/<n>", "P/Data/<n>", "S/<n>", "S/Data/<n>"); writes
      <out prefix>.cabs.tsv (block, CAB, objects), .anims.tsv (block, CAB, Animator pid, GameObject name, avatar CAB,
      avatar pid, GameObject pid), .meshes.tsv (block, CAB, pid, name, bytes), .errors.tsv
  pwsh -NoProfile -File scripts/zzz-gamedata.ps1 <Data dir> prefabs <win.tsv> <jobs.tsv> <out.tsv> <paths.tsv>
      win.tsv: CAB -> winning block key; jobs.tsv: agent, block key, CAB, Animator GameObject pid; paths.tsv: asset
      path hash -> block key, CAB (from the game's bundle index); writes the walk lines documented in Prefabs()
  pwsh -NoProfile -File scripts/zzz-gamedata.ps1 <Data dir> hashes  <win.tsv> <jobs.tsv> <out.tsv>
      jobs.tsv: block key, CAB, Mesh pid; writes the five 3DMigoto buffer hashes of each mesh (replay/table.rs rule)

<Data dir> is ...\ZenlessZoneZero Game\ZenlessZoneZero_Data. Needs AnimeStudio at
%LOCALAPPDATA%\SkinShot Studio\zzz\tools\AnimeStudio\bin (Huss installs it) and PowerShell 7. Set $env:ZZZ_ASBASE to
a writable folder holding a copy of AnimeStudio's CNKeys.json (AnimeStudio reads its config from the app base dir);
default: a folder next to the outputs.
#>
param([Parameter(Mandatory)][string]$Data, [Parameter(Mandatory)][string]$Mode, [string]$A, [string]$B, [string]$C, [string]$D)
$ErrorActionPreference = 'Stop'
$bin = "$env:LOCALAPPDATA\SkinShot Studio\zzz\tools\AnimeStudio\bin"
$asbase = if ($env:ZZZ_ASBASE) { $env:ZZZ_ASBASE } else { Join-Path ([IO.Path]::GetTempPath()) 'zzz-asbase' }
if (-not (Test-Path "$asbase\CNKeys.json")) { New-Item -ItemType Directory -Force $asbase | Out-Null; Copy-Item "$bin\CNKeys.json" $asbase }
[AppContext]::SetData('APP_CONTEXT_BASE_DIRECTORY', $asbase.TrimEnd('\') + '\')
[void][Reflection.Assembly]::LoadFrom("$bin\AnimeStudio.dll")
if (-not ('ZG' -as [type])) {
  Add-Type -IgnoreWarnings -ReferencedAssemblies "$bin\AnimeStudio.dll", 'System.Collections', 'System.Linq', 'System.Runtime', 'System.Runtime.Intrinsics', 'System.Console' -TypeDefinition (Get-Content -Raw (Join-Path $PSScriptRoot 'zzz-gamedata.cs'))
}
[ZG]::PRoot = Join-Path $Data 'Persistent\Blocks'
[ZG]::SRoot = Join-Path $Data 'StreamingAssets\Blocks'
$sw = [Diagnostics.Stopwatch]::StartNew()
switch ($Mode) {
  'scan' { [ZG]::MaxOpen = 2; [ZG]::Scan($A, $B) }
  'prefabs' { [ZG]::MaxOpen = 96; [ZG]::LoadWin($A); [ZG]::LoadPaths($D); [ZG]::Prefabs($B, $C) }
  'hashes' { [ZG]::MaxOpen = 8; [ZG]::LoadWin($A); [ZG]::Hashes($B, $C) }
  'findclass' { [ZG]::MaxOpen = 2; [ZG]::FindClass($A, [int]$B, $C) }
  'napindex' { $q = $A.Split('|'); [ZG]::NapIndex($q[0], $q[1], [long]$q[2], $B) }
  default { throw "unknown mode $Mode" }
}
"$Mode done in $([int]$sw.Elapsed.TotalSeconds) s"
