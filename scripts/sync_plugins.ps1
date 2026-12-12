# Installs the built plugin DLLs into the host's plugin folder.
#
# The host loads plugins from a `plugins` folder next to its own executable
# (target/<profile>/plugins). Cargo builds the plugin cdylibs into
# target/<profile>/ - this script copies them (plus their plugin.toml
# manifests) into place.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1          # debug
#   powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1 release  # release

param(
    [ValidateSet("debug", "release")]
    [string]$ProfileKind = "debug"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root "target\$ProfileKind"
$pluginsDir = Join-Path $target "plugins"

$pluginNames = @(
    "log_viewer",
    "process_explorer",
    "bus_inspector",
    "plugin_manager_ui",
    "bus_graph"
)

New-Item -ItemType Directory -Force -Path $pluginsDir | Out-Null

$installed = 0
foreach ($name in $pluginNames) {
    $dll = Join-Path $target "$name.dll"
    if (-not (Test-Path $dll)) {
        Write-Warning "Missing $dll - build first: cargo build --workspace"
        continue
    }
    Copy-Item $dll $pluginsDir -Force
    # plugin.toml lives next to the plugin's source
    $manifest = Join-Path $root "plugins\$name\plugin.toml"
    if (Test-Path $manifest) {
        Copy-Item $manifest (Join-Path $pluginsDir "$name.plugin.toml") -Force
    }
    $installed++
}

Write-Host "Installed $installed plugin(s) into $pluginsDir"
if ($installed -eq 0) {
    Write-Host "Build the workspace first: cargo build --workspace"
    exit 1
}
