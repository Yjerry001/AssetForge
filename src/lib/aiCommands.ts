import type { PlanOp } from './types'

export type Intent =
  | { type: 'search', query: string }
  | { type: 'scan' | 'connect' | 'history' | 'inspect' | 'projects' }
  | { type: 'plan', operation: PlanOp, target?: string }
  | { type: 'tool', name: string, args: Record<string, unknown> }

export const examples = ['搜索 砖墙', '扫描当前资产库', '检查选中资产', '连接 UE', '导入选中资产到 /Game/Props',
  '从 UE 导出 /Game/Props/SM_Chair', '生成内容插件 AF_Props', '查看导入记录']

// Free text is limited to reversible UI actions or opening the plan form. Machine commands
// must name a tool advertised by the backend. There is no command to approve a plan.
export function parseCommand(raw: string): Intent | null {
  const input = raw.trim()
  if (input.startsWith('{')) {
    const tool = JSON.parse(input)
    const args = tool.arguments ?? {}
    if (typeof tool.name === 'string' && typeof args === 'object' && !Array.isArray(args)) {
      return { type: 'tool', name: tool.name, args }
    }
    return null
  }
  const search = input.match(/^(?:搜索|查找|search\s+)\s*(.+)$/i)
  if (search) return { type: 'search', query: search[1].trim() }
  if (/^(?:(?:重新)?扫描(?:当前)?(?:资产)?库|scan(?: library)?)$/i.test(input)) return { type: 'scan' }
  if (/^(?:(?:连接|connect)\s*(?:ue|虚幻(?:引擎)?|unreal)|ue)$/i.test(input)) return { type: 'connect' }
  if (/^(?:查看)?(?:任务|导入记录|历史|history)$/i.test(input)) return { type: 'history' }
  if (/^(?:查看)?(?:工程|项目|projects)$/i.test(input)) return { type: 'projects' }
  if (/^(?:检查(?:选中)?(?:资产)?|inspect)$/i.test(input)) return { type: 'inspect' }
  const target = input.match(/\/Game(?:\/[^\s]*)?$/)?.[0]
  if (/^(?:(?:把|将).+)?(?:导入|import)(?:.*(?:ue|虚幻|unreal|\/Game.*|资产))?$/i.test(input))
    return { type: 'plan', operation: 'import', target }
  if (/^(?:从\s*(?:ue|虚幻|unreal)\s*)?(?:导出|export)(?:.*)?$/i.test(input))
    return { type: 'plan', operation: 'export', target }
  const plugin = input.match(/^(?:生成内容插件|新建内容插件|content)(?:\s+(AF_[a-zA-Z0-9_]+))?$/i)
  return plugin ? { type: 'plan', operation: 'content', target: plugin[1] } : null
}
