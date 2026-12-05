# Repairs an existing export of the ytm-rs action group. Does not open or edit
# Streamer.bot data files. Preserves action/sub-action IDs, triggers and commands.
# Export the ytm-rs group to a backup file before running, then Export to Clipboard.
param(
    [Parameter(Mandatory=$true)]
    [string]$StreamerBotDirectory
)
$ErrorActionPreference = 'Stop'
$install = (Resolve-Path -LiteralPath $StreamerBotDirectory).ProviderPath
$windows = $env:WINDIR
if (-not $windows) { $windows = $env:SystemRoot }
if (-not $windows) { throw 'Windows directory not found.' }
$framework = Join-Path $windows 'Microsoft.NET\Framework64\v4.0.30319'
$required = @(
    (Join-Path $install 'Newtonsoft.Json.dll')
    (Join-Path $framework 'mscorlib.dll')
    (Join-Path $framework 'System.dll')
)
foreach ($path in $required) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing reference: $path" }
}
$original = (Get-Clipboard -Raw).Trim()
$bytes = [Convert]::FromBase64String($original)
if ($bytes.Length -lt 14 -or [Text.Encoding]::ASCII.GetString($bytes,0,4) -ne 'SBAE') {
    throw 'Copy a Streamer.bot export string first.'
}
$stream = [IO.MemoryStream]::new($bytes, 4, $bytes.Length - 4)
$gzip = [IO.Compression.GZipStream]::new($stream, [IO.Compression.CompressionMode]::Decompress)
$reader = [IO.StreamReader]::new($gzip, [Text.Encoding]::UTF8)
try { $data = $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose(); $gzip.Dispose(); $stream.Dispose() }
$actions = @($data.data.actions)
if ($actions.Count -eq 0 -or @($actions | Where-Object { $_.group -ne 'ytm-rs' -or $_.name -notlike '[[]ytm-rs[]]*' }).Count -gt 0) {
    throw 'Export only the ytm-rs action group; no other actions should be included.'
}
$count = 0
foreach ($action in $actions) {
    foreach ($sub in @($action.subActions)) {
        if ($sub.type -ne 99999 -or -not $sub.byteCode) { continue }
        $code = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($sub.byteCode))
        # Only original ytm-rs C# sub-actions, not any custom additions.
        if (-not $code.Contains('private const string SnapshotKey = "ytmSnapshot";')) { continue }
        $extra = @($sub.references | Where-Object {
            $_ -and [IO.Path]::GetFileName($_) -notin @('Newtonsoft.Json.dll','mscorlib.dll','System.dll')
        })
        $sub.references = @($required + $extra | Select-Object -Unique)
        $sub.precompile = $true
        $count++
    }
}
if ($count -eq 0) { throw 'No original ytm-rs C# sub-actions found. Clipboard unchanged.' }
$json = $data | ConvertTo-Json -Depth 100 -Compress
$mem = [IO.MemoryStream]::new()
try {
    $magic = [Text.Encoding]::ASCII.GetBytes('SBAE')
    $mem.Write($magic, 0, $magic.Length)
    $gzip = [IO.Compression.GZipStream]::new($mem, [IO.Compression.CompressionMode]::Compress, $true)
    try {
        $payload = [Text.Encoding]::UTF8.GetBytes($json)
        $gzip.Write($payload, 0, $payload.Length)
    } finally { $gzip.Dispose() }
    $updated = [Convert]::ToBase64String($mem.ToArray())
} finally { $mem.Dispose() }
Set-Clipboard -Value $updated
Write-Host "Updated $count ytm-rs C# sub-actions. The repaired import is in your clipboard."
Write-Host 'Review the Import preview; overwrite the ytm-rs actions only. Existing triggers were preserved in the exported JSON.'
