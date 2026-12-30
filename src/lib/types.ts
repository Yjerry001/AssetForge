export type AssetKind = 'static_mesh' | 'skeletal_mesh' | 'texture' | 'audio' | 'material' | 'blueprint' | 'level' | 'unreal'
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
  textureCount: number
  ueClass?:string
  uePath?:string
  ueVersion?:string
}
export type Library = {
  id: string
  name: string
  path: string
  kind: 'local' | 'cloud'
  bytes: number
  count: number
  attachedTextures: number
  scannedAt: number
}
export type Project = {
  id: string
  name: string
  engineVersion: string
  connectedAt: number
  batchExtraction?:boolean
  targetLibraryId?:string
  registryLoading: boolean
  objectCount: number
  online: boolean
  file: string
}
export type UnrealObject = { path: string, kind: string }
export type ModelTexture = Asset & {modelCount:number}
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
  linkedTextureIds?: string[]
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
export type Extraction = {
  id:string, projectId:string, libraryId:string, createdAt:number
  state:'choosing'|'queued'|'running'|'indexing'|'succeeded'|'partial'|'failed'|'cancelled'
  source?:string, count:number, mode:'all'|'static_mesh'
  result:{folder?:string,visible?:number,attachedTextures?:number,counts?:Partial<Record<AssetKind,number>>,total?:number,done?:number,current?:string,reused?:boolean,failed?:number,
          directExports?:number,preservedPackages?:number,issues?:string[],error?:string}
}
export type Overview = { extractions:Extraction[], libraries: Library[], projects: Project[], plans: Plan[], version: string, executable: string, profile?: string }
export type Tool = { name: string, description: string, inputSchema: { required: string[] }, desktop?: boolean }
export type PreviewFiles = {
  path: string
  dependencies: Record<string, string>
  proxies?:number
  slots?: {index:number,slot:string,material:string,textures:string[],baseColor:string[],normal:string[],roughness?:string[],metallic?:string[],occlusion?:string[],translucent:boolean,twoSided:boolean}[]
  bytes: number
  triangles: number
  edge: number
  pixels: number
  manualRequired: boolean
  key: string
  sidecars: boolean
}
