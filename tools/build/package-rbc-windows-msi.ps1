<#
.SYNOPSIS
    RBC Aiden Studio Windows x64 Enterprise MSI (WiX v4) + Microsoft Intune MDM Win32 Packager.

.DESCRIPTION
    Assembles the sovereign Windows x64 payload containing:
      - AidenStudio.exe (GUI subsystem desktop workstation)
      - aiden.com (console launcher for CLI automation)
      - ConPTY runtime (conpty.dll + OpenConsole.exe sourced exclusively from internal RBC Artifactory)
      - LICENSE and THIRD-PARTY-NOTICES.txt
      - Tier-1 MDM policy payload targeting %ProgramData%\RBC\AidenStudio\policy.toml

    Generates:
      1. WiX v4 source manifest (AidenStudio.wxs) and MSI installer (unless -StageOnly)
      2. Microsoft Intune Win32 deployment bundle (install-intune.ps1, uninstall-intune.ps1,
         detect-intune.ps1, intune-app-manifest.json)
      3. SHA-256 checksum manifest (SHA256SUMS.txt) + CycloneDX 1.5 JSON SBOM
      4. Offline verification helper targeting https://artifactory.rbc.com/artifactory/aiden-release

.EXAMPLE
    .\tools\build\package-rbc-windows-msi.ps1 -Version 0.1.0 -BinaryPath target\x86_64-pc-windows-msvc\release\aiden.exe -ConsolePath target\x86_64-pc-windows-msvc\release\aiden-console.exe -ConPtyDir dist\conpty-x64 -StageOnly
#>

[CmdletBinding()]
param(
    [string]$Version = "",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$BinaryPath = "",
    [string]$ConsolePath = "",
    [string]$ConPtyDir = "",
    [string]$PolicyPath = "",
    [string]$OutDir = "",
    [string]$ArtifactoryUrl = "https://artifactory.rbc.com/artifactory/aiden-release",
    [string]$CertThumbprint = "",
    [string]$TimestampUrl = "http://timestamp.rbc.com/tsa",
    [switch]$VerifyArtifactoryChecksums,
    [switch]$StageOnly,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..")).Path
$ArtifactoryBase = $ArtifactoryUrl.TrimEnd("/")

if ([string]::IsNullOrWhiteSpace($Version)) {
    $CargoToml = Get-Content -Raw -Path (Join-Path $RepoRoot "Cargo.toml")
    if ($CargoToml -match '(?ms)\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        $Version = "0.1.0"
    }
}

$TargetTriple = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
if ([string]::IsNullOrWhiteSpace($BinaryPath)) {
    $BinaryPath = Join-Path $RepoRoot "target\$TargetTriple\release\aiden.exe"
}
if ([string]::IsNullOrWhiteSpace($ConsolePath)) {
    $ConsolePath = Join-Path $RepoRoot "target\$TargetTriple\release\aiden-console.exe"
}
if ([string]::IsNullOrWhiteSpace($PolicyPath)) {
    $PolicyPath = Join-Path $RepoRoot "enterprise\policy.toml"
}
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist\windows-$Arch"
}

$LicensePath = Join-Path $RepoRoot "LICENSE"
$NoticesPath = Join-Path $RepoRoot "THIRD-PARTY-NOTICES.txt"
$IconPath = Join-Path $RepoRoot "app\aiden\assets\icon\aiden.ico"

$ArtifactBase = "Aiden-Studio-$Version-windows-$Arch"
$MsiFileName = "$ArtifactBase.msi"
$SbomFileName = "$ArtifactBase.cdx.json"
$ArtifactoryTarget = "$ArtifactoryBase/windows/$Arch/$Version"
$ConPtyMirrorUrl = "$ArtifactoryBase/deps/conpty/windows-$Arch/conpty-bundle.zip"
$ConPtyShaUrl = "$ArtifactoryBase/deps/conpty/windows-$Arch/conpty-bundle.zip.sha256"

