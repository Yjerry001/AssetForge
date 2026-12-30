import { useState } from 'react'
import { Archive, ArrowRight, FolderPlus, RotateCcw } from 'lucide-react'
import { time, typeLabels } from '../lib/bridge'
import type { AssetKind, Extraction, Overview, Project } from '../lib/types'

type Command = (action:string, args:Record<string, unknown>) => void
type Settings = {data:Overview, disabled:boolean, send:Command, add:()=>void}
type ListProps = Settings & {view:(job:Extraction)=>void, projectId?:string}

const labels = {choosing:'选择目标库', queued:'排队中',running:'提取中',indexing:'正在入库',succeeded:'已入库',partial:'部分完成',failed:'失败',cancelled:'已取消'}

export function ExtractionPanel({data, project, folders, disabled, send, add}: Settings & {project:Project,folders:string[]}) {
  const [folder,setFolder] = useState('')
  const [mode,setMode] = useState('static_mesh')
  const target = data.libraries.find(l=>l.id===project.targetLibraryId)
  const enabled=!!(project.online && project.batchExtraction && target && !disabled)
  return <section className="guide extraction-settings">
    <div className="row"><h3>提取到资产库</h3>
      <span>UE 右键默认目标</span>
      {data.libraries.length?<select disabled={disabled} value={target?.id??''} aria-label="默认提取目标库" title={target?.path}
        onChange={e=>send('set_extraction_target',{projectId:project.id,libraryId:e.target.value})}>
        <option value="" disabled>选择资产库</option>
        {data.libraries.map(l=><option value={l.id} key={l.id}>{l.name} · {l.path}</option>)}
      </select>:<button onClick={add} disabled={disabled}><FolderPlus/>添加资产库</button>}
    </div>
    <p>{!project.online?'请用对应版本的 UE 打开工程，提取期间保持编辑器运行。':
      !project.batchExtraction?'当前桥接器尚不支持批量提取。请更新工程插件并重新启动 UE。':
      '在 UE 内容浏览器右键选中的资产或文件夹，点「提取到 AssetForge 资产库」。也可以在这里选择工程目录。'}</p>
    <form className="row extract-form" onSubmit={e=>{e.preventDefault();if(enabled&&folder.trim())send('extract_ue',{projectId:project.id,libraryId:target?.id,sourcePaths:[folder.trim()],mode})}}>
      <input aria-label="UE 文件夹" list="ue-folders" value={folder} placeholder="选择或输入 /Game 文件夹" onChange={e=>setFolder(e.target.value)} disabled={!enabled}/>
      <datalist id="ue-folders">{folders.map(f=><option key={f} value={f}/>)}</datalist>
      <select value={mode} onChange={e=>setMode(e.target.value)} disabled={!enabled} aria-label="提取范围">
        <option value="static_mesh">静态网格体和关联贴图</option><option value="all">全部类型</option>
      </select>
      <button className="primary" disabled={!enabled||!folder.trim()}>提取文件夹<ArrowRight/></button>
    </form>
    <p className="hint">按子目录递归提取。模型转 FBX，贴图转 TGA，声波转 WAV。材质、蓝图等保留已保存的 UE 原包，依赖仍需原工程。</p>
  </section>
}

export function ExtractionList({data,projectId,disabled,send,view,add}:ListProps) {
  const jobs=data.extractions.filter(j=>!projectId||j.projectId===projectId)
  if(!jobs.length)return null
  return <section className="extraction-log"><div className="section-heading"><h3>UE 提取记录</h3><small>{projectId?'最近 3 条':'最近 '+jobs.length+' 条'}</small></div>
    <div className="entries">{jobs.slice(0,projectId?3:40).map(j=>{
      const lib = data.libraries.find(l=>l.id===j.libraryId)
      const project = data.projects.find(p=>p.id===j.projectId)
      const r=j.result
      const amounts={...r.counts}
      if(amounts.texture)amounts.texture=Math.max(0,amounts.texture-(r.attachedTextures??0))
      const counts=(Object.keys(typeLabels) as AssetKind[]).filter(k=>amounts[k]).map(k=>(k==='texture'?'独立贴图':typeLabels[k])+' '+amounts[k])
      if(r.attachedTextures)counts.push('关联贴图 '+r.attachedTextures)
      const active=['queued','running','choosing'].includes(j.state)
      const change=(action:string,libraryId?:string)=>send('manage_extraction',{id:j.id,action,libraryId})
      return <article className="entry extract-row" key={j.id}>
        <Archive/><div className="copy">
          <strong title={j.source}>{j.source??'连接 UE 工程'}{j.count>1?' 等 '+j.count+' 项':''}</strong>
          <small>{time(j.createdAt)} · {project?.name??'UE'} {j.mode==='static_mesh'?'· 静态网格和贴图':''}{lib?' → '+lib.name:''}</small>
          {r.folder&&<small>{r.reused?'已复用相同批次 · ':''}转换 {r.directExports} 项 · 保留原包 {r.preservedPackages} 项{r.failed?' · 失败 '+r.failed+' 项':''}</small>}
          {!!counts.length&&<small title={counts.join(' · ')}>{counts.join(' · ')}</small>}
          {j.state==='running'&&<small>{r.total?[(r.done??0)+' / '+r.total, r.current].join(' · '):'等候编辑器处理，请保持 UE 打开并退出播放模式'}</small>}
          {r.error&&<p className="error">{r.error}</p>}
          {!!r.issues?.length&&<details><summary>查看异常</summary>{r.issues.map((issue,i)=><p key={i}>{issue}</p>)}</details>}
        </div>
        <span className={'pill '+j.state}>{labels[j.state]}</span>
        {j.state==='choosing'&&(data.libraries.length?<select aria-label="选择并记住目标库" value="" onChange={e=>change('choose',e.target.value)} disabled={disabled}>
          <option disabled value="">选择后开始</option>{data.libraries.map(l=><option value={l.id} key={l.id}>{l.name} · {l.path}</option>)}</select>:
          <button disabled={disabled} onClick={add}><FolderPlus/>添加资产库</button>)}
        {active&&<button disabled={disabled} onClick={()=>change('cancel')}>取消</button>}
        {['failed','cancelled','partial'].includes(j.state)&&project&&<button onClick={()=>change('retry')} disabled={disabled||!project.online}><RotateCcw/>重试</button>}
        {r.folder&&lib&&<button disabled={disabled} onClick={()=>view(j)}>查看本批<ArrowRight/></button>}
      </article>
    })}</div>
  </section>
}

export type ExtractionControls=Omit<ListProps,'data'|'disabled'|'projectId'>
