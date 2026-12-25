# Dokime — SPDX-License-Identifier: Apache-2.0
param(
    [ValidateSet('Select', 'Sign', 'Verify')][string]$Operation = 'Sign',
    [string]$Path
)
$ErrorActionPreference = 'Stop'

# Select Explicit Credentials
$azureNames = @('AZURE_TENANT_ID', 'AZURE_CLIENT_ID', 'AZURE_CLIENT_SECRET',
    'DOKIME_SIGNING_ENDPOINT', 'DOKIME_SIGNING_ACCOUNT', 'DOKIME_SIGNING_PROFILE')
$azureValues = @($azureNames | ForEach-Object { [Environment]::GetEnvironmentVariable($_) })
$azureCount = @($azureValues | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }).Count
if ($azureCount -notin @(0, $azureNames.Count)) { throw 'Azure signing configuration is incomplete.' }
$provider = if ($azureCount -eq $azureNames.Count) { 'azure' } else { 'none' }
if ($Operation -eq 'Select') { Write-Output $provider; exit 0 }
if ($env:DOKIME_AUTHENTICODE_PROVIDER -and $env:DOKIME_AUTHENTICODE_PROVIDER -ne $provider) {
    throw 'Signing credentials do not match the selected provider.'
}
if ($provider -eq 'none') {
    Write-Host '::notice::Authenticode skipped: no signing secrets configured.'
    exit 0
}
$file = (Get-Item -LiteralPath $Path -ErrorAction Stop).FullName
$timestamp = $env:DOKIME_SIGNING_TIMESTAMP
if ([string]::IsNullOrWhiteSpace($timestamp)) { $timestamp = 'http://timestamp.acs.microsoft.com' }
$uri = [uri]$timestamp
if (-not $uri.IsAbsoluteUri -or $uri.Scheme -notin @('http', 'https')) { throw 'An HTTP(S) RFC 3161 timestamp URL is required.' }

# Retain Already Verified Product Bytes Before Bundling
if ($Operation -eq 'Sign') {
    $existing = Get-AuthenticodeSignature -LiteralPath $file
    if ($existing.Status -eq 'Valid' -and $null -ne $existing.TimeStamperCertificate) { exit 0 }
}

# Sign with the Official Action's Module
if ($Operation -eq 'Sign') {
    Import-Module ArtifactSigning -ErrorAction Stop
    Invoke-ArtifactSigning -Endpoint $env:DOKIME_SIGNING_ENDPOINT `
        -CodeSigningAccountName $env:DOKIME_SIGNING_ACCOUNT -CertificateProfileName $env:DOKIME_SIGNING_PROFILE `
        -Files $file -FileDigest SHA256 -TimestampRfc3161 $timestamp -TimestampDigest SHA256 `
        -ExcludeEnvironmentCredential $false -ExcludeWorkloadIdentityCredential $true `
        -ExcludeManagedIdentityCredential $true -ExcludeSharedTokenCacheCredential $true `
        -ExcludeVisualStudioCredential $true -ExcludeVisualStudioCodeCredential $true `
        -ExcludeAzureCliCredential $true -ExcludeAzurePowerShellCredential $true `
        -ExcludeAzureDeveloperCliCredential $true -ExcludeInteractiveBrowserCredential $true
}

# Verify the Final Bytes and Timestamp
$signature = Get-AuthenticodeSignature -LiteralPath $file
if ($signature.Status -ne 'Valid' -or $null -eq $signature.TimeStamperCertificate) {
    throw "Authenticode verification failed for $file (status: $($signature.Status); RFC 3161 timestamp required)."
}
exit 0

