import { useEffect, useRef, useState, type ReactNode } from 'react'
import { ArrowRight, Check, ChevronRight, CircleCheck, ClipboardCopy, FileBox, FolderOpen, History, Plug, RefreshCw, Search, Sparkles, X } from 'lucide-react'
import { actions, desktop, size, states, time, toolNames } from '../lib/bridge'
import { examples, parseCommand, type Intent } from '../lib/aiCommands'
import { ExtractionList, ExtractionPanel, type ExtractionControls } from './Extraction'
import { DialogTitleBar } from './TitleBar'
import type { Asset, Overview, Plan, PlanOp, Project, Tool, UnrealObject } from '../lib/types'

type Props = { close: () => void }
export function Modal({title, children, close, wide}: Props & {title: string, children: ReactNode, wide?: boolean}) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const node = dialog.current!
    node.showModal()
    return () => node.close()
  }, [])
  return <dialog className={wide ? 'wide' : ''} ref={dialog} aria-label={title} onCancel={e=>{e.preventDefault();close()}}
    onClick={e => { if (e.target === dialog.current) close() }}>
    <div className="modal-inner"><header><h2>{title}</h2><button className="icon" aria-label="关闭" onClick={close}><X size={17}/></button></header>
    {children}</div>
    <DialogTitleBar title={title}/>
  </dialog>
}

export function ProjectList({projects, current, select}: {projects: Project[], current?: Project, select: (id:string) => void}) {
  return <div className="entries">{projects.map(p => <button key={p.id} className={'entry ' + (current?.id===p.id?'selected':'')} onClick={()=>select(p.id)}>
    <span className={'dot '+(p.online?'online':'')} /><span className="copy"><strong>{p.name} · UE {p.engineVersion}</strong><small title={p.file}>{p.file}</small></span>
    <span>{p.registryLoading?'扫描中':p.online?'在线':'离线'}</span><ChevronRight size={14}/></button>)}</div>
}

