# Builds release, stops every Ligma and starts the new one with Ligma's
# renderer, or Figma's with -Figma, dev stats and WebView2 remote debugging
# on port 9222 for the tests. -Trace writes the renderer's trace to
# %TEMP%\ligma-trace.txt, -Exe starts another build instead
param([switch]$NoBuild, [switch]$Trace, [switch]$Vello, [switch]$Figma, [string]$Exe = "")
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$tauri = Resolve-Path "$PSScriptRoot\..\..\src-tauri"
$release = "$tauri\target\release"
# Older builds only leave updates off in a target folder. Anywhere else they
# install the latest release over the user's own Ligma as they're closed
if ($Exe -and $Exe -notmatch '[\\/]target[\\/]') { "$Exe isn't in a target folder, not started"; exit 1 }
if (-not $NoBuild) {
  Push-Location $tauri
  # The running copy keeps going while it builds, with what it has open moved
  # aside, since the build writes the C++ runtime next to it too
  Get-ChildItem "$release\*.old*" -File -Include *.exe, *.dll -ErrorAction SilentlyContinue | Remove-Item -ErrorAction SilentlyContinue
  foreach ($file in @("ligma.exe") + (Get-ChildItem "$release\*.dll" | ForEach-Object Name)) {
    if (-not (Test-Path "$release\$file")) { continue }
    $name = [IO.Path]::GetFileNameWithoutExtension($file)
    Rename-Item "$release\$file" ("$name.old" + [DateTime]::Now.Ticks + [IO.Path]::GetExtension($file))
  }
  # On a quarter of the threads, so whoever's using the computer doesn't notice
  if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = [Math]::Max(1, [int]([Environment]::ProcessorCount / 4)) }
  $p = Get-Process -Id $PID; $p.PriorityClass = 'Idle'
  $out = cargo build --release 2>&1 | Out-String
  $p.PriorityClass = 'Normal'
  Pop-Location
  if ($LASTEXITCODE -ne 0) { $out; exit 1 }
}
Get-Process ligma, ligma-* -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep 3
Get-Process ligma, ligma-* -ErrorAction SilentlyContinue | Where-Object Name -notlike "*installer*" | Stop-Process -Force
# The renderer's picked in Settings, which is kept as it was before
$path = "$env:APPDATA\dev.ligma.client\settings.json"
Copy-Item $path "$env:TEMP\ligma-settings.last.json" -Force
python -c "import json,sys; p=sys.argv[1]; s=json.load(open(p,encoding='utf-8')); s['experimental']=True; s['nativeRenderer']=sys.argv[2]=='1'; open(p,'w',encoding='utf-8').write(json.dumps(s,indent=2,ensure_ascii=False))" $path $(if ($Figma) { "0" } else { "1" })
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
$env:LIGMA_NATIVE_DEV = "1"
if ($Trace) { $env:LIGMA_NATIVE_TRACE = "1" } else { Remove-Item Env:LIGMA_NATIVE_TRACE -ErrorAction SilentlyContinue }
if ($Vello) { $env:LIGMA_NATIVE_VELLO = "1" } else { Remove-Item Env:LIGMA_NATIVE_VELLO -ErrorAction SilentlyContinue }
# Ligma and its pages start at this shell's priority, which something may have
# lowered
(Get-Process -Id $PID).PriorityClass = "Normal"
if ($Exe) { Start-Process $Exe } else { Start-Process "$release\ligma.exe" }
"started"
