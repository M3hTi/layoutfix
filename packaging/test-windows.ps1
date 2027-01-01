# Installs, uses, updates and uninstalls LayoutFix, and looks for leftovers. Changes the user's
# startup list and clipboard, so it only runs on a throwaway CI machine.
#   test-windows.ps1 <older setup.exe> <setup.exe> <version>
param([string]$Old, [string]$New, [string]$Version)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'only for CI: this installs and removes LayoutFix' }
Add-Type -AssemblyName System.Windows.Forms

$dir = "$env:LOCALAPPDATA\LayoutFix"
$exe = "$dir\layoutfix.exe"
$data = "$env:APPDATA\app.layoutfix"
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\LayoutFix.lnk"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approved = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\LayoutFix'
$failed = 0

function Check($name, $got, $want) {
    if ("$got" -ceq "$want") { "PASS  $name" }
    else { "FAIL  $name`n      got : $got`n      want: $want"; $script:failed++ }
}
function Setup($file, $arguments = '/S') {
    $p = Start-Process $file $arguments -PassThru -Wait
    if ($p.ExitCode) { throw "$file ended with $($p.ExitCode)" }
}
function Value($key) { (Get-ItemProperty $key -ErrorAction Ignore).LayoutFix }
function Pump($ms) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    while ($t.ElapsedMilliseconds -lt $ms) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 5 }
}

Setup $Old
Check 'program installed for this user' (Test-Path $exe) $true
Check 'start menu entry' (Test-Path $link) $true
Check 'licence files' (@('LICENSE.txt', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.txt' | Where-Object { (Get-Item "$dir\$_").Length -gt 500 }).Count) 3

# Fix a text in a real text field. The app keeps its settings in memory and may save them when it
# ends, so they have to exist before it starts.
[void](New-Item -ItemType Directory -Force $data)
Set-Content "$data\settings.json" '{"copyTimeoutMs":450}' -NoNewline
Start-Process $exe
Start-Sleep 5
$form = New-Object Windows.Forms.Form -Property @{ Text = 'target'; TopMost = $true }
$box = New-Object Windows.Forms.TextBox -Property @{ Dock = 'Fill'; Multiline = $true; Text = 'sghl' }
$form.Controls.Add($box)
$form.Show(); $form.Activate(); [void]$box.Focus(); $box.SelectAll()
[Windows.Forms.Clipboard]::SetText('KEEP')
Pump 1000
Start-Process $exe '--trigger', 'smart'
Pump 5000
Check 'fixes selected text' $box.Text 'سلام'
Check 'clipboard restored' ([Windows.Forms.Clipboard]::GetText()) 'KEEP'
$form.Close()

# What "Start at login" leaves behind.
if (-not (Test-Path $approved)) { [void](New-Item $approved -Force) }
Set-ItemProperty $run LayoutFix "`"$exe`""
Set-ItemProperty $approved LayoutFix ([byte[]](2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)) -Type Binary

Check 'running before the update' (@(Get-Process layoutfix).Count) 1
Setup $New
Check 'updated' (Get-ItemProperty $uninstall).DisplayVersion $Version
Check 'settings kept' (Get-Content "$data\settings.json" -Raw | ConvertFrom-Json).copyTimeoutMs 450
Check 'still starts at login' (Value $run) "`"$exe`""

Get-Process layoutfix -ErrorAction Ignore | Stop-Process
Start-Process $exe
Start-Sleep 3
Setup "$dir\uninstall.exe" '/S'
foreach ($i in 1..40) { if (-not (Test-Path $dir)) { break }; Start-Sleep -Milliseconds 500 } # it continues in a copy
Check 'not running any more' (@(Get-Process layoutfix -ErrorAction Ignore).Count) 0
Check 'program folder gone' (Test-Path $dir) $false
Check 'start menu entry gone' (Test-Path $link) $false
Check 'uninstall entry gone' (Test-Path $uninstall) $false
Check 'no start at login' (Value $run) ''
Check 'no Task Manager entry' ((Value $approved) -join ',') ''
Check 'settings stay unless the user asks' (Get-Content "$data\settings.json" -Raw | ConvertFrom-Json).copyTimeoutMs 450
exit $failed