export function UnrealView({data, project, select, connect, install, refresh, plan, disabled, extraction}: {
  extraction:ExtractionControls
  data:Overview, project?:Project, select:(id:string)=>void, connect:()=>void, install:()=>void, refresh:()=>void,
  plan:(op:PlanOp,target?:string)=>void, disabled:boolean
}) {
  const [filter,setFilter]=useState('')
  const [rows,setRows]=useState<UnrealObject[]>([])
  const [error,setError]=useState('')
  useEffect(()=>{
    let stale=false
    setError('')
    setRows([])
    if(!project) return
    const timer=window.setTimeout(()=>desktop<{objects: UnrealObject[]}>('list_project_assets',{projectId:project.id,query:filter})
      .then(r=>{if(!stale)setRows(r.objects)}).catch(e=>{if(!stale)setError(String(e))}),150)
    return ()=>{stale=true;clearTimeout(timer)}
  },[project?.id,project?.connectedAt,filter])
  const folders=Array.from(new Set(rows.flatMap(o=>{
    const parts=o.path.split('/').slice(0,-1)
    return parts.slice(2).map((_,i)=>parts.slice(0,3+i).join('/'))
  }))).sort()
  return <>
    <div className="heading"><div><h1>Unreal 工程</h1><p>按目标工程和 UE 版本管理资产。</p></div></div>
    <div className="row wrap">
      <button className="primary" disabled={disabled} onClick={connect}><Plug/>连接工程</button>
      <button disabled={disabled} onClick={install}>安装桥接器</button>
      {project && <button disabled={disabled} onClick={refresh}><RefreshCw/>刷新对象</button>}
    </div>
    {!data.projects.length && <div className="guide">
      <h3>首次连接</h3><ol><li>关闭目标工程，点「安装桥接器」并选择 .uproject 文件。</li>
      <li>用对应版本的 UE 打开工程，在插件列表确认 AssetForge Bridge 已启用。</li>
      <li>点「连接工程」，再次选择同一文件。连接成功后可从资产库发起导入。</li></ol>
      <p>本机预编译版本适用 UE 5.7 和 5.9。已有同名插件会保留。</p>
    </div>}
    <ProjectList projects={data.projects} current={project} select={select}/>
    {project&&<><ExtractionPanel key={project.id} project={project} disabled={disabled} data={data} folders={folders} {...extraction}/>
    <ExtractionList projectId={project.id} data={data} disabled={disabled} {...extraction}/></>}
    {project?.registryLoading&&<div className="notice">UE 正在扫描资产注册表，首次导入可能需要等待。扫描结束后可点「刷新对象」更新列表。</div>}
    {project && <><div className="section-heading"><h3>项目对象</h3><button disabled={!project.online||disabled} onClick={()=>plan('export')}>按路径导出</button></div>
      <div className="search"><Search/><input placeholder="按名称、路径或 UE 类名搜索" value={filter} onChange={e=>setFilter(e.target.value)}/></div>
      <p className="hint">{project.online?'按需刷新工程快照':'当前为离线快照'} · 已收录 {project.objectCount.toLocaleString()} 个对象，按名称、路径或 UE 类型搜索，每次显示前 200 条结果</p>
      {error && <p className="error">{error}</p>}
      <div className="entries">{rows.map(obj=><div className="entry" key={obj.path}><FileBox size={17}/>
        <div className="copy"><strong>{obj.path.split('.').pop()}</strong><small title={obj.path}>{obj.kind} · {obj.path}</small></div>
        {project.batchExtraction?<button disabled={!project.online||disabled||!project.targetLibraryId} title="提取当前对象及其引用贴图"
          onClick={()=>extraction.send('extract_ue',{projectId:project.id,libraryId:project.targetLibraryId,mode:'all',assetPaths:[obj.path]})}>提取到库</button>:
          ['Texture2D','StaticMesh','SkeletalMesh'].includes(obj.kind)&&<button disabled={!project.online || disabled} onClick={()=>plan('export',obj.path)}>导出</button>}</div>)}
      {!rows.length && <p className="hint">没有匹配的对象。</p>}</div></>}
  </>
}

export function PlanForm({op, initial, selection, project, data, close, ready}:Props & {
  op:PlanOp,initial?:string,selection:Asset[],project?:Project,data:Overview,ready:(plan:Plan)=>void
}) {
  const canBundle=op!=='export'&&selection.some(a=>a.format==='FBX'&&a.ueClass&&a.textureCount>0)
  const [includeTextures,setIncludeTextures]=useState(canBundle)
  const [target,setTarget]=useState(initial ?? (op==='import'?'/Game/AssetForge':op==='content'?'AF_Shared':''))
  const [projectId,setProjectId]=useState(project?.online?project.id:data.projects.find(p=>p.online)?.id??'')
  const [busy,setBusy]=useState(false)
  const [error,setError]=useState('')
  async function prepare(){
    setBusy(true)
    try {
      const args:Record<string,unknown>={projectId,target:target.trim()}
      if(op!=='export')args.assetIds=selection.map(asset=>asset.id)
      if(canBundle&&includeTextures)args.includeTextures=true
      ready(await desktop<Plan>(toolNames[op],args))
    }catch(e){setError(String(e))}finally{setBusy(false)}
  }
  return <Modal close={busy?()=>{}:close} title={actions[op]}>
    <form onSubmit={e=>{e.preventDefault();void prepare()}}>
      <label>目标工程<select required value={projectId} onChange={e=>setProjectId(e.target.value)}>
        <option value="" disabled>请先连接 UE 工程</option>
        {data.projects.map(p=><option key={p.id} disabled={!p.online} value={p.id}>{p.name} · {p.engineVersion} · {p.file}{!p.online?'（离线）':''}</option>)}
      </select></label>
      {op!=='export'&&<div className="source-list">{selection.map(a=><div key={a.id}>{a.relativePath} · {size(a.size)}</div>)}</div>}
      {canBundle&&<><label className="row"><input type="checkbox" checked={includeTextures} onChange={e=>setIncludeTextures(e.target.checked)}/>随 UE 导出的 FBX 一起导入关联贴图</label>
        {includeTextures&&<p className="hint">共享贴图只导入一次。模型和贴图合计最多 32 个文件。材质蓝图需要在 UE 中还原。</p>}</>}
      <label>{op==='export'?'UE 对象路径':op==='import'?'内容浏览器目录':'插件名称'}
        <input required value={target} placeholder={op==='export'?'/Game/Props/SM_Chair.SM_Chair':undefined} onChange={e=>setTarget(e.target.value)}/></label>
      <p className="hint">{op==='import'?'内容、配置和目标相同且原对象仍存在时复用。遇到同名冲突保留原资产。':
        op==='export'?'网格导出为 FBX，贴图导出为 TGA，声波导出为 WAV。文件进入工程 Saved/AssetForgeBridge/exports 的独立任务目录。':
        '从源文件重新生成独立内容插件，保存到工程 Saved/AssetForgeBridge/content 下的版本目录。请用新的 AF_ 名称。'}</p>
      {error&&<p className="error">{error}</p>}
      <footer><button type="button" disabled={busy} onClick={close}>取消</button><button className="primary" disabled={busy||!projectId}>{busy?'正在校验源文件…':'生成计划'}<ArrowRight/></button></footer>
    </form>
  </Modal>
}

