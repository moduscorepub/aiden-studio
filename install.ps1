# Aiden installer for Windows
# Usage: irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1 | iex
#
# Or with options:
#   & ([scriptblock]::Create((irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1))) -Version 0.9.60
#   & ([scriptblock]::Create((irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1))) -Uninstall
#
# -Version installs that release (0.9.60, v0.9.60 or aiden-v0.9.60) instead of
# the newest stable one. -Uninstall runs Aiden's uninstaller; Aiden's settings,
# sessions and other data stay.
#
# Installs Aiden with its own installer (tools/build/aiden-setup.iss), silently
# and per user (no administrator rights): Aiden in %LOCALAPPDATA%\Programs\Aiden,
# where it updates itself, a Start menu entry, the aiden command on the user's
# PATH and an Add/Remove Programs entry. Running Terns keep running; an earlier
# choice of a desktop shortcut or Explorer integration is kept.
#
# Builds come from the build service ($env:AIDEN_BUILD_URL, default
# https://artifactory.rbc.com/artifactory/aiden-release) and are checked against the sha256 and size in the
# release's signed manifest (its signature verified with the key Aiden pins)
# before they run.

param(
    [string]$Version,
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
# Invoke-WebRequest's progress bar slows Windows PowerShell's downloads by an
# order of magnitude.
$ProgressPreference = "SilentlyContinue"

if ($PSVersionTable.PSVersion -lt [version]"5.1") {
    throw "Windows PowerShell 5.1 or newer is required (found $($PSVersionTable.PSVersion)). Install PowerShell 7 from https://aka.ms/powershell and re-run the installer."
}
# Windows PowerShell 5.1 on older .NET Framework offers no TLS 1.2 by default.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$BuildUrl = if ($env:AIDEN_BUILD_URL) { $env:AIDEN_BUILD_URL.TrimEnd("/") } else { "https://artifactory.rbc.com/artifactory/aiden-release" }
# PROCESSOR_ARCHITEW6432 is set only in 32-bit (WOW64) processes and names
# the OS architecture there. x64 PowerShell under ARM64 emulation reports
# AMD64 and installs the x64 build, which runs emulated.
$RawArchitecture = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if (-not $RawArchitecture) {
    throw "Unable to determine Windows architecture"
}
$BuildTarget = switch ($RawArchitecture.ToUpperInvariant()) {
    "AMD64" { "windows-x86_64" }
    "ARM64" { "windows-arm64" }
    default { throw "Aiden has no Windows build for $RawArchitecture; it runs on x86_64 and arm64" }
}

# Royal Bank of Canada (RBC)'s release signing keys (RSA modulus and exponent): the
# keys Aiden pins, KEYS in app/aiden/src/signed.rs. A rotation adds the new key
# there, here and in install.sh.
$AidenReleaseKeys = @(
    @{
        Modulus  = "2TicY6aI2WCeyXRkWzQiGpiMU4R7kFR0bF2oj1zlZaG8zlftHHxmlAuJix+AUsalrkBKrJhmsjI3nr1c9aWbvVhDJsiSh7z9u3BEoiGjgqFOp9XwkcCjKeG8MkkoMlWXLEsAk0XqeI3U+7j1CU+0nKabtTHUM1yF/gh2MAOW1p/4Gi1JH+GaB+RR6u0WfxRDxvdNNlgeZ6GW/xGDn/9NeEzFcf6ZH40E4NYrlxDsQrxJvX3Q6pwA47MH1k0cbzOMWp5JK/UC6wDDPtZoCgkSKM3+qMdfOJS5J0CoALTRm4caW5iecqPB/CA+aTY+MM9iRGvcWbWndcUZnMr9Ux+1K94E5/tVkTnCsPUwaYHEpB2tsXjfqLldV4XTeEzI1RXt0xf7cgdmDOyvze49ub6QDpC9u9oPwOa+sAeydeYpBuFPC9PL53xMtmrsfYCTo0OgJJaDdNxM1tLPf4BPxGoQc6riTAkyoC9llu8ohDNiAp5oZsvM+cAk/3QK/ZsLUD97"
        Exponent = "AQAB"
    }
)

# Lowest version a latest install accepts, so a compromised build service
# cannot hand fresh installs an older (validly signed) release: the newest
# stable release when this installer was written. Raise it by hand. Versions
# asked for with -Version only need a signed manifest, which Aiden has from
# 0.9.51 (AIDEN_FLOOR in app/aiden/src/signed.rs).
$AidenVersionFloor = "0.9.60"

# The installer's Add/Remove Programs entry (AppId in tools/build/aiden-setup.iss).
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{53844E95-3359-4097-B2A4-2E370342389F}_is1"

# The body of $Uri, read into memory and refused once it exceeds $Limit bytes,
# so a hostile server cannot stream an unbounded file before the signature check.
function Get-CappedBytes {
    param([string]$Uri, [int]$Limit)
    $Request = [System.Net.WebRequest]::Create($Uri)
    $Request.Timeout = 60000
    $Response = $Request.GetResponse()
    try {
        $Stream = $Response.GetResponseStream()
        $Body = New-Object System.IO.MemoryStream
        $Chunk = New-Object byte[] 8192
        while (($Read = $Stream.Read($Chunk, 0, $Chunk.Length)) -gt 0) {
            $Body.Write($Chunk, 0, $Read)
            if ($Body.Length -gt $Limit) { throw "$Uri is larger than $Limit bytes" }
        }
        return , $Body.ToArray()
    } finally {
        $Response.Close()
    }
}

# Whether $Signature is a pinned key's RSA PKCS #1 v1.5 signature over SHA-256
# of $Message.
function Test-AidenSignature {
    param([byte[]]$Message, [byte[]]$Signature)
    foreach ($Key in $AidenReleaseKeys) {
        $KeyParameters = New-Object System.Security.Cryptography.RSAParameters
        $KeyParameters.Modulus = [System.Convert]::FromBase64String($Key.Modulus)
        $KeyParameters.Exponent = [System.Convert]::FromBase64String($Key.Exponent)
        $Rsa = [System.Security.Cryptography.RSA]::Create()
        try {
            $Rsa.ImportParameters($KeyParameters)
            if ($Rsa.VerifyData(
                    $Message,
                    $Signature,
                    [System.Security.Cryptography.HashAlgorithmName]::SHA256,
                    [System.Security.Cryptography.RSASignaturePadding]::Pkcs1)) {
                return $true
            }
        } finally {
            $Rsa.Dispose()
        }
    }
    return $false
}

# The sha256 and size the signed manifest of Aiden $Version lists for
# $FileName on $Target, after checking the manifest's signature against the
# pinned keys. A non-empty $Channel must match the manifest's. Throws on any
# mismatch.
function Get-SignedFile {
    param([string]$Version, [string]$FileName, [string]$Target, [string]$Channel)
    $Base = "$BuildUrl/web/aiden/$Version"
    $Manifest = Get-CappedBytes -Uri "$Base/aiden-build-manifest.txt" -Limit 65536
    $Signature = Get-CappedBytes -Uri "$Base/aiden-build-manifest.txt.sig" -Limit 1024

    $Context = [System.Text.Encoding]::UTF8.GetBytes("aiden.build-manifest.v1`n")
    $Message = New-Object byte[] ($Context.Length + $Manifest.Length)
    [System.Array]::Copy($Context, 0, $Message, 0, $Context.Length)
    [System.Array]::Copy($Manifest, 0, $Message, $Context.Length, $Manifest.Length)
    if (-not (Test-AidenSignature -Message $Message -Signature $Signature)) {
        throw "The signed manifest of Aiden $Version does not verify with the release key"
    }

    # One `key value...` line each, LF-terminated (app/aiden/src/signed.rs);
    # unknown keys are later additions and are skipped.
    $Fields = @{}
    $File = $null
    foreach ($Line in [System.Text.Encoding]::ASCII.GetString($Manifest).Split("`n")) {
        $Parts = $Line.Split(" ")
        $Key = $Parts[0]
        if ($Key -cin @("product", "version", "channel", "source")) {
            if ($Fields.ContainsKey($Key)) { throw "The signed manifest of Aiden $Version has $Key twice" }
            $Fields[$Key] = $Parts[1]
        } elseif ($Key -ceq "file" -and $Parts.Count -eq 5 -and $Parts[3] -ceq $Target -and $Parts[4] -ceq $FileName) {
            if ($File) { throw "The signed manifest of Aiden $Version lists $FileName twice" }
            $File = @{ Sha256 = $Parts[1]; Size = $Parts[2] }
        }
    }
    if ($Fields["product"] -cne "aiden" -or $Fields["version"] -cne $Version) {
        throw "The signed manifest is not for Aiden $Version"
    }
    if ($Channel -and $Fields["channel"] -cne $Channel) {
        throw "The signed manifest of Aiden $Version is for the $($Fields["channel"]) channel, not $Channel"
    }
    if (-not $File -or $File.Sha256 -cnotmatch '^[0-9a-f]{64}$' -or $File.Size -cnotmatch '^[0-9]+$') {
        throw "The signed manifest of Aiden $Version lists no $FileName for $Target"
    }
    return $File
}

# The installer's Add/Remove Programs entry, or $null without one.
function Get-AidenInstall {
    Get-ItemProperty -LiteralPath $UninstallKey -ErrorAction SilentlyContinue
}

function Install-Aiden {
    if ($Version) {
        if ($Version -notmatch '^(?:aiden-)?v?(\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?)$') {
            throw "-Version takes a release version such as 0.9.60, got: $Version"
        }
        $RequestedVersion = $Matches[1]
        Write-Host "Fetching Aiden $RequestedVersion for $BuildTarget..."
        $ApiUrl = "$BuildUrl/api/products/aiden/versions/$RequestedVersion/$BuildTarget"
    } else {
        $RequestedVersion = ""
        Write-Host "Fetching the latest Aiden for $BuildTarget..."
        $ApiUrl = "$BuildUrl/api/products/aiden/latest/${BuildTarget}?channel=stable"
    }
    try {
        $Answer = Invoke-RestMethod -Uri $ApiUrl -TimeoutSec 60
    } catch {
        throw "Failed to find a Aiden build for $BuildTarget at ${ApiUrl}: $_"
    }

    # The answer names the archive; the installer is the build's other file
    # for the target.
    $BuildVersion = "$($Answer.build.version)"
    $SetupName = "Aiden-$BuildVersion-$BuildTarget-setup.exe"
    $Setup = @($Answer.build.files | Where-Object {
            $_.name -ceq $SetupName -and $_.kind -ceq "installer" -and "$($_.platform)-$($_.arch)" -ceq $BuildTarget
        }) | Select-Object -First 1
    if ($BuildVersion -cnotmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$' -or -not $Setup -or "$($Setup.url)" -notmatch '^/') {
        throw "Unexpected answer from $ApiUrl"
    }
    if ($RequestedVersion -and $BuildVersion -cne $RequestedVersion) {
        throw "$ApiUrl answered version $BuildVersion, not $RequestedVersion"
    }
    if (-not $RequestedVersion -and [version]($BuildVersion -replace '[-+].*$', '') -lt [version]$AidenVersionFloor) {
        throw "$ApiUrl answered $BuildVersion, older than this installer accepts ($AidenVersionFloor); refusing it"
    }
    # The build service is not trusted with the checksum: it comes from the
    # release's signed manifest. Latest installs only accept a stable build.
    $RequiredChannel = if ($RequestedVersion) { "" } else { "stable" }
    try {
        $Signed = Get-SignedFile -Version $BuildVersion -FileName $SetupName -Target $BuildTarget -Channel $RequiredChannel
    } catch {
        throw "Aiden $BuildVersion has no valid release signature for $SetupName; refusing to install it: $_"
    }
    Write-Host "Using Aiden $BuildVersion (signature verified)"

    $TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("aiden-install-" + [System.Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
    try {
        $SetupPath = Join-Path $TempDir $SetupName
        Write-Host "Downloading $SetupName ($([math]::Floor([int64]$Signed.Size / 1MB)) MB)..."
        Invoke-WebRequest -Uri "$BuildUrl$($Setup.url)" -OutFile $SetupPath -TimeoutSec 900 -UseBasicParsing
        $ActualSize = (Get-Item -LiteralPath $SetupPath).Length
        if ($ActualSize -ne [int64]$Signed.Size) {
            throw "Size mismatch for ${SetupName}: expected $($Signed.Size) bytes, got $ActualSize"
        }
        $ActualSha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $SetupPath).Hash.ToLowerInvariant()
        if ($ActualSha256 -cne $Signed.Sha256) {
            throw "Checksum mismatch for ${SetupName}: expected $($Signed.Sha256), got $ActualSha256"
        }

        # /MERGETASKS adds the PATH task to what the installer would choose
        # anyway: its defaults, or an earlier install's choices.
        Write-Host "Installing..."
        $Process = Start-Process -FilePath $SetupPath -Wait -PassThru -ArgumentList @(
            "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/CURRENTUSER", '/MERGETASKS="addtopath"')
        if ($Process.ExitCode -ne 0) {
            throw "Aiden's installer failed (exit code $($Process.ExitCode))"
        }
    } finally {
        Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
    }

    $Installed = Get-AidenInstall
    $InstallDir = if ($Installed) { $Installed.'Inno Setup: App Path' } else { "$env:LOCALAPPDATA\Programs\Aiden" }
    # The installer changed the user's PATH for new terminals; this one gets
    # the folder too.
    if (($env:Path -split ";") -notcontains $InstallDir) {
        $env:Path = "$env:Path;$InstallDir"
    }

    Write-Host ""
    Write-Host "[OK] Installed Aiden $BuildVersion in $InstallDir" -ForegroundColor Green
    Write-Host "Open Aiden from the Start menu, or run 'aiden'. Aiden updates itself."
}

function Uninstall-Aiden {
    $Installed = Get-AidenInstall
    if (-not $Installed) {
        Write-Host "No Aiden install found (Aiden's installer has no entry for this user)."
        return
    }
    $Uninstaller = "$($Installed.UninstallString)".Trim('"')
    if (-not $Uninstaller -or -not (Test-Path -LiteralPath $Uninstaller)) {
        throw "Aiden's uninstaller ($Uninstaller) is missing; remove Aiden in Settings > Apps > Installed apps"
    }
    Write-Host "Running Aiden's uninstaller..."
    # -Wait also waits for the copy of itself the uninstaller runs from %TEMP%.
    $Process = Start-Process -FilePath $Uninstaller -Wait -PassThru -ArgumentList @(
        "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART")
    if ($Process.ExitCode -ne 0 -or (Get-AidenInstall)) {
        throw "Aiden's uninstaller failed (exit code $($Process.ExitCode)); quit Aiden and re-run, or remove it in Settings > Apps > Installed apps"
    }
    Write-Host ""
    Write-Host "[OK] Uninstalled Aiden. Its settings, sessions and other data are kept." -ForegroundColor Green
}

if ($Uninstall) {
    if ($Version) {
        throw "-Uninstall does not combine with -Version"
    }
    Uninstall-Aiden
} else {
    Install-Aiden
}
