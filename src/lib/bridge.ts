import { invoke } from '@tauri-apps/api/core'
import type { Asset, AssetKind, Plan, PlanOp } from './types'

export function desktop<T>(action: string, args: Record<string, unknown> = {}) {
  return invoke<T>('desktop', { action, args })
}
export const typeLabels: Record<AssetKind, string> = { static_mesh: '静态模型', skeletal_mesh: '骨骼模型', material: '材质', texture: '贴图', audio: '音频', blueprint: '蓝图', level: '关卡', unreal: 'UE 原生' }
export const actions: Record<PlanOp, string> = { import: '导入 UE', export: '从 UE 导出', content: '生成内容插件' }
export const toolNames: Record<PlanOp, string> = {
  import: 'prepare_import_plan', export: 'prepare_export_plan', content: 'prepare_content_plugin',
}
export const states: Record<Plan['state'], string> = {
  pending: '待确认', running: '执行中', succeeded: '已完成', failed: '失败', partial: '部分完成', cancelled: '已取消', unknown: '待核验',
}
export const canImport = (asset: Asset) => ['GLB','GLTF','FBX','OBJ','PNG','JPEG','JPG','TGA','HDR','EXR','WAV'].includes(asset.format)
export function size(bytes: number) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
  const i = bytes ? Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024))) : 0
  return (bytes / 1024 ** i).toFixed(i ? 1 : 0) + ' ' + units[i]
}
export function time(seconds: number) {
  return new Date(seconds * 1000).toLocaleString('zh-CN', {month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit'})
}