export function PlanReview({plan,data,close,submit,disabled,error}:Props & {error:string,plan:Plan,data:Overview,submit:(action:string)=>void,disabled:boolean}){
  const result=plan.result
  const linked=new Set(plan.linkedTextureIds)
  const sourceRow=(source:Plan['items'][number])=><div className="item" key={source.assetId}>
    <strong>{source.name}</strong><p>{data.libraries.find(l=>l.id===source.libraryId)?.path} · {size(source.size)}</p>
    <code>SHA-256 {source.sha256}</code>
    {source.existing.length>0 && <p className="green">待核验复用 · {source.existing.join('、')}</p>}
    {!!source.dependencies.length&&<details><summary>关联文件 · {source.dependencies.length}</summary>
      {source.dependencies.map(dep=><small key={dep.relativePath}>{dep.relativePath}<br/>{dep.sha256}</small>)}</details>}
  </div>
  return <Modal close={close} title={actions[plan.operation]+' · '+states[plan.state]}>
    <div className="details">
      <p className="eyebrow">{plan.client==='mcp'?'MCP 请求':'桌面请求'} · {time(plan.createdAt)}</p>
      <h3>{plan.projectName} · UE {plan.engineVersion}</h3>
      <p>{data.projects.find(p=>p.id===plan.projectId)?.file}</p><code>{plan.target}</code>
      {plan.items.filter(s=>!linked.has(s.assetId)).map(sourceRow)}
      {linked.size>0&&<details><summary>随模型导入的贴图 · {linked.size} 张</summary>
        {plan.items.filter(s=>linked.has(s.assetId)).map(sourceRow)}</details>}
      {plan.state==='pending' && <p className="hint">确认后将在目标编辑器中执行。仅复用记录匹配且仍存在的对象，不覆盖同名资源。</p>}
      {error&&<p role="alert" className="error">{error}</p>}
      {disabled&&<p className="hint">正在处理请求，请等待 UE 回执…</p>}
      {result?.error && <p className="error">{result.error}</p>}
      {result?.results?.map((r,i)=><div key={i} className="item">
        <strong className={r.status==='failed'?'error':'green'}>{r.name} · {{failed:'失败',skipped:'已复用',imported:'已导入'}[r.status]}</strong>
        {r.error&&<p>{r.error}</p>}{r.objectPaths?.map(path=><code key={path}>{path}</code>)}</div>)}
      {result?.output && <code>{result.output}</code>}
      {plan.operation==='content' && plan.state==='succeeded'&&<p>将完整插件文件夹复制到相同 UE 版本工程的 Plugins 目录，在编辑器启用。保留所需的引擎材质及 Interchange 依赖。</p>}
    </div>
    <footer>{plan.state==='pending'?<>
      <button disabled={disabled} onClick={()=>submit('cancel_plan')}>取消计划</button>
      <button disabled={disabled} className="primary" onClick={()=>submit('execute_plan')}><Check/>确认执行</button></>:<>
      {['running','unknown'].includes(plan.state)&&<button disabled={disabled} onClick={()=>submit('reconcile_plan')}>查询回执</button>}
      {result?.output&&plan.state==='succeeded'&&<button onClick={()=>submit('reveal_output')}><FolderOpen/>定位产物</button>}
      <button onClick={close}>关闭</button></>}</footer>
  </Modal>
}

