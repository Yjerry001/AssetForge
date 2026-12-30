import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { listen } from '@tauri-apps/api/event'
import { desktop } from './bridge'
import type { Angle, Viewer } from '../components/Preview'
import type { Asset, AssetKind } from './types'

export type Page='assets'|'plans'|'agent'|'ue'
export type Args={
  page?:Page
  projectId?:string
  libraryId?:string
  offset?:number
  query?:string
  kind?:AssetKind
  layout?:'grid'|'list'
  assetIds?:string[]
  assetId?:string
  planId?:string
  angle?:Angle
  zoom?:number
  capture?:boolean
}
type Request={id:string,name:string,args:Args}
type Handler=(name:string,args:Args)=>Promise<Record<string,unknown>>

export function previewState(viewer:Viewer|null){
  if(!viewer)return null
  const {assetId,status,detail,angle,zoom,triangles,textures}=viewer
  return {assetId,status,detail,angle,zoom,triangles,textures}
}
export async function viewResult(local:{current:Viewer|null},assetId:string,args:Args){
  const start=Date.now()
  while(Date.now()-start<6500&&(!local.current||local.current.assetId!==assetId||local.current.status==='loading')){
    await new Promise(resolve=>setTimeout(resolve,35))
  }
  const viewer=local.current
  if(!viewer||viewer.assetId!==assetId)throw Error('预览已切换，请重新查询当前选择')
  if(viewer.status==='ready'&&(args.angle||args.zoom!==undefined)){
    if(!viewer.camera)throw Error('视角切换只适用于三维模型')
    viewer.camera(args.angle??'iso',args.zoom??1)
  }
  const result:Record<string,unknown>={assetId,preview:previewState(viewer)}
  if(args.capture&&viewer.status==='ready'&&viewer.capture)result.imageUrl=viewer.capture()
  return result
}

export function matchingAssets(rows:Asset[],current?:string){
  return rows.map(a=>({id:a.id,name:a.name,format:a.format,kind:a.kind,textureCount:a.textureCount,ueClass:a.ueClass,active:a.id===current}))
}

// Bind exactly once per window. The handler ref always sees committed React state,
// including changes originating from the keyboard, mouse or another MCP client.
export function useControl(enabled:boolean,handle:Handler){
  const handler=useRef(handle)
  const [channel,set]=useState<'starting'|'ready'|'offline'>('starting')
  useLayoutEffect(()=>{handler.current=handle})
  useEffect(()=>{
    if(!enabled)return
    let closed=false, running=false
    let stop:(()=>void)|undefined
    void listen<Request>('workspace-command',async({payload:{id,name,args}})=>{
      if(closed)return
      const read=name==='get_workspace_state'||name==='open_workspace'
      if(running&&!read){
        await desktop('control_reply',{id,error:'桌面正在处理另一个命令，请稍后重试'})
        return
      }
      if(!read)running=true
      let reply:{id:string,result?:Record<string,unknown>,error?:string}
      try{
        reply={id,result:await handler.current(name,args)}
      }catch(error){
        reply={id,error:String(error)}
      }finally{if(!read)running=false}
      // A client may send its next command as soon as the native pipe is written.
      // Release the JS handler before publishing the reply to that pipe.
      await desktop('control_reply',reply).catch(()=>{})
    }).then(async unlisten=>{
      if(closed){unlisten();return}
      stop=unlisten
      await desktop('control_ready')
      if(!closed)set('ready')
    }).catch(()=>{if(!closed)set('offline')})
    return ()=>{closed=true;stop?.()}
  },[enabled])
  return channel
}
