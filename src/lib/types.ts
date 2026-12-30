export type AssetKind = 'static_mesh' | 'material' | 'texture' | 'environment'

export type Asset = {
  id: string
  name: string
  kind: AssetKind
  format: string
  dimensions: string
  triangles?: string
  size: string
  updatedAt: string
  tags: string[]
  color: string
  status: 'indexed' | 'needs-preview' | 'warning'
  description: string
  dependencies: string[]
  sourcePath?: string
}

export type Library = {
  id: string
  name: string
  path: string
  kind?: 'local' | 'cloud'
  count: number
  status: 'ready' | 'scanning'
}