export function Timeline({data,select,extraction,disabled}:{data:Overview,extraction:ExtractionControls,disabled:boolean,select:(plan:Plan)=>void}){
  const plans=data.plans
  return <>
    <div className="heading"><div><h1>任务与记录</h1><p>点击任务查看源文件、导入对象和执行回执。</p></div></div>
    <ExtractionList data={data} disabled={disabled} {...extraction}/>
    {data.extractions.length>0&&plans.length>0&&<div className="section-heading"><h3>导入与导出计划</h3></div>}
    <div className="entries">{plans.map(plan=>
      <button key={plan.id} className="entry" onClick={()=>select(plan)}>
        {plan.client==='mcp'?<Sparkles/>:<History/>}
        <span className="copy"><strong>{actions[plan.operation]} · {plan.target}</strong>
        <small>{plan.client==='mcp'?'MCP':'桌面'} · {plan.projectName} · UE {plan.engineVersion} · {time(plan.createdAt)}</small></span>
        <span className={'pill '+plan.state}>{states[plan.state]}</span><ChevronRight/></button>)}
    {!plans.length&&!data.extractions.length&&<div className="guide"><h3>暂无任务</h3><p>在资产库选中模型或贴图后即可生成导入计划。AI 提交的请求也会出现在这里，等待确认。</p></div>}</div>
  </>
}

