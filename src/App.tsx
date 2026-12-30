import { useCallback, useEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { matchingAssets, previewState, useControl, viewResult, type Args } from './lib/controls'
import { ArrowLeft, ArrowRight, Box, Boxes, Check, ChevronRight, CircleAlert, Cpu, FileBox, Folder, FolderOpen, FolderPlus, Grid2X2, History, Image, Layers, LibraryBig, List, LoaderCircle, Music2, Plug, Plus, RefreshCw, Search, Sparkles, Trash2, Workflow, X } from 'lucide-react'
import { actions, canImport, desktop, size, time, typeLabels } from './lib/bridge'
import type { Asset, AssetKind, Binding, ModelTexture, Extraction, Overview, Plan, PlanOp, Tool } from './lib/types'
import type { Intent } from './lib/aiCommands'
import { AgentView, CommandPalette, Modal, PlanForm, PlanReview, Timeline, UnrealView } from './components/Workspace'
import Preview, { useThumbnails, type Viewer } from './components/Preview'
import TitleBar from './components/TitleBar'
import ModelTextures from './components/ModelTextures'
import './styles.css'

const pages = [
  {key:'assets',label:'资产浏览',icon:LibraryBig},
  {key:'ue',label:'Unreal 工程',icon:Plug},
  {key:'plans',label:'任务与记录',icon:History},
  {key:'agent',label:'AI 工具',icon:Cpu},
] as const
type Page = typeof pages[number]['key']
const icons = {static_mesh: Box,skeletal_mesh: Box,texture: Image,audio: Music2,material: Layers,blueprint: Workflow,level: FileBox,unreal: FileBox}
const pageSize=60
const initial:Overview={extractions:[],libraries:[],projects:[],plans:[],version:'0.2.0',executable:''}

function EmptyLibrary({add,disabled}:{add:()=>void,disabled:boolean}) {
  return <section className="empty-library">
    <svg viewBox="0 0 230 156" width="210" aria-hidden="true">
      <defs>
        <linearGradient id="front" x1="0" y1="0" x2="1" y2="1"><stop stopColor="#997efa"/><stop offset="1" stopColor="#5941b6"/></linearGradient>
        <linearGradient id="lid" x1="0" y1="0" x2="1" y2="1"><stop stopColor="#e4dfff"/><stop offset="1" stopColor="#9f8cff"/></linearGradient>
      </defs>
      <g fill="none" stroke="#9282cf" opacity=".25"><path d="M10 91 112 42 220 92 115 146Z M32 81l105 54 M56 69l106 53 M80 57l107 53 M34 103l104-50 M59 116l104-50 M83 129l106-50"/></g>
      <path d="M53 76 113 107 178 75 117 45Z" fill="#5c46ad"/><path d="M53 76v23l60 31v-23Z" fill="#49348f"/><path d="M113 107v23l65-32V75Z" fill="url(#front)"/>
      <path d="M56 63 114 93 174 63 116 34Z" fill="url(#lid)"/><path d="M56 63v9l58 30v-9Z" fill="#7058d1"/><path d="M114 93v9l60-30v-9Z" fill="#9178fc"/>
      <path d="M84 31 115 15 146 31 115 47Z" fill="url(#lid)" stroke="#e2d8ff"/><path d="M84 31v33l31 16V47Z" fill="url(#front)"/><path d="M115 47v33l31-16V31Z" fill="#463592"/>
      <path d="M165 12v16M157 20h16M53 37v10M48 42h10" stroke="#c5b5ff" strokeWidth="2" strokeLinecap="round"/>
    </svg>
    <h2>添加你的第一个资产库</h2>
    <p>选一个存放模型和贴图的文件夹。源文件保留在原位置，索引存放在本机。</p>
    <button className="primary" disabled={disabled} onClick={add}><FolderPlus/>选择文件夹</button>
  </section>
}

type Remote = {libraryId:string,count:number,attachedTextures:number,skipped:number} | null
type Job = {op:PlanOp,target?:string,selection:Asset[]}
type DeleteInfo = {assets:Asset[],textures:{asset:Asset,ownerCount:number,selectedOwnerCount:number,removable:boolean}[]}

export default function App(){
  const [data,setData]=useState<Overview>(initial)
  const [tools,setTools]=useState<Tool[]>([])
  const [page,setPage]=useState<Page>('assets')
  const [libId,setLib]=useState('')
  const [projectId,setProject]=useState('')
  const [assetId,setAsset]=useState('')
  const [assets,setAssets]=useState<Asset[]>([])
  const [selection,setSelection]=useState<Asset[]>([])
  const [total,setTotal]=useState(0)
  const [offset,setOffset]=useState(0)
  const [query,setQuery]=useState('')
  const [filter,setFilter]=useState<AssetKind|''>('')
  const [view,setView]=useState<'grid'|'list'>('grid')
  const [busy,setBusy]=useState('')
  const [message,setMessage]=useState('')
  const [error,setError]=useState('')
  const [palette,setPalette]=useState(false)
  const [form,setForm]=useState<Job>()
  const [plan,setPlan]=useState<Plan>()
  const [remove,setRemove]=useState(false)
  const [deleteInfo,setDeleteInfo]=useState<DeleteInfo>()
  const [deleteTextures,setDeleteTextures]=useState(false)
  const [revision,reload]=useState(0)
  const [bindings,setBindings]=useState<Binding[]>([])
  const [maps,setMaps]=useState<ModelTexture[]>([])
  const [mapFocus,setMapFocus]=useState<{owner:string,texture:Asset}>()
  const mapViewer=useRef<Viewer|null>(null)
  const library=data.libraries.find(l=>l.id===libId)??data.libraries[0]
  const project=data.projects.find(p=>p.id===projectId)??data.projects[0]
  const asset=assets.find(a=>a.id===assetId)??assets[0]
  const activeMap=mapFocus&&page==='assets'&&mapFocus.owner===asset?.id?mapFocus.texture:undefined
  useEffect(()=>{
    if(!mapFocus)return
    if(!activeMap){setMapFocus(undefined);return}
    const close=(event:KeyboardEvent)=>{
      if(event.key==='Escape'&&!document.querySelector('dialog[open]'))setMapFocus(undefined)
    }
    window.addEventListener('keydown',close)
    return ()=>window.removeEventListener('keydown',close)
  },[mapFocus,activeMap])
  const chosen=selection.length?selection:(asset?[asset]:[])
  const activeExtractions=useRef(false)
  const waiting=data.extractions.filter(j=>['queued','running','choosing','indexing'].includes(j.state)).length+data.plans.filter(p=>p.state==='pending').length
  const refreshSeq=useRef(0)
  const lock=useRef(false)
  const blocked=!!busy
  const {thumbs:thumbnails,remember}=useThumbnails(assets,asset?.id,page==='assets'&&!blocked&&!form&&!plan&&!palette)
  const refresh=useCallback(async()=>{
    const n=++refreshSeq.current
    const updated=await desktop<Overview>('overview')
    if(n===refreshSeq.current){
      activeExtractions.current=updated.extractions.some(j=>['queued','running','indexing'].includes(j.state))
      setData(updated)
      setLib(id=>updated.libraries.some(l=>l.id===id)?id:updated.libraries[0]?.id??'')
      setProject(id=>updated.projects.some(p=>p.id===id)?id:updated.projects[0]?.id??'')
      setPlan(previous=>previous?(updated.plans.find(p=>p.id===previous.id)??previous):undefined)
    }
  },[])
  useEffect(()=>{
    void refresh().catch(e=>setError(String(e)))
    void desktop<Tool[]>('tools').then(setTools).catch(e=>setError(String(e)))
    const timer=setInterval(()=>{if(!document.hidden)void refresh().catch(e=>setError(String(e)))},5500)
    const open=()=>{
      setPalette(true)
    }
    const shortcut=(e:KeyboardEvent)=>{
      if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'&&!document.querySelector('dialog[open]')){e.preventDefault();setPalette(true)}
    }
    window.addEventListener('keydown',shortcut)
    window.addEventListener('assetforge-open-command',open)
    if((window as Window & {__assetforgeOpenCommand?:boolean}).__assetforgeOpenCommand) open()
    return ()=>{clearInterval(timer);window.removeEventListener('keydown',shortcut);window.removeEventListener('assetforge-open-command',open)}
  },[refresh])
  useEffect(()=>{
    if(!library){setAssets([]);setTotal(0);return}
    let stale=false
    const timer=setTimeout(()=>{
      const args={libraryId:library.id,limit:pageSize,offset,...(query.trim()?{query:query.trim()}:{}),...(filter?{kind:filter}:{})}
      desktop<{total:number,assets:Asset[]}>('search_assets',args).then(r=>{
        if(stale)return
        setAssets(r.assets);setTotal(r.total)
        if(offset && r.total<=offset)setOffset(0)
      }).catch(e=>{if(!stale)setError(String(e))})
    },100)
    return ()=>{stale=true;clearTimeout(timer)}
  },[library?.id,library?.scannedAt,filter,query,offset,revision])
  useEffect(()=>{
    let stale=false
    setBindings([])
    setMaps([])
    if(asset)desktop<{bindings:Binding[],textures:ModelTexture[]}>('get_asset_manifest',{assetId:asset.id})
      .then(r=>{if(!stale){setBindings(r.bindings);setMaps(r.textures)}})
      .catch(e=>{if(!stale)setError(String(e))})
    return ()=>{stale=true}
  },[asset?.id,asset?.textureCount,library?.scannedAt,revision])
  async function work(label:string,fn:()=>Promise<void>){
    if(lock.current)return
    lock.current=true;setBusy(label);setError('');setMessage('')
    try{await fn();await refresh()}catch(e){setError(String(e))}finally{lock.current=false;setBusy('')}
  }
  function switchLibrary(id:string){
    setMapFocus(undefined);setLib(id);setPage('assets');setQuery('');setFilter('');setOffset(0);setAsset('');setAssets([]);setSelection([])
    setError('');setMessage('')
  }
  function scan(add=false,returnToQueue=false){
    const create=add||!library
    return work(create?'选择文件夹并建立索引':'扫描库内变更',async()=>{
      const summary=await desktop<Remote>(create?'add_library':'scan_library',create?{}:{libraryId:library.id})
      if(!summary)return
      if(returnToQueue)setPage('plans')
      else switchLibrary(summary.libraryId)
      reload(x=>x+1)
      setMessage('已索引 '+summary.count.toLocaleString()+' 个资产'+(summary.attachedTextures?' · '+summary.attachedTextures+' 张关联贴图':'')+(summary.skipped?'，跳过 '+summary.skipped+' 个链接':''))
    })
  }
  function viewExtraction(job:Extraction){
    switchLibrary(job.libraryId)
    setQuery(job.result.folder?job.result.folder+'/':'')
    reload(x=>x+1)
  }
  function sendExtraction(action:string,args:Record<string,unknown>){
    void work(action==='set_extraction_target'?'保存默认资产库':'更新提取任务',async()=>{
      await desktop(action,args)
      if(action!=='set_extraction_target')setPage('plans')
    })
  }
  const extraction={send:sendExtraction,add:()=>{void scan(true,true)},view:viewExtraction}
  useEffect(()=>{
    if(!data.executable)return
    let stopped=false
    let timer:number
    const update=async()=>{
      try{
        if(!lock.current&&!document.querySelector('dialog[open]')){
          const event=await desktop<Extraction|null>('sync_extractions')
          if(stopped)return
          if(event||activeExtractions.current)await refresh()
          if(event&&!stopped&&!lock.current&&!document.querySelector('dialog[open]')){
            setMessage('');setError('')
            if(event.result.folder&&event.state==='succeeded'){
              viewExtraction(event)
              const result=event.result
              setMessage((result.reused?'已复用现有批次':'已自动入库')+' · '+(result.visible??result.total)+' 个资产'+(result.attachedTextures?' · '+result.attachedTextures+' 张关联贴图':'')+(result.preservedPackages?' · 含 '+result.preservedPackages+' 个原包':''))
            }else{
              setPage('plans')
              if(event.state==='partial')setMessage('已保留可用文件，查看提取记录中的异常详情。')
            }
          }
        }
      }catch(e){if(!stopped)setError(String(e))}
      finally{if(!stopped)timer=window.setTimeout(update,activeExtractions.current?900:2300)}
    }
    void update()
    return ()=>{stopped=true;clearTimeout(timer)}
  },[data.executable,refresh])
  function connect(update=false){
    return work('连接编辑器并读取资产注册表',async()=>{
      const result=await desktop<{projectId:string,engineVersion:string,total?:number,warning?:string,registryLoading:boolean}|null>(
        update?'refresh_ue':'connect_ue',update?{projectId:project?.id}:{})
      if(!result)return
      setProject(result.projectId)
      setMessage('已连接 UE '+result.engineVersion+' · '+(result.warning??(result.registryLoading?'正在读取资产注册表':'发现 '+result.total+' 个项目对象')))
    })
  }
  function install(){
    void work('准备安装项目插件',async()=>{
      const result=await desktop<{installed:string}|null>('install_bridge')
      if(result)setMessage('已安装到 '+result.installed+'，请打开项目并连接。')
    })
  }
  function openPlan(op:PlanOp,target?:string){
    setError('');setMessage('')
    if(op!=='export'&&(!chosen.length||chosen.some(a=>!canImport(a)))){
      setError('请选择源模型、贴图或 WAV。UE 原包仅用于归档。');setPage('assets');return
    }
    if(!data.projects.some(p=>p.online)){setPage('ue');setMessage('请先打开并连接目标 UE 工程，资产选择会保留。');return}
    setForm({op,target,selection:chosen})
  }
  function ready(result:Plan){
    setForm(undefined);setPlan(result);void refresh().catch(e=>setError(String(e)))
  }
  function submit(action:string){
    if(!plan)return
    if(action==='reveal_output'){void desktop(action,{planId:plan.id}).catch(e=>{setPlan(undefined);setError(String(e))});return}
    void work(action==='execute_plan'?'核对文件并等待 UE 回执':'更新任务状态',async()=>{
      const id=plan.id
      const response=await desktop<Plan>(action,{planId:id})
      setPlan(p=>p?.id===id?response:p)
      if(response.state==='succeeded'||response.state==='partial')reload(x=>x+1)
      if(response.state==='succeeded'&&response.operation==='import'){
        try{await desktop('refresh_ue',{projectId:response.projectId})}catch(e){setMessage('资产已导入，快照刷新失败。'+String(e))}
      }
    })
  }
  function inspect(){
    if(!asset){setError('请先选择资产');return}
    void work('计算 SHA-256 并检查模型依赖',async()=>{
      const r=await desktop<{asset:Asset,dependencies:unknown[]}>('inspect_asset',{assetId:asset.id})
      setAssets(list=>list.map(a=>a.id===r.asset.id?r.asset:a))
      setMessage(r.asset.name+' · 已计算 SHA-256 · '+r.dependencies.length+' 个外部依赖')
    })
  }
  async function openDelete(ids:Asset[]){
    if(!ids.length)return
    setError('');setMessage('')
    try{
      const info=await desktop<DeleteInfo>('delete_candidates',{assetIds:ids.map(a=>a.id)})
      setDeleteTextures(false);setDeleteInfo(info)
    }catch(e){setError(String(e))}
  }
  function confirmDelete(){
    if(!deleteInfo)return
    void work('移动到资产库回收站',async()=>{
      const result=await desktop<{deleted:number,keptTextures:number}>('delete_assets',{assetIds:deleteInfo.assets.map(a=>a.id),deleteTextures})
      setDeleteInfo(undefined);setAsset('');setSelection([]);setMapFocus(undefined);reload(x=>x+1)
      setMessage('已移入资产库回收站 · '+result.deleted+' 个文件'+(result.keptTextures?' · 保留 '+result.keptTextures+' 张共享贴图':''))
    })
  }
  async function run(intent:Intent) {
    if(intent.type==='tool'){
      const tool=tools.find(t=>t.name===intent.name)
      if(!tool)throw Error('只能调用 AI 工具列表中的命令')
      if(tool.desktop){
        await desktop('validate_control',{name:tool.name,args:intent.args})
        if(tool.name==='get_asset_thumbnail'){
          const assetId=String(intent.args.assetId)
          const cache=await desktop<Record<string,string>>('cached_thumbnails',{assetIds:[assetId]})
          return {assetId,cached:!!cache[assetId],imageUrl:cache[assetId]}
        }
        const output=await handleControl(tool.name,intent.args as Args,true)
        if(tool.name==='get_workspace_state'||tool.name==='capture_preview'||output.imageUrl)return output
        return
      }
      const r=await desktop(intent.name,intent.args)
      if(intent.name.startsWith('prepare_')){ready(r as Plan);return}
      return r
    }
    if(intent.type==='search'){setPage('assets');setQuery(intent.query);setFilter('');setOffset(0);setSelection([])}
    if(intent.type==='scan')void scan()
    if(intent.type==='connect')void connect()
    if(intent.type==='history')setPage('plans')
    if(intent.type==='projects')setPage('ue')
    if(intent.type==='inspect')inspect()
    if(intent.type==='plan')openPlan(intent.operation,intent.target)
  }
  function toggle(a:Asset){
    setAsset(a.id)
    if(selection.some(x=>x.id===a.id))setSelection(selection.filter(x=>x.id!==a.id))
    else if(selection.length<32)setSelection([...selection,a])
    else setError('一次最多选择 32 个文件')
  }
  const viewer=useRef<Viewer|null>(null)
  const channel=useControl(!!data.executable,handleControl)
  async function handleControl(name:string,args:Args,local=false):Promise<Record<string,unknown>>{
    const dialog=plan?'plan':form?'form':remove?'remove':palette&&!local?'command':null
    if(name==='get_workspace_state'||name==='open_workspace'){
      return {
        online:true,version:data.version,page,dialog,planId:plan?.id,busy:blocked,
        libraryId:library?.id,projectId:project?.id,assetId:asset?.id,selected:selection.map(a=>a.id),
        query,kind:filter||null,layout:view,offset,total,pending:waiting,extractions:data.extractions.slice(0,5).map(j=>({id:j.id,state:j.state,total:j.result.total})),
        preview:page==='assets'?previewState(activeMap?mapViewer.current:viewer.current):null,
        attachedTextureId:activeMap?.id,
        visible:page==='assets'?matchingAssets(assets,asset?.id):[]
      }
    }
    if(dialog||lock.current)throw Error('桌面正在确认或执行操作，请稍后重试')
    if(name==='show_workspace'){
      if(args.projectId&&!data.projects.some(p=>p.id===args.projectId))throw Error('请选择已连接的 UE 工程')
      flushSync(()=>{
        if(args.projectId)setProject(args.projectId)
        setPage(args.page!)
      })
      return {page:args.page,projectId:args.projectId??project?.id}
    }
    if(name==='request_library_picker'||name==='request_project_picker'){
      if(name==='request_library_picker')void scan(true)
      else void connect()
      return {requested:true,requiresUserSelection:true}
    }
    if(name==='show_plan'){
      const requested=await desktop<Plan>('read_plan',{planId:args.planId})
      if(!local&&document.querySelector('dialog[open]'))throw Error('请先处理当前对话框')
      flushSync(()=>{setPage('plans');setError('');setPlan(requested)})
      return {planId:requested.id,state:requested.state,requiresUserConfirmation:requested.state==='pending'}
    }
    if(name==='browse_assets'){
      const id=args.libraryId??library?.id
      if(!id||!data.libraries.some(l=>l.id===id))throw Error('请先在桌面端登记资产库')
      const query=args.query?.trim()??''
      const start=args.offset??0
      const results=await desktop<{assets:Asset[],total:number}>('search_assets',{libraryId:id,query,limit:pageSize,offset:start,...(args.kind?{kind:args.kind}:{})})
      if(start&&start>=results.total)throw Error('偏移量超出查询结果范围')
      flushSync(()=>{
        switchLibrary(id);setAssets(results.assets);setTotal(results.total);setQuery(query)
        setFilter(args.kind??'');setOffset(start);if(args.layout)setView(args.layout)
      })
      document.querySelector('main')?.scrollTo(0,0)
      return {libraryId:id,offset:start,layout:args.layout??view,total:results.total,assets:matchingAssets(results.assets,results.assets[0]?.id)}
    }
    if(name==='preview_asset'||name==='select_assets'){
      const ids=name==='select_assets'?args.assetIds!:[args.assetId!]
      if(!ids.length){flushSync(()=>setSelection([]));return {selected:[]}}
      const result=await desktop<{assets:Asset[],chosen:Asset[],owner?:Asset,offset:number,total:number}>('locate_assets',{assetIds:ids})
      const first=result.chosen[0]
      if(name==='select_assets'&&result.chosen.some(a=>!canImport(a)))throw Error('批量选择仅适用于源模型、贴图和 WAV')
      const parent=result.owner&&page==='assets'&&asset&&maps.some(m=>m.id===first.id)?asset:result.owner??first
      const same=page==='assets'&&parent.id===asset?.id
      flushSync(()=>{
        if(!same){
          switchLibrary(first.libraryId)
          setAssets(result.assets);setAsset(parent.id);setOffset(result.offset);setTotal(result.total)
        }
        setMapFocus(result.owner?{owner:parent.id,texture:first}:undefined)
        if(name==='select_assets')setSelection(result.chosen)
      })
      document.querySelector('.card.selected')?.scrollIntoView({block:'nearest'})
      if(name==='select_assets')return {assetId:first.id,selected:ids,libraryId:first.libraryId}
      return viewResult(result.owner?mapViewer:viewer,first.id,args)
    }
    if(name==='set_preview_camera'||name==='capture_preview'){
      const target=activeMap??asset
      if(page!=='assets'||!target||args.assetId&&args.assetId!==target.id)throw Error('请先用 preview_asset 打开目标资产')
      return viewResult(activeMap?mapViewer:viewer,target.id,{...args,capture:name==='capture_preview'||args.capture})
    }
    throw Error('不支持该界面命令')
  }

  const previewKey=asset?[asset.id,asset.modifiedAt,asset.size,revision].join('-'):''
  const browser=<>
    <div className="heading">
      <div><h1>{library?.name??'资产浏览'}</h1>
      <p title={library?.path}>{library?library.count.toLocaleString()+' 个资产'+(library.attachedTextures?' · '+library.attachedTextures.toLocaleString()+' 张关联贴图':'')+' · '+size(library.bytes)+' · '+time(library.scannedAt)+' 扫描':'本地资产库'}</p></div>
      {library&&<div className="row"><button onClick={()=>scan()} disabled={blocked}><RefreshCw/>扫描变更</button>
      <button className="icon" title="移出库列表" aria-label="移出库列表" onClick={()=>setRemove(true)} disabled={blocked}><Trash2/></button></div>}
    </div>
    {!library?<EmptyLibrary add={()=>scan(true)} disabled={blocked}/>:<>
      <div className="search"><Search/><input placeholder="搜索文件名、格式、UE 类名或相对路径" value={query}
        onChange={e=>{setQuery(e.target.value);setOffset(0);setSelection([])}}/>
        {query&&<button className="icon" onClick={()=>{setQuery('');setOffset(0)}}><X/></button>}</div>
      <div className="toolbar"><div className="row tabs type-tabs">
        {(['',...Object.keys(typeLabels)] as (AssetKind|'')[]).map(k=><button key={k} className={filter===k?'active':''}
          onClick={()=>{setFilter(k);setOffset(0);setSelection([])}}>{k==='texture'?'独立贴图':k?typeLabels[k]:'全部'}</button>)}
        </div><div className="row tabs"><button className={view==='grid'?'active':''} aria-label="网格" onClick={()=>setView('grid')}><Grid2X2/></button>
        <button className={view==='list'?'active':''} aria-label="列表" onClick={()=>setView('list')}><List/></button></div>
      </div>
      {selection.length>0 && <div className="selection"><strong>已选择 {selection.length} 项</strong><div className="row">
        <button onClick={()=>openPlan('import')}>批量导入</button><button onClick={()=>openPlan('content')}>内容插件</button>
        <button className="danger" onClick={()=>void openDelete(selection)}><Trash2/>删除</button>
        <button aria-label="清空选择" className="icon" onClick={()=>setSelection([])}><X/></button></div></div>}
      <div className={'cards '+view}>
        {assets.map(a=>{
          const Icon=icons[a.kind]??FileBox
          const thumb=thumbnails[a.id]
          const checked=selection.some(x=>x.id===a.id)
          return <div className={'card '+(a.id===asset?.id?'selected ':'')+(checked?'checked':'')} key={a.id} data-asset={a.id}>
            <button className="card-body" title={a.relativePath} onClick={event=>{setMapFocus(undefined);if(event.ctrlKey&&canImport(a))toggle(a);else setAsset(a.id)}}>
              <div className={'thumb '+a.kind}>{thumb?<img src={thumb} alt=""/>:<Icon size={30} strokeWidth={1.35}/>}
                <small>{a.format}</small>{a.textureCount>0&&<span className="map-count" title={a.textureCount+' 张关联贴图'}><Image/>{a.textureCount}</span>}</div>
              <div className="copy"><strong>{a.name}</strong><small>{typeLabels[a.kind]} · {size(a.size)}</small></div>
            </button>
            {canImport(a)&&<button aria-label={'勾选 '+a.name} aria-pressed={checked} className="picker" onClick={()=>toggle(a)}>{checked&&<Check/>}</button>}
          </div>
        })}
      </div>
      {!assets.length&&<p className="hint center">{filter==='texture'&&!query&&library.attachedTextures?'没有独立贴图。模型使用的贴图可在模型详情中查看。':query||filter?'没有匹配项，试试其他关键词或分类。':'库内没有可识别的资产。'}</p>}
      {total>pageSize&&<div className="pagination"><button disabled={!offset} onClick={()=>setOffset(x=>x-pageSize)}><ArrowLeft/>上一页</button>
        <span>{offset+1} – {Math.min(offset+pageSize,total)} / {total}</span>
        <button disabled={offset+pageSize>=total} onClick={()=>setOffset(x=>x+pageSize)}>下一页<ArrowRight/></button></div>}
    </>}
  </>

  const active=pages.find(p=>p.key===page)!
  return <div className={'shell '+(page==='assets'?'':'single')}>
    <TitleBar page={active.label} busy={blocked}
      context={page==='assets'?library?.name:page==='ue'?project?.name:undefined}
      openCommands={()=>setPalette(true)} addLibrary={()=>scan(true)}/>
    <aside className="sidebar">
      <nav aria-label="工作区">
        {pages.map(p=><button key={p.key} className={page===p.key?'active':''} onClick={()=>setPage(p.key)}>
          <p.icon/>{p.label}{p.key==='plans'&&waiting>0&&<samp>{waiting}</samp>}
        </button>)}
      </nav>
      <div className="section-heading"><h4>我的资产库</h4><button className="icon" aria-label="添加资产库" disabled={blocked} onClick={()=>scan(true)}><Plus/></button></div>
      <div className="library-nav">
        {data.libraries.map(l=><button className={page==='assets'&&library?.id===l.id?'active':''} title={l.path} key={l.id} onClick={()=>switchLibrary(l.id)}>
          <Folder/><span>{l.name}</span><small>{l.count.toLocaleString()}</small></button>)}
        {!data.libraries.length&&<p>添加本地文件夹或已同步的云盘目录。请选择具体文件夹。</p>}
      </div>
      <div className="connection">
        <button onClick={()=>setPage('ue')}><span className={'dot '+(project?.online?'online':'')}/>
          <span className="copy"><strong>{project?.name??'连接 Unreal'}</strong><small>{project?'UE '+project.engineVersion+(data.plans.some(p=>p.projectId===project.id&&p.state==='running')?' · 执行中':project.registryLoading?' · 扫描中':project.online?' · 在线':' · 离线'):'尚未连接工程'}</small></span><ChevronRight/>
        </button>
        <small>AssetForge · v{data.version}</small>
      </div>
    </aside>
    <main>
      {(busy||message||error)&&<div role="status" className={'notice '+(error?'error':'')}>
        {busy?<LoaderCircle className="spin"/>:error?<CircleAlert/>:<Check/>}<span>{busy||error||message}</span>
        {!busy&&<button className="icon" onClick={()=>{setError('');setMessage('')}} aria-label="关闭提示"><X/></button>}
      </div>}
      {page==='assets'?browser:page==='ue'?
        <UnrealView extraction={extraction} data={data} project={project} select={setProject} install={install} connect={()=>connect()} refresh={()=>connect(true)} plan={openPlan} disabled={blocked}/>:
        page==='plans'?<Timeline extraction={extraction} data={data} disabled={blocked} select={setPlan}/>:<AgentView channel={channel} profile={data.profile} tools={tools} executable={data.executable} open={()=>setPalette(true)}/>}
    </main>
    {page==='assets'&&<aside className="inspector">
      <h3>预览与详情</h3>
      {asset?<><div className="model-surface">
          <div aria-hidden={!!activeMap} style={activeMap?{visibility:'hidden'}:undefined}>
            <Preview key={previewKey} asset={asset} poster={thumbnails[asset.id]} thumbnail={remember} viewer={viewer}/>
          </div>
          {activeMap&&<div className="map-focus">
            <Preview key={activeMap.id} asset={activeMap} thumbnail={remember} viewer={mapViewer}/>
            <button className="return-model" onClick={()=>setMapFocus(undefined)} title="返回模型预览 · Esc"><ArrowLeft/>返回模型</button>
          </div>}
        </div>
        {activeMap&&<div className="map-info row"><div className="copy">
          <strong title={activeMap.relativePath}>{activeMap.relativePath.split('/').pop()}</strong>
          <small>{activeMap.format} · {size(activeMap.size)} · ID {activeMap.id}</small>
        </div><button className="icon" title="在文件夹中显示贴图" onClick={()=>work('定位贴图',async()=>{await desktop('reveal_asset',{assetId:activeMap.id})})}><FolderOpen/></button></div>}
        <div className="section-heading">
          <h2>{asset.name}</h2>
          <div className="row"><button className="icon" title="在文件夹中显示" onClick={()=>work('定位源文件',async()=>{await desktop('reveal_asset',{assetId:asset.id})})}><FolderOpen/></button>
          <button className="icon danger" title="删除资产" aria-label="删除资产" onClick={()=>void openDelete([asset])}><Trash2/></button></div>
        </div>
        <ModelTextures items={maps} active={activeMap?.id} enabled={!blocked&&!form&&!plan&&!palette}
          select={texture=>{setMapFocus(texture?{owner:asset.id,texture}:undefined);document.querySelector('.inspector')?.scrollTo(0,0)}}/>
        <p className="path">{asset.relativePath}</p>
        <dl><dt>类型</dt><dd>{typeLabels[asset.kind]} · {asset.format}</dd>
          {asset.ueClass&&<><dt>UE 类名</dt><dd title={asset.ueClass}>{asset.ueClass}</dd><dt>源版本</dt><dd>UE {asset.ueVersion}</dd></>}
          <dt>文件大小</dt><dd>{size(asset.size)}</dd>
          <dt>修改时间</dt><dd>{time(asset.modifiedAt/1000)}</dd>
          <dt>资产 ID</dt><dd><code className="asset-id" title="永久资产 ID">{asset.id}</code></dd>
        </dl>
        {asset.uePath&&<p className="path ue-origin" title="UE 源对象">{asset.uePath}</p>}
        {asset.contentHash?<div className="hash"><small>SHA-256</small><code>{asset.contentHash}</code></div>:
          <button className="full" disabled={blocked} onClick={inspect}><Search/>检查哈希与依赖</button>}
        <div className="plan-shortcuts">
          {selection.length>0&&<p className="hint">操作范围为已勾选的 {selection.length} 项</p>}
          {(['import','content'] as PlanOp[]).map(op=><button key={op} className={op==='import'?'primary':''} disabled={blocked||chosen.some(a=>!canImport(a))} onClick={()=>openPlan(op)}>{op==='import'?<Plug/>:<Boxes/>}{actions[op]}</button>)}
          {!canImport(asset)&&<p className="hint">{asset.format==='UASSET'||asset.format==='UMAP'?'原包仅归档。还原材质或蓝图需要兼容的 UE 工程及其依赖。':'该格式仅索引。'}</p>}
        </div>
        <h4>已验证的导入记录</h4>
        {bindings.length===0&&<p className="hint">暂无导入记录</p>}
        {bindings.map((b,i)=><div className="binding" key={i}>
          <strong>{data.projects.find(p=>p.id===b.projectId)?.name??'工程'} · UE {b.engineVersion}</strong>
          <small>{time(b.createdAt)}</small>{b.objectPaths.map(path=><code key={path}>{path}</code>)}
        </div>)}
      </>:<div className="quick-start"><div className="empty-preview"><Box size={36} strokeWidth={1.2}/><p>选中资产后，在此预览</p></div>
        <h4>快速开始</h4>
        <button disabled={blocked} onClick={()=>scan(true)}><FolderPlus/>添加源资产库<ChevronRight/></button>
        <button onClick={()=>setPage('ue')}><Plug/>安装并连接 UE 桥接器<ChevronRight/></button>
        <button onClick={()=>setPage('agent')}><Sparkles/>配置 AI 工具<ChevronRight/></button>
        <p className="hint">可预览 GLB、glTF、FBX、OBJ 和常用图片。大文件按需加载。</p>
      </div>}
    </aside>}
    {palette&&<CommandPalette run={run} close={()=>setPalette(false)}/>}
    {form&&<PlanForm op={form.op} initial={form.target} selection={form.selection} project={project} data={data} close={()=>setForm(undefined)} ready={ready}/>}
    {plan&&<PlanReview plan={plan} data={data} close={()=>setPlan(undefined)} submit={submit} disabled={blocked} error={error}/>}
    {deleteInfo&&<Modal title="删除资产" close={()=>setDeleteInfo(undefined)}>
      <p>选中的文件会移动到该资产库的回收站，源文件不会直接销毁。永久资产 ID 会保留在索引中。</p>
      <div className="delete-list">{deleteInfo.assets.map(item=><div className="item" key={item.id}>
        <strong>{item.name}</strong><small>{item.relativePath} · {typeLabels[item.kind]} · {size(item.size)}</small><code>ID {item.id}</code>
      </div>)}</div>
      {deleteInfo.textures.length>0&&<>
        <h4>模型关联贴图</h4>
        <div className="delete-list">{deleteInfo.textures.map(({asset:item,ownerCount,selectedOwnerCount,removable})=><div className="item" key={item.id}>
          <strong>{item.name}</strong><small>{item.relativePath} · {ownerCount} 个模型使用，当前选择 {selectedOwnerCount} 个</small>
          <code>ID {item.id}</code>{!removable&&<small className="hint">仍有未选中的模型使用，将保留</small>}
        </div>)}</div>
        <label className="row delete-choice"><input type="checkbox" checked={deleteTextures} onChange={e=>setDeleteTextures(e.target.checked)} disabled={!deleteInfo.textures.some(t=>t.removable)}/>
          同时移入可删除的关联贴图{deleteInfo.textures.some(t=>!t.removable)&&<small>共享贴图会自动保留</small>}</label>
      </>}
      <p className="hint">回收站位于库根目录的 .assetforge/trash。删除后可从那里恢复文件，再扫描资产库。</p>
      <footer><button onClick={()=>setDeleteInfo(undefined)}>取消</button><button className="danger" onClick={confirmDelete}>确认移入回收站</button></footer>
    </Modal>}
    {remove&&library&&<Modal title="移出资产库" close={()=>setRemove(false)}>
      <p>从列表移出「{library.name}」并清除它的本地索引。文件夹里的源文件会保留。</p>
      <code>{library.path}</code>
      <footer><button onClick={()=>setRemove(false)}>取消</button>
        <button className="danger" onClick={()=>{setRemove(false);void work('移出资产库',async()=>{
          await desktop('forget_library',{libraryId:library.id})
          switchLibrary('')
        })}}>确认移出</button></footer>
    </Modal>}
  </div>
}