if ($DryRun) {
    Write-Host "[dry-run] RBC Aiden Studio Windows Enterprise Packager"
    Write-Host "  Repo Root:          $RepoRoot"
    Write-Host "  Version / Arch:     $Version / $Arch ($TargetTriple)"
    Write-Host "  GUI Binary:         $BinaryPath -> AidenStudio.exe"
    Write-Host "  Console Launcher:   $ConsolePath -> aiden.com"
    Write-Host "  ConPTY Source:      $(if ($ConPtyDir) { $ConPtyDir } else { $ConPtyMirrorUrl })"
    Write-Host "  MDM Policy Payload: $PolicyPath -> %ProgramData%\RBC\AidenStudio\policy.toml"
    Write-Host "  Notices:            LICENSE, THIRD-PARTY-NOTICES.txt"
    Write-Host "  Output Directory:   $OutDir"
    Write-Host "  Artifactory Target: $ArtifactoryTarget/"
    Write-Host "  Stage Only:         $StageOnly"
    return
}

foreach ($Required in @($LicensePath, $NoticesPath, $PolicyPath, $IconPath)) {
    if (-not (Test-Path -LiteralPath $Required -PathType Leaf)) {
        throw "Required compliance/asset file missing: $Required"
    }
}

if (-not (Test-Path -LiteralPath $BinaryPath -PathType Leaf)) {
    throw "Aiden Studio GUI binary not found at $BinaryPath. Build first with: cargo build --release --locked --target $TargetTriple -p aiden -p aiden-console"
}
if (-not (Test-Path -LiteralPath $ConsolePath -PathType Leaf)) {
    throw "Aiden console launcher not found at $ConsolePath."
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

$StageDir = Join-Path $OutDir "stage"
$AppPayloadDir = Join-Path $StageDir "app"
$MdmPayloadDir = Join-Path $StageDir "mdm\RBC\AidenStudio"
$IntuneDir = Join-Path $OutDir "intune"

if (Test-Path -LiteralPath $StageDir) { Remove-Item -Recurse -Force -LiteralPath $StageDir }
if (Test-Path -LiteralPath $IntuneDir) { Remove-Item -Recurse -Force -LiteralPath $IntuneDir }

New-Item -ItemType Directory -Force -Path $AppPayloadDir, $MdmPayloadDir, $IntuneDir | Out-Null

# 1. Stage binaries, notices, and Tier-1 MDM policy payload.
Copy-Item -LiteralPath $BinaryPath -Destination (Join-Path $AppPayloadDir "AidenStudio.exe") -Force
Copy-Item -LiteralPath $ConsolePath -Destination (Join-Path $AppPayloadDir "aiden.com") -Force
Copy-Item -LiteralPath $LicensePath -Destination (Join-Path $AppPayloadDir "LICENSE") -Force
Copy-Item -LiteralPath $NoticesPath -Destination (Join-Path $AppPayloadDir "THIRD-PARTY-NOTICES.txt") -Force
Copy-Item -LiteralPath $IconPath -Destination (Join-Path $AppPayloadDir "aiden.ico") -Force
Copy-Item -LiteralPath $PolicyPath -Destination (Join-Path $MdmPayloadDir "policy.toml") -Force

# 2. Stage ConPTY runtime (conpty.dll + OpenConsole.exe) strictly from local cache or RBC Artifactory mirror.
if (-not [string]::IsNullOrWhiteSpace($ConPtyDir)) {
    $ConPtyDll = Join-Path $ConPtyDir "conpty.dll"
    $OpenConsoleExe = Join-Path $ConPtyDir "OpenConsole.exe"
    if (-not (Test-Path -LiteralPath $ConPtyDll) -or -not (Test-Path -LiteralPath $OpenConsoleExe)) {
        throw "ConPtyDir '$ConPtyDir' must contain both conpty.dll and OpenConsole.exe"
    }
    Copy-Item -LiteralPath $ConPtyDll -Destination (Join-Path $AppPayloadDir "conpty.dll") -Force
    Copy-Item -LiteralPath $OpenConsoleExe -Destination (Join-Path $AppPayloadDir "OpenConsole.exe") -Force
} else {
    $ConPtyZip = Join-Path $StageDir "conpty-bundle.zip"
    $ConPtyShaFile = Join-Path $StageDir "conpty-bundle.zip.sha256"
    $Headers = @{}
    if ($env:RBC_ARTIFACTORY_TOKEN) {
        $Headers["Authorization"] = "Bearer $($env:RBC_ARTIFACTORY_TOKEN)"
    }
    Write-Host "Fetching pinned ConPTY runtime from RBC Artifactory mirror: $ConPtyMirrorUrl"
    Invoke-WebRequest -Uri $ConPtyMirrorUrl -Headers $Headers -OutFile $ConPtyZip -UseBasicParsing
    Invoke-WebRequest -Uri $ConPtyShaUrl -Headers $Headers -OutFile $ConPtyShaFile -UseBasicParsing

    $ExpectedSha = ((Get-Content -Raw -LiteralPath $ConPtyShaFile).Trim() -split '\s+')[0].ToLowerInvariant()
    $ActualSha = (Get-FileHash -Algorithm SHA256 -LiteralPath $ConPtyZip).Hash.ToLowerInvariant()
    if ($ActualSha -ne $ExpectedSha) {
        throw "ConPTY SHA-256 mismatch from Artifactory! Expected $ExpectedSha, got $ActualSha"
    }
    $ConPtyExtract = Join-Path $StageDir "conpty-extract"
    Expand-Archive -LiteralPath $ConPtyZip -DestinationPath $ConPtyExtract -Force
    Copy-Item -LiteralPath (Join-Path $ConPtyExtract "conpty.dll") -Destination (Join-Path $AppPayloadDir "conpty.dll") -Force
    Copy-Item -LiteralPath (Join-Path $ConPtyExtract "OpenConsole.exe") -Destination (Join-Path $AppPayloadDir "OpenConsole.exe") -Force
    Remove-Item -Recurse -Force -LiteralPath $ConPtyExtract, $ConPtyZip, $ConPtyShaFile
}

# 3. Optional Authenticode code signing of staged PE executables.
function Invoke-RbcCodeSign {
    param([string]$TargetFile)
    if ([string]::IsNullOrWhiteSpace($CertThumbprint)) { return }
    $SignTool = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if (-not $SignTool) {
        throw "signtool.exe is required when -CertThumbprint is specified"
    }
    & $SignTool.Source sign /sha1 $CertThumbprint /fd SHA256 /tr $TimestampUrl /td SHA256 $TargetFile
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe failed on $TargetFile (exit $LASTEXITCODE)"
    }
}

