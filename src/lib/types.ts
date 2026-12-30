export type AssetKind = 'static_mesh' | 'texture' | 'material' | 'unreal'
export type Asset = {
  id: string
  libraryId: string
  relativePath: string
  name: string
  size: number
  kind: AssetKind
  format: string
  modifiedAt: number
  contentHash: string | null
}
export type Library = {
  id: string
  name: string
  path: string
  kind: 'local' | 'cloud'
  bytes: number
  count: number
  scannedAt: number
}
export type Project = {
  id: string
  name: string
  engineVersion: string
  connectedAt: number
  registryLoading: boolean
  online: boolean
  file: string
}
export type UnrealObject = { path: string, kind: string }
export type Binding = { projectId: string, engineVersion: string, sha256: string, objectPaths: string[], createdAt: number }
export type PlanOp = 'import' | 'export' | 'content'
export type Plan = {
  id: string
  projectId: string
  projectName: string
  operation: PlanOp
  engineVersion: string
  target: string
  client: 'mcp' | 'desktop'
  createdAt: number
  state: 'pending' | 'running' | 'succeeded' | 'failed' | 'partial' | 'cancelled' | 'unknown'
  items: {
    name: string
    libraryId: string
    assetId: string
    size: number
    sha256: string
    dependencies: {relativePath: string, sha256: string}[]
    existing: string[]
  }[]
  result?: {
    output?: string
    error?: string
    results?: { name: string, status: 'imported' | 'failed' | 'skipped', error?: string, objectPaths?: string[] }[]
  }
}
export type Overview = { libraries: Library[], projects: Project[], plans: Plan[], version: string, executable: string, profile?: string }
export type Tool = { name: string, description: string, inputSchema: { required: string[] }, desktop?: boolean }
export type PreviewFiles = {
  path: string
  dependencies: Record<string, string>
  bytes: number
  triangles: number
  edge: number
  pixels: number
  manualRequired: boolean
  key: string
  sidecars: boolean
}
