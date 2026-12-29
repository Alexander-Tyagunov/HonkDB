# Tests HonkDB on a real computer with Windows, with sample data in a new folder. It needs some minutes.
#
#   powershell -ExecutionPolicy Bypass -File try.ps1
#
#   -Honk PATH    honk.exe, when it is not the installed one
#   -Remove       also tests the removal. HonkDB is not installed after that
#   -Ssh          also tests SSH, with the sshd of Git for Windows. It adds lines to your .ssh\config and takes them out again.
#                 If the window closes before that, your earlier file is beside it, with the ending .before-honkdb-test-...
#
# Each line starts with PASS, FAIL or SKIP. It uses no database, token or key of yours.
param([string]$Honk = "$env:LOCALAPPDATA\Programs\HonkDB\honk.exe", [switch]$Remove, [switch]$Ssh)

$ErrorActionPreference = 'Stop'
$script:failed = 0
$name = 'honkdb-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
$isWindowsHere = $env:OS -eq 'Windows_NT'
$place = if ($isWindowsHere) { $env:USERPROFILE } else { '/tmp' }
$work = Join-Path $place $name
$started = New-Object System.Collections.ArrayList

function Check([string]$what, [bool]$good, [string]$more = '') {
    if ($good) { Write-Host "PASS $what" -ForegroundColor Green }
    else { $script:failed++; Write-Host "FAIL $what  $more" -ForegroundColor Red }
}
function Skip([string]$what, [string]$why) { Write-Host "SKIP $what, because $why" -ForegroundColor Yellow }
function Save([string]$file, [string]$text) {
    # Without the mark at the start that Windows PowerShell writes.
    [IO.File]::WriteAllText((Join-Path $work $file), $text.Replace("`r`n", "`n") + "`n")
}
function InWork([string]$file) { Join-Path $work $file }
# Starts honk without a window. All arguments here are without spaces and quotes.
function Start-Honk([string[]]$arguments) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $Honk
    $info.Arguments = ($arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
    $info.WorkingDirectory = $work
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($info)
    [void]$started.Add($process)
    $process
}
function Run([string[]]$arguments) {
    $process = Start-Honk $arguments
    $process.StandardInput.Close()
    $errors = $process.StandardError.ReadToEndAsync()
    $output = $process.StandardOutput.ReadToEndAsync()
    if (-not $process.WaitForExit(60000)) { $process.Kill(); return @{ Code = -1; Out = ''; Err = 'it did not end' } }
    @{ Code = $process.ExitCode; Out = $output.Result; Err = $errors.Result }
}
function Wait-For([scriptblock]$is, [int]$seconds = 10) {
    $end = [DateTime]::Now.AddSeconds($seconds)
    while ([DateTime]::Now -lt $end) { if (& $is) { return $true }; Start-Sleep -Milliseconds 100 }
    $false
}
function Get-FreePort {
    $listener = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Loopback, 0)
    $listener.Start(); $port = $listener.LocalEndpoint.Port; $listener.Stop(); $port
}
function Test-Port([int]$port) {
    $client = New-Object Net.Sockets.TcpClient
    try { $client.Connect('127.0.0.1', $port); $true } catch { $false } finally { $client.Close() }
}
function Get-Ports([int]$id) {
    @(Get-NetTCPConnection -State Listen -OwningProcess $id -ErrorAction SilentlyContinue | ForEach-Object LocalPort | Sort-Object -Unique)
}
function Get-SshOf([int]$id) {
    @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$id" | Where-Object Name -eq 'ssh.exe' | ForEach-Object ProcessId)
}
function Test-Running([int]$id) { [bool](Get-Process -Id $id -ErrorAction SilentlyContinue) }

