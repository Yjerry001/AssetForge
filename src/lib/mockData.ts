import type { Asset, Library } from './types'

export const libraries: Library[] = [
  { id: 'library-environment', name: 'Environment Library', path: 'D:/Assets/Environment', count: 1284, status: 'ready' },
  { id: 'library-materials', name: 'Materials', path: 'D:/Assets/Materials', count: 642, status: 'ready' },
  { id: 'library-inbox', name: 'Inbox / New', path: 'D:/Assets/Inbox', count: 37, status: 'scanning' },
]

export const assets: Asset[] = [
  { id: 'asset-entrance', name: 'SM_OldApartmentEntrance', kind: 'static_mesh', format: 'FBX', dimensions: '4.8 × 3.2 × 2.9 m', triangles: '156k tris', size: '48.2 MB', updatedAt: '今天 10:42', tags: ['建筑', '中式', '入口'], color: '#b76e4b', status: 'indexed', description: '老式中式公寓入口静态网格，已提取材质槽和 UV 通道。', dependencies: ['MI_AgedBrick', 'MI_WoodDoor', 'T_Door_Albedo'] },
  { id: 'asset-brick', name: 'MI_AgedBrick', kind: 'material', format: 'UE Material', dimensions: '2K / Tiling 2×2', size: '12.6 MB', updatedAt: '昨天 18:20', tags: ['材质', '砖墙'], color: '#854d3b', status: 'indexed', description: '旧砖墙材质实例，来自 Master_Surface_Wall。', dependencies: ['M_MasterSurfaceWall', 'T_Brick_BaseColor', 'T_Brick_Normal'] },
  { id: 'asset-lamps', name: 'SM_StreetLamps_Set', kind: 'static_mesh', format: 'GLB', dimensions: '6.1 × 1.4 × 4.2 m', triangles: '82k tris', size: '21.4 MB', updatedAt: '昨天 14:07', tags: ['道具', '街道', '灯具'], color: '#d49a50', status: 'indexed', description: '一组可复用的街道灯具，包含 4 个 LOD。', dependencies: ['M_MetalPaint', 'M_Glass'] },
  { id: 'asset-moss', name: 'T_Moss_Grunge_04', kind: 'texture', format: 'EXR', dimensions: '4096 × 4096', size: '38.1 MB', updatedAt: '12月27日', tags: ['纹理', '污渍', '自然'], color: '#607d58', status: 'needs-preview', description: '高动态范围苔藓污渍纹理，可用于顶点混合。', dependencies: [] },
  { id: 'asset-hdr', name: 'HDRI_Overcast_Street', kind: 'environment', format: 'HDR', dimensions: '8192 × 4096', size: '64.8 MB', updatedAt: '12月26日', tags: ['HDRI', '天空', '阴天'], color: '#68788c', status: 'indexed', description: '阴天街道环境光，适合建筑资产快速预览。', dependencies: [] },
  { id: 'asset-window', name: 'SM_Window_Modular_A', kind: 'static_mesh', format: 'OBJ', dimensions: '1.2 × 0.2 × 1.8 m', triangles: '24k tris', size: '8.7 MB', updatedAt: '12月25日', tags: ['建筑', '窗户', '模块化'], color: '#597b83', status: 'warning', description: '模块化窗户，发现 1 个材质槽缺少贴图引用。', dependencies: ['M_WindowFrame', 'T_Window_Grime'] },
]