export function AgentView({tools,executable,open,channel,profile}:{
  tools:Tool[], executable:string, open:()=>void, channel:string, profile?:string
}){
  const [mode,setMode]=useState<'read'|'control'|'plans'>('read')
  const [format,setFormat]=useState<'json'|'toml'>('json')
  const [copied,setCopied]=useState('')
  const args=['--mcp',...(mode!=='read'?['--allow-ui']:[]),...(mode==='plans'?['--allow-plans']:[]),...(profile?['--profile',profile]:[])]
  const config=format==='json'?JSON.stringify({mcpServers:{assetforge:{command:executable,args}}},null,2):
    '[mcp_servers.assetforge]\ncommand = '+JSON.stringify(executable)+'\nargs = '+JSON.stringify(args)
  const available=tools.filter(t=>t.desktop?mode!=='read':!t.name.startsWith('prepare_')||mode==='plans')
  return <>
    <div className="heading"><div><h1>AI 工具</h1><p>把资产库接入常用的 AI 客户端。</p></div>
      <button onClick={open}><Sparkles/>试用命令<kbd>Ctrl K</kbd></button></div>
    <section className="guide">
      <div className="row"><h3>连接 AI 客户端</h3><span className="pill">MCP 测试版</span></div>
      <p>选择允许 AI 做的事，复制配置并添加到客户端。普通浏览无需配置。</p>
      <div className="permissions">{([
        ['read','只读查询','查找资产、检查依赖和导入记录'],
        ['control','操作界面','另可切换库、选择资产、调整视角和读取预览图'],
        ['plans','提交计划','另可申请导入、导出和生成内容插件']
      ] as const).map(([value,title,desc])=><button key={value} aria-pressed={mode===value}
        onClick={()=>{setMode(value);setCopied('')}}>
        <strong>{title}{value===mode&&<Check/>}</strong><small>{desc}</small>
      </button>)}</div>
      <div className="row wrap">
        <select aria-label="客户端配置格式" value={format} onChange={e=>{setFormat(e.target.value as 'json'|'toml');setCopied('')}}>
          <option value="json">通用配置 · JSON</option><option value="toml">Codex · TOML</option>
        </select>
        <button disabled={!executable} className="primary" onClick={()=>navigator.clipboard.writeText(config).then(()=>setCopied('已复制')).catch(()=>setCopied('请展开配置手动复制'))}>
          {copied==='已复制'?<CircleCheck/>:<ClipboardCopy/>}{copied||'复制连接配置'}
        </button>
        {mode!=='read'&&<span className="row"><i className={'dot '+(channel==='ready'?'online':'')}/>{channel==='ready'?'桌面控制已就绪':channel==='starting'?'正在连接':'桌面控制不可用'}</span>}
      </div>
      <p>写入 UE 前仍需你在「任务与记录」中确认。新增资产库和工程时由你选择目录或工程文件。</p>
      <details><summary>查看连接配置</summary><pre>{config}</pre></details>
    </section>
    <div className="guide"><h3>可以这样说</h3>
      <p>查找名字里有「石墙」的模型，列出它们的贴图依赖。</p>
      {mode!=='read'&&<p>打开第一个模型，从正面和侧面各给我一张预览图。</p>}
      {mode==='plans'&&<p>把已选模型导入当前工程的 /Game/Props，先把计划给我看。</p>}
    </div>
    <details><summary>高级设置 · 查看 {available.length} 个工具及参数</summary>
      {available.map(t=><details key={t.name}><summary>{t.name}</summary>
        <p>{t.description}</p><pre>{JSON.stringify(t.inputSchema,null,2)}</pre></details>)}
    </details>
  </>
}

export function CommandPalette({close,run}:Props & {run:(intent:Intent)=>Promise<unknown>}){
  const [text,setText]=useState('')
  const [answer,setAnswer]=useState('')
  const [image,setImage]=useState('')
  const [error,setError]=useState('')
  const [busy,setBusy]=useState(false)
  async function execute(raw:string){
    setText(raw);setBusy(true);setError('');setAnswer('');setImage('')
    try{
      const intent=parseCommand(raw)
      if(!intent) throw Error('没有识别出操作。请选择下方命令，或使用工具 JSON。')
      const result=await run(intent)
      if(result&&typeof result==='object'&&'imageUrl' in result&&typeof result.imageUrl==='string'){
        const {imageUrl,...meta}=result
        setImage(imageUrl);setAnswer(JSON.stringify(meta,null,2))
      }else if(result!==undefined) setAnswer(JSON.stringify(result,null,2))
      else close()
    }catch(e){setError(String(e))}finally{setBusy(false)}
  }
  return <Modal title="AI 命令" close={close}>
    <form onSubmit={e=>{e.preventDefault();void execute(text)}}>
      <div className="row"><input autoFocus value={text} placeholder="搜索 木门，或粘贴工具 JSON" onChange={e=>setText(e.target.value)}/>
      <button className="primary" disabled={busy||!text.trim()}>{busy?'处理中':'运行'}<ArrowRight/></button></div>
      <p className="hint">本地指令与结构化工具，不发送源文件。写入操作先生成计划。</p>
    </form>
    <div className="examples">{[...examples,'{"name":"list_libraries","arguments":{}}'].map(x=><button key={x} disabled={busy} onClick={()=>execute(x)}>{x}</button>)}</div>
    {error && <p className="error">{error}</p>}
    {image&&<img src={image} alt="资产预览" style={{maxWidth:'100%',maxHeight:'30vh'}}/>}
    {answer && <pre>{answer}</pre>}
  </Modal>
}