$good = @"
-----BEGIN CERTIFICATE-----
MIIBnTCCAUSgAwIBAgIUSdGwA4lqjU8cHJORWTt78RgkVUwwCgYIKoZIzj0EAwIw
GzEZMBcGA1UEAwwQSG9ua0RCIHRlc3Qgb25seTAgFw0yNjEyMjkwMTE1MzZaGA8y
MTI2MTIwNTAxMTUzNlowGzEZMBcGA1UEAwwQSG9ua0RCIHRlc3Qgb25seTBZMBMG
ByqGSM49AgEGCCqGSM49AwEHA0IABCnyRkAn7vV6NlqCRNzUjM8Tg/i/CQ9ggJ1l
O33nbMmHpP3ffn+DVH2KcJLRcPky3eBmwQtZFhiqaHvMCqEa15OjZDBiMB0GA1Ud
DgQWBBSAkl64u6Be1JwGpTUZDmVe0qtaYzAfBgNVHSMEGDAWgBSAkl64u6Be1JwG
pTUZDmVe0qtaYzAPBgNVHRMBAf8EBTADAQH/MA8GA1UdEQQIMAaHBH8AAAEwCgYI
KoZIzj0EAwIDRwAwRAIgRtDwMvvOCEGUALoYBJhrLB3APBEPfBNWnVVyYZwgDnYC
ICFICQyO0FBn3xvg2hmpAHE1C25mRTVPoMYvxl8xeQJH
-----END CERTIFICATE-----
"@
$other = @"
-----BEGIN CERTIFICATE-----
MIIBnzCCAUSgAwIBAgIUDPvLBqaayP+XBRjo2HoImXVTk8QwCgYIKoZIzj0EAwIw
GzEZMBcGA1UEAwwQSG9ua0RCIHRlc3Qgb25seTAgFw0yNjEyMjkwMTE1MzZaGA8y
MTI2MTIwNTAxMTUzNlowGzEZMBcGA1UEAwwQSG9ua0RCIHRlc3Qgb25seTBZMBMG
ByqGSM49AgEGCCqGSM49AwEHA0IABJILkhAV4/YmIfAEn+zAnjy1T5mka+ZIarSh
aDXplhGFBdlmnWuNz6Z/v9ZCIOZ+YYh1btd8VL4ogM5RXYrOWHGjZDBiMB0GA1Ud
DgQWBBRVusThXe0lvrnhJU8yfpDrJLWv+TAfBgNVHSMEGDAWgBRVusThXe0lvrnh
JU8yfpDrJLWv+TAPBgNVHRMBAf8EBTADAQH/MA8GA1UdEQQIMAaHBH8AAAEwCgYI
KoZIzj0EAwIDSQAwRgIhAO91PiKCCF0jdEoponJ/6TVwOpoJ6jdjfJVdz2rm4oSE
AiEAjXZUD6kbNtl/BtTea+OgFONO2GxcBzXFkjuuTU/P7Lg=
-----END CERTIFICATE-----
"@
# These keys are public, so they protect nothing. They are only for this test.
$key = @"
-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgNYDQ0VW0qkd+3BgH
q8PWJVpKvE9CgK9DVHxV14NeXaChRANCAAQp8kZAJ+71ejZagkTc1IzPE4P4vwkP
YICdZTt952zJh6T9335/g1R9inCS0XD5Mt3gZsELWRYYqmh7zAqhGteT
-----END PRIVATE KEY-----
"@
$query = 'products|take 1'

