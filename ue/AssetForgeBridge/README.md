# AssetForge Bridge for Unreal Editor

AssetForge Bridge is an editor-only Unreal plugin. It uses a small JSON file queue under `Saved/AssetForgeBridge` so the desktop application can communicate with multiple Unreal Engine versions without linking the desktop app to Unreal libraries.

## Install

Copy `AssetForgeBridge` into the project's `Plugins` directory, regenerate project files, enable the plugin, and restart the Unreal Editor.

The plugin creates these files inside the current project:

```text
Saved/AssetForgeBridge/status.json
Saved/AssetForgeBridge/inbox/*.json
Saved/AssetForgeBridge/outbox/*.json
```

In AssetForge, choose the project's `Saved/AssetForgeBridge` directory and register it. The desktop side validates both directory names and `status.json` before it can write a command. The bridge API never accepts an arbitrary write root.

## Protocol

Every command has `schemaVersion: "1"` and a caller-generated `requestId`. Write a complete JSON file to a temporary name, then rename it to `inbox/<requestId>.json` so the editor never reads a partial file.

### Ping

```json
{
  "schemaVersion": "1",
  "requestId": "request-001",
  "operation": "ping"
}
```

### Import

```json
{
  "schemaVersion": "1",
  "requestId": "request-002",
  "operation": "import",
  "sourceFiles": ["C:/Assets/Chair.glb", "C:/Assets/Chair_BaseColor.png"],
  "destinationPath": "/Game/AssetForge/Chair",
  "replaceExisting": false,
  "save": true
}
```

### Export

```json
{
  "schemaVersion": "1",
  "requestId": "request-003",
  "operation": "export",
  "assetPaths": ["/Game/AssetForge/Chair/SM_Chair"],
  "exportPath": "C:/Exports/Chair"
}
```

## Compatibility strategy

The first adapter uses `AssetTools` and `UAssetImportTask`, which are available in the long-lived editor scripting surface across UE 4.27 and UE 5.x. The desktop protocol stays unchanged. A separate UE5 adapter can add Interchange pipelines for formats that benefit from them, while the legacy adapter remains the fallback for older projects and unsupported formats.

The plugin is editor-only and does not ship into packaged games. It also does not expose a network listener. This keeps version and security behavior predictable while the desktop application controls the queue.
