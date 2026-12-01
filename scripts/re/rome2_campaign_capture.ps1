<#
Rome 2 campaign captures for docs/plans/campaign_tilemap_rome2.md, Phase 0.

    pwsh scripts/re/rome2_campaign_capture.ps1 prepare   # backs up the preferences, texture quality to 0
    pwsh scripts/re/rome2_campaign_capture.ps1 launch    # Rome2.exe under RenderDoc, vanilla (no mod list), captures to D:\renderdoc
    pwsh scripts/re/rome2_campaign_capture.ps1 restore   # the preferences as they were
    pwsh scripts/re/rome2_campaign_capture.ps1 list      # the session's captures, oldest first

Rome 2 is 32-bit: RenderDoc's 64-bit renderdoccmd hands it to its x86 half. Steam must be running (steam_appid.txt is in the game
folder, so Rome2.exe starts without the launcher). Without the launcher's mod_list.txt argument no mod pack loads.
In game, F12 (or Print Screen) takes a RenderDoc capture of the next frame; Steam's screenshot key is F12 too, so one press gives both.
#>
param([Parameter(Mandatory)][ValidateSet('prepare', 'launch', 'restore', 'list')][string]$Step)

$ErrorActionPreference = 'Stop'
$game = 'D:\Juegos\Steam\steamapps\common\Total War Rome II'
$prefs = Join-Path $env:APPDATA 'The Creative Assembly\Rome2\scripts\preferences.script.txt'
$backup = "$prefs.before_captures"
$renderdoc = 'C:\Program Files\RenderDoc\renderdoccmd.exe'
$template = 'D:\renderdoc\camp_rome2'

switch ($Step) {
    'prepare' {
        if (Test-Path $backup) { throw "A backup is already there ($backup): run 'restore' first, or delete it if it is stale." }
        Copy-Item $prefs $backup
        $text = Get-Content $prefs -Raw
        $text = $text -replace 'gfx_texture_quality \d+;', 'gfx_texture_quality 0;'
        Set-Content $prefs $text -NoNewline
        Select-String -Path $prefs -Pattern 'gfx_texture_quality|gfx_aa |x_res|y_res|gfx_fullscreen' | ForEach-Object { $_.Line }
    }
    'launch' {
        if (Get-Process Rome2 -ErrorAction SilentlyContinue) { throw 'Rome2.exe is already running: close it first.' }
        & $renderdoc capture -w -d $game -c $template (Join-Path $game 'Rome2.exe')
    }
    'restore' {
        if (-not (Test-Path $backup)) { throw "No backup at $backup." }
        Move-Item $backup $prefs -Force
        Select-String -Path $prefs -Pattern 'gfx_texture_quality' | ForEach-Object { $_.Line }
    }
    'list' {
        Get-ChildItem "$template*_frame*.rdc" | Sort-Object LastWriteTime |
            Format-Table Name, LastWriteTime, @{ n = 'MB'; e = { [int]($_.Length / 1MB) } }
    }
}