try {
    if (-not (Test-Path $Honk)) { throw "$Honk is not there. Install HonkDB first, or use -Honk" }
    [void](New-Item -ItemType Directory $work)
    Write-Host "Sample data in $work"
    Save 'good.pem' $good; Save 'other.pem' $other; Save 'key.pem' $key
    Save 'wrong-token' ('hnk_' + 'a' * 64)
    if (-not $isWindowsHere) { chmod 700 $work; chmod 600 (InWork 'key.pem') (InWork 'wrong-token') }

    $version = Run '--version'
    Check "the command starts: $($version.Out.Trim())" ($version.Code -eq 0) $version.Err
    $demo = Run 'demo', 'shop.honk'
    Check 'a database with sample data' ($demo.Code -eq 0) $demo.Err
    Copy-Item (InWork 'shop.honk') (InWork 'view.honk')
    $user = Run 'user', 'add', 'shop.honk', 'try', '--role', 'read'
    $found = [regex]::Match($user.Out, 'hnk_[0-9a-f]+').Value
    Check 'a token' ($found -ne '') $user.Err
    Save 'token' $found
    if (-not $isWindowsHere) { chmod 600 (InWork 'token') }

    $port = Get-FreePort
    $server = Start-Honk 'serve', 'shop.honk', '--listen', "127.0.0.1:$port", '--tls-cert', 'good.pem', '--tls-key', 'key.pem'
    [void]$server.StandardError.ReadToEndAsync()
    [void]$server.StandardOutput.ReadToEndAsync()
    Check 'a server with a certificate' (Wait-For { Test-Port $port })
    $address = "https://127.0.0.1:$port"
    $answer = Run 'query', $address, $query, '--server-cert', 'good.pem', '--token-file', 'token'
    Check 'the right certificate and token get data' ($answer.Code -eq 0 -and $answer.Out -match '"rows"') $answer.Err
    $answer = Run 'query', $address, $query, '--server-cert', 'other.pem', '--token-file', 'token'
    Check 'a wrong certificate is refused' ($answer.Code -ne 0 -and $answer.Err -match 'server-cert|certificate') $answer.Err
    $answer = Run 'query', $address, $query, '--server-cert', 'good.pem', '--token-file', 'wrong-token'
    Check 'a wrong token is refused' ($answer.Code -ne 0 -and $answer.Out -notmatch '"rows"') $answer.Err
    $answer = Run 'query', 'shop.honk', $query
    Check 'no other program opens the file of the server' ($answer.Code -ne 0) $answer.Out
    $server.Kill(); [void]$server.WaitForExit(5000)

    $view = Start-Honk 'web-view', 'view.honk', '--app'
    [void]$view.StandardError.ReadToEndAsync()
    $info = $view.StandardOutput.ReadLine() | ConvertFrom-Json
    Check 'the Web view starts' ([bool]$info.ok)
    $page = $info.start
    Check 'its start page is in a private place' (Test-Path $page) $page
    if ($isWindowsHere) {
        Check 'the start page is in your profile' ($page.StartsWith("$env:LOCALAPPDATA\HonkDB\")) $page
        $allowed = ([Uri]$info.link).Port
        $ports = Get-Ports $view.Id
        Check 'only the port of the Web view is open' (($ports -join ' ') -eq "$allowed") ($ports -join ' ')
    }
    $view.StandardInput.Close()
    Check 'the Web view ends with its owner' $view.WaitForExit(20000)
    Check 'the start page is gone' (-not (Test-Path $page)) $page
    $answer = Run 'query', 'view.honk', $query
    Check 'the file is free again' ($answer.Code -eq 0) $answer.Err

    if ($Ssh) {
        $git = "$env:ProgramFiles\Git\usr\bin"
        if (-not (Test-Path "$git\sshd.exe")) { Skip 'SSH' 'Git for Windows is not here' }
        else {
            $unix = { param($path) '/' + $path.Substring(0, 1).ToLower() + $path.Substring(2).Replace('\', '/') }
            foreach ($one in 'host', 'changed', 'person') { & "$git\ssh-keygen.exe" -q -t ed25519 -N '""' -f (& $unix (InWork $one)) }
            $sshPort = Get-FreePort; $webPort = Get-FreePort
            Copy-Item (InWork 'person.pub') (InWork 'allowed')
            Save 'sshd_config' @"
Port $sshPort
ListenAddress 127.0.0.1
HostKey $(& $unix (InWork 'host'))
AuthorizedKeysFile $(& $unix (InWork 'allowed'))
StrictModes no
PidFile none
PasswordAuthentication no
"@
            $sshd = Start-Process "$git\sshd.exe" -ArgumentList '-D', '-f', (& $unix (InWork 'sshd_config')) -PassThru -WindowStyle Hidden
            [void]$started.Add($sshd)
            [void](Wait-For { Test-Port $sshPort })
            $known = { param($file) "[127.0.0.1]:$sshPort " + ((Get-Content (InWork $file)) -split ' ')[0..1] -join ' ' }
            Save 'known' (& $known 'host.pub')
            $config = "$env:USERPROFILE\.ssh\config"
            [void](New-Item -ItemType Directory -Force "$env:USERPROFILE\.ssh")
            $before = if (Test-Path $config) { [IO.File]::ReadAllBytes($config) } else { $null }
            # When this window closes during the test, this copy is the earlier file.
            $saved = "$config.before-$name"
            if ($null -ne $before) { [IO.File]::WriteAllBytes($saved, $before) }
            $forward = { param($path) $path.Replace('\', '/') }
            $block = @"
Host $name
    HostName 127.0.0.1
    Port $sshPort
    User $env:USERNAME
    IdentityFile $(& $forward (InWork 'person'))
    IdentitiesOnly yes
    UserKnownHostsFile $(& $forward (InWork 'known'))

"@
            try {
                $old = if ($null -ne $before) { [Text.Encoding]::UTF8.GetString($before) } else { '' }
                [IO.File]::WriteAllText($config, $block.Replace("`r`n", "`n") + $old)
                & "$env:SystemRoot\System32\OpenSSH\ssh.exe" -o BatchMode=yes $name exit 2>$null
                if ($LASTEXITCODE -ne 0) { Skip 'SSH' 'the sshd of Git does not let you in on this computer' }
                else {
                    $server = Start-Honk 'serve', 'shop.honk', '--listen', "127.0.0.1:$webPort"
                    [void]$server.StandardError.ReadToEndAsync()
                    [void](Wait-For { Test-Port $webPort })
                    $remote = @("ssh://$name", '--server-port', "$webPort", '--token-file', 'token')
                    $answer = Run (@('query', $remote[0], $query) + $remote[1..4])
                    Check 'a query over SSH' ($answer.Code -eq 0) $answer.Err
                    foreach ($when in 'with the server there', 'after a stop of the server') {
                        $view = Start-Honk (@('web-view', '--app') + $remote)
                        [void]$view.StandardError.ReadToEndAsync()
                        $info = $view.StandardOutput.ReadLine() | ConvertFrom-Json
                        Check "the Web view over SSH, $when" ([bool]$info.ok)
                        [void](Wait-For { (Get-SshOf $view.Id).Count -gt 0 } 5)
                        $all = Get-SshOf $view.Id
                        if ($when -eq 'after a stop of the server') { Stop-Process -Id $server.Id -Force }
                        Stop-Process -Id $view.Id -Force
                        $gone = Wait-For { -not ($all | Where-Object { Test-Running $_ }) } 20
                        Check "ssh.exe is gone after a forced end, $when ($($all.Count))" ($gone -and $all.Count -gt 0)
                    }
                    Save 'known' (& $known 'changed.pub')
                    $answer = Run (@('query', $remote[0], $query) + $remote[1..4])
                    Check 'a changed key of the server is refused' ($answer.Code -ne 0 -and $answer.Out -notmatch '"rows"') $answer.Out
                }
            }
            finally {
                if ($null -ne $before) { [IO.File]::WriteAllBytes($config, $before); Remove-Item $saved } else { Remove-Item $config }
            }
        }
    }
    else { Skip 'SSH' 'it needs the option -Ssh' }

    if ($Remove) {
        $folder = "$env:LOCALAPPDATA\Programs\HonkDB"
        $kept = "$env:APPDATA\HonkDB", "$env:USERPROFILE\.honk" | Where-Object { Test-Path $_ }
        $sum = (Get-FileHash (InWork 'view.honk')).Hash
        Start-Process "$folder\uninstall.exe" -ArgumentList '/S'
        Check 'the removal deletes the programs' (Wait-For { -not (Test-Path $folder) } 20)
        Check 'the removal keeps databases' ((Get-FileHash (InWork 'view.honk')).Hash -eq $sum)
        Check 'the removal keeps your list, settings and keys' (-not ($kept | Where-Object { -not (Test-Path $_) }))
    }
    else { Skip 'the removal' 'it needs the option -Remove' }
}
catch { Check 'the test itself' $false "$_ $($_.ScriptStackTrace)" }
finally {
    foreach ($process in $started) { if (-not $process.HasExited) { try { $process.Kill() } catch { } } }
    Start-Sleep -Milliseconds 500
    # Only the new folder of this test.
    if (Test-Path $work) { Remove-Item -Recurse -Force $work }
}
Write-Host ''
Write-Host 'By hand, in the app: open a database, paste into a field with Ctrl+V, select Open Web view and then Stop,'
Write-Host 'and try to open a file while "honk serve" uses it. The app must say that it is in use.'
if ($script:failed) { Write-Host "$($script:failed) FAILED" -ForegroundColor Red; exit 1 }
Write-Host 'All tests that ran are good.' -ForegroundColor Green