Invoke-RbcCodeSign -TargetFile (Join-Path $AppPayloadDir "AidenStudio.exe")
Invoke-RbcCodeSign -TargetFile (Join-Path $AppPayloadDir "aiden.com")

# 4. Generate WiX v4 MSI definition (AidenStudio.wxs).
$WxsPath = Join-Path $StageDir "AidenStudio.wxs"
$PolicySha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $MdmPayloadDir "policy.toml")).Hash.ToLowerInvariant()
$WxsContent = @"
<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
  <Package Name="RBC Aiden Studio"
           Manufacturer="Royal Bank of Canada (RBC)"
           Version="$Version"
           UpgradeCode="{4E57A6D4-8E94-4A12-9F50-A1DE00000101}"
           Scope="perMachine"
           InstallerVersion="500">
    <MajorUpgrade DowngradeErrorMessage="A newer version of RBC Aiden Studio is already installed." />
    <MediaTemplate EmbedCab="yes" CompressionLevel="high" />
    <Icon Id="AidenIcon.ico" SourceFile="app\aiden.ico" />
    <Property Id="ARPPRODUCTICON" Value="AidenIcon.ico" />
    <Property Id="ARPURLINFOABOUT" Value="https://aiden.rbc.com" />

    <StandardDirectory Id="ProgramFiles64Folder">
      <Directory Id="RBCDIR" Name="RBC">
        <Directory Id="INSTALLFOLDER" Name="Aiden Studio">
          <Component Id="MainApplication" Guid="{4E57A6D4-8E94-4A12-9F50-A1DE00000201}">
            <File Id="AidenStudioExe" Source="app\AidenStudio.exe" KeyPath="yes" />
            <File Id="AidenConsoleCom" Source="app\aiden.com" />
            <File Id="ConPtyDll" Source="app\conpty.dll" />
            <File Id="OpenConsoleExe" Source="app\OpenConsole.exe" />
            <File Id="LicenseTxt" Source="app\LICENSE" />
            <File Id="ThirdPartyNoticesTxt" Source="app\THIRD-PARTY-NOTICES.txt" />
            <Environment Id="AddAidenToSystemPath"
                         Name="PATH"
                         Value="[INSTALLFOLDER]"
                         Permanent="no"
                         Part="last"
                         Action="set"
                         System="yes" />
            <RegistryKey Root="HKLM" Key="Software\Classes\aiden">
              <RegistryValue Type="string" Value="URL:Aiden Studio Protocol" />
              <RegistryValue Name="URL Protocol" Type="string" Value="" />
              <RegistryKey Key="shell\open\command">
                <RegistryValue Type="string" Value="&quot;[INSTALLFOLDER]AidenStudio.exe&quot; &quot;%1&quot;" />
              </RegistryKey>
            </RegistryKey>
            <RegistryKey Root="HKLM" Key="Software\RBC\AidenStudio">
              <RegistryValue Name="AppUserModelID" Type="string" Value="ca.rbc.aidenstudio" />
              <RegistryValue Name="Version" Type="string" Value="$Version" />
              <RegistryValue Name="ArtifactoryBase" Type="string" Value="$ArtifactoryBase" />
            </RegistryKey>
          </Component>
        </Directory>
      </Directory>
    </StandardDirectory>

    <StandardDirectory Id="CommonAppDataFolder">
      <Directory Id="ProgramDataRBC" Name="RBC">
        <Directory Id="ProgramDataAiden" Name="AidenStudio">
          <Component Id="Tier1MdmPolicy" Guid="{4E57A6D4-8E94-4A12-9F50-A1DE00000301}">
            <File Id="EnterprisePolicyToml" Source="mdm\RBC\AidenStudio\policy.toml" KeyPath="yes" />
          </Component>
        </Directory>
      </Directory>
    </StandardDirectory>

    <StandardDirectory Id="ProgramMenuFolder">
      <Directory Id="ApplicationProgramsFolder" Name="RBC Aiden Studio">
        <Component Id="StartMenuShortcut" Guid="{4E57A6D4-8E94-4A12-9F50-A1DE00000401}">
          <Shortcut Id="AidenStudioShortcut"
                    Name="Aiden Studio"
                    Description="RBC Sovereign Multi-Persona Engineering, Workbench, Desk &amp; Governance Studio"
                    Target="[INSTALLFOLDER]AidenStudio.exe"
                    WorkingDirectory="INSTALLFOLDER"
                    Icon="AidenIcon.ico">
            <ShortcutProperty Key="System.AppUserModel.ID" Value="ca.rbc.aidenstudio" />
          </Shortcut>
          <RemoveFolder Id="CleanStartMenuFolder" On="uninstall" />
          <RegistryValue Root="HKLM" Key="Software\RBC\AidenStudio" Name="StartMenuInstalled" Type="integer" Value="1" KeyPath="yes" />
        </Component>
      </Directory>
    </StandardDirectory>

    <Feature Id="Complete" Title="RBC Aiden Studio" Level="1">
      <ComponentRef Id="MainApplication" />
      <ComponentRef Id="Tier1MdmPolicy" />
      <ComponentRef Id="StartMenuShortcut" />
    </Feature>
  </Package>
</Wix>
"@
Set-Content -LiteralPath $WxsPath -Value $WxsContent -Encoding UTF8

$MsiPath = Join-Path $OutDir $MsiFileName
if (-not $StageOnly) {
    $WixCmd = Get-Command wix.exe -ErrorAction SilentlyContinue
    if (-not $WixCmd) {
        throw "WiX v4 CLI (wix.exe) is not on PATH. Install WiX v4 from RBC Artifactory or pass -StageOnly."
    }
    Push-Location $StageDir
    try {
        & $WixCmd.Source build -arch $Arch -o $MsiPath $WxsPath
        if ($LASTEXITCODE -ne 0) {
            throw "wix build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
    Invoke-RbcCodeSign -TargetFile $MsiPath
}

# 5. Generate Microsoft Intune MDM Win32 scripts & manifest.
$InstallScript = @"
#Requires -RunAsAdministrator
Set-StrictMode -Version Latest
`$ErrorActionPreference = 'Stop'

`$Msi = Join-Path `$PSScriptRoot '$MsiFileName'
`$PolicySrc = Join-Path `$PSScriptRoot 'policy.toml'
`$MdmDir = Join-Path `$env:ProgramData 'RBC\AidenStudio'
`$MdmPolicy = Join-Path `$MdmDir 'policy.toml'
`$LogFile = Join-Path `$env:ProgramData 'RBC\AidenStudio\install.log'

New-Item -ItemType Directory -Force -Path `$MdmDir | Out-Null
Copy-Item -LiteralPath `$PolicySrc -Destination `$MdmPolicy -Force

# Enforce read-only ACL for non-administrators on Tier-1 MDM policy.
icacls `$MdmPolicy /inheritance:r /grant:r "SYSTEM:(F)" "Administrators:(F)" "Users:(R)" | Out-Null

`$ArgsList = @('/i', "`"`$Msi`"", '/qn', '/norestart', '/L*v', "`"`$LogFile`"")
`$Proc = Start-Process -FilePath 'msiexec.exe' -ArgumentList `$ArgsList -Wait -PassThru
exit `$Proc.ExitCode
"@
Set-Content -LiteralPath (Join-Path $IntuneDir "install-intune.ps1") -Value $InstallScript -Encoding UTF8

$UninstallScript = @"
#Requires -RunAsAdministrator
Set-StrictMode -Version Latest
`$ErrorActionPreference = 'Stop'

`$Msi = Join-Path `$PSScriptRoot '$MsiFileName'
`$Proc = Start-Process -FilePath 'msiexec.exe' -ArgumentList @('/x', "`"`$Msi`"", '/qn', '/norestart') -Wait -PassThru
exit `$Proc.ExitCode
"@
Set-Content -LiteralPath (Join-Path $IntuneDir "uninstall-intune.ps1") -Value $UninstallScript -Encoding UTF8

$DetectScript = @"
Set-StrictMode -Version Latest
`$Exe = Join-Path `$env:ProgramFiles 'RBC\Aiden Studio\AidenStudio.exe'
`$Policy = Join-Path `$env:ProgramData 'RBC\AidenStudio\policy.toml'
`$RegPath = 'HKLM:\Software\RBC\AidenStudio'

if (-not (Test-Path -LiteralPath `$Exe)) { exit 1 }
if (-not (Test-Path -LiteralPath `$Policy)) { exit 1 }
if (-not (Test-Path -LiteralPath `$RegPath)) { exit 1 }

`$InstalledVer = (Get-ItemProperty -Path `$RegPath -Name 'Version' -ErrorAction SilentlyContinue).Version
`$ActualPolicySha = (Get-FileHash -Algorithm SHA256 -LiteralPath `$Policy).Hash.ToLowerInvariant()

if (`$InstalledVer -eq '$Version' -and `$ActualPolicySha -eq '$PolicySha256') {
    Write-Output "Detected RBC Aiden Studio `$InstalledVer with locked Tier-1 MDM policy"
    exit 0
}
exit 1
"@
Set-Content -LiteralPath (Join-Path $IntuneDir "detect-intune.ps1") -Value $DetectScript -Encoding UTF8
Copy-Item -LiteralPath (Join-Path $MdmPayloadDir "policy.toml") -Destination (Join-Path $IntuneDir "policy.toml") -Force

$IntuneManifest = [ordered]@{
    displayName             = "RBC Aiden Studio ($Version $Arch)"
    publisher               = "Royal Bank of Canada (RBC)"
    appBundleId             = "ca.rbc.aidenstudio"
    version                 = $Version
    architecture            = $Arch
    installCommandLine      = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File install-intune.ps1"
    uninstallCommandLine    = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File uninstall-intune.ps1"
    detectionScript         = "detect-intune.ps1"
    mdmPolicyDestination    = '%ProgramData%\RBC\AidenStudio\policy.toml'
    mdmPolicySha256         = $PolicySha256
    artifactorySource       = "$ArtifactoryTarget/$MsiFileName"
    adGroupAssignments      = @(
        "RBC-ENGINEERING",
        "RBC-BUSINESS-ANALYSTS",
        "RBC-CAPITAL-MARKETS-DESK",
        "RBC-GENAI-CONTRACTORS"
    )
    returnCodes             = @(
        @{ returnCode = 0; type = "success" },
        @{ returnCode = 1707; type = "success" },
        @{ returnCode = 3010; type = "softReboot" },
        @{ returnCode = 1618; type = "retry" }
    )
}
$IntuneManifest | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $IntuneDir "intune-app-manifest.json") -Encoding UTF8

# 6. Emit SHA-256 checksum manifest and CycloneDX 1.5 JSON SBOM.
$HashTargets = [System.Collections.Generic.List[string]]::new()
foreach ($Rel in @(
    "stage\app\AidenStudio.exe",
    "stage\app\aiden.com",
    "stage\app\conpty.dll",
    "stage\app\OpenConsole.exe",
    "stage\app\LICENSE",
    "stage\app\THIRD-PARTY-NOTICES.txt",
    "stage\mdm\RBC\AidenStudio\policy.toml",
    "stage\AidenStudio.wxs",
    "intune\intune-app-manifest.json"
)) {
    $HashTargets.Add($Rel)
}
if ((-not $StageOnly) -and (Test-Path -LiteralPath $MsiPath)) {
    $HashTargets.Add($MsiFileName)
}

$ManifestLines = [System.Collections.Generic.List[string]]::new()
$ArtifactRecords = [System.Collections.Generic.List[hashtable]]::new()
foreach ($Rel in $HashTargets) {
    $Full = Join-Path $OutDir $Rel
    $Sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $Full).Hash.ToLowerInvariant()
    $NormRel = $Rel.Replace("\", "/")
    $ManifestLines.Add("$Sha  $NormRel")
    $ArtifactRecords.Add(@{ path = $NormRel; sha256 = $Sha })
}
$ManifestPath = Join-Path $OutDir "SHA256SUMS.txt"
Set-Content -LiteralPath $ManifestPath -Value ($ManifestLines -join "`n") -Encoding UTF8

$SbomPath = Join-Path $OutDir $SbomFileName
$Sbom = [ordered]@{
    bomFormat    = "CycloneDX"
    specVersion  = "1.5"
    version      = 1
    metadata     = [ordered]@{
        timestamp = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        supplier  = @{ name = "Royal Bank of Canada (RBC)"; url = @("https://aiden.rbc.com") }
        component = [ordered]@{
            type       = "application"
            name       = "Aiden Studio"
            version    = $Version
            purl       = "pkg:generic/rbc/aiden-studio@$Version?arch=$Arch&os=windows"
            licenses   = @(@{ license = @{ id = "MIT" } })
            properties = @(
                @{ name = "rbc:app-user-model-id"; value = "ca.rbc.aidenstudio" },
                @{ name = "rbc:mdm-policy-path"; value = '%ProgramData%\RBC\AidenStudio\policy.toml' },
                @{ name = "rbc:mdm-policy-sha256"; value = $PolicySha256 },
                @{ name = "rbc:artifactory-target"; value = $ArtifactoryTarget }
            )
        }
    }
    rbcArtifacts = $ArtifactRecords
}
$Sbom | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $SbomPath -Encoding UTF8

# 7. Optional SHA-256 verification against published RBC Artifactory manifest.
if ($VerifyArtifactoryChecksums) {
    $RemoteManifestUrl = "$ArtifactoryTarget/SHA256SUMS.txt"
    $Headers = @{}
    if ($env:RBC_ARTIFACTORY_TOKEN) {
        $Headers["Authorization"] = "Bearer $($env:RBC_ARTIFACTORY_TOKEN)"
    }
    Write-Host "Verifying local artifacts against Artifactory manifest: $RemoteManifestUrl"
    $RemoteText = (Invoke-WebRequest -Uri $RemoteManifestUrl -Headers $Headers -UseBasicParsing).Content
    $RemoteMap = @{}
    foreach ($Line in ($RemoteText -split "`r?`n")) {
        if ($Line -match '^([0-9a-fA-F]{64})\s+(.+)$') {
            $RemoteMap[$Matches[2].Trim()] = $Matches[1].ToLowerInvariant()
        }
    }
    foreach ($Rec in $ArtifactRecords) {
        if ($RemoteMap.ContainsKey($Rec.path)) {
            if ($RemoteMap[$Rec.path] -ne $Rec.sha256) {
                throw "Artifactory SHA-256 mismatch for $($Rec.path): local=$($Rec.sha256) remote=$($RemoteMap[$Rec.path])"
            }
        }
    }
    Write-Host "Artifactory SHA-256 verification PASSED."
}

Write-Host "=== RBC Aiden Studio Windows Enterprise Package Ready ==="
Write-Host "  Staged App Dir:     $AppPayloadDir"
Write-Host "  Tier-1 MDM Policy:  $(Join-Path $MdmPayloadDir 'policy.toml')"
Write-Host "  WiX Manifest:       $WxsPath"
if (-not $StageOnly) {
    Write-Host "  MSI Installer:      $MsiPath"
} else {
    Write-Host "  MSI Installer:      skipped (-StageOnly)"
}
Write-Host "  Intune Win32 Dir:   $IntuneDir"
Write-Host "  SHA-256 Manifest:   $ManifestPath"
Write-Host "  CycloneDX SBOM:     $SbomPath"
Write-Host "  Artifactory Target: $ArtifactoryTarget/"
