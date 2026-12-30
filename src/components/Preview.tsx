import { convertFileSrc } from '@tauri-apps/api/core'
import { useEffect, useRef, useState } from 'react'
import { Box, LoaderCircle, RotateCcw } from 'lucide-react'
import { desktop, size } from '../lib/bridge'
import type { Asset, PreviewFiles } from '../lib/types'
import type * as Three from 'three'

const textures = ['PNG', 'JPG', 'JPEG', 'TGA', 'WEBP', 'BMP']
const models = ['GLB', 'GLTF', 'FBX', 'OBJ']

const directions = {
  iso:[1,0.65,1.35], front:[0,0,1], back:[0,0,-1], left:[-1,0,0], right:[1,0,0],
  top:[0,1,0.0001], bottom:[0,-1,0.0001]
} as const
export type Angle=keyof typeof directions
export type Viewer={
  assetId:string
  status:'loading'|'ready'|'manual'|'unsupported'|'error'
  detail?:string
  triangles?:number
  textures?:number
  angle?:Angle|'custom'
  zoom?:number
  camera?:(angle:Angle,zoom:number)=>void
  capture?:()=>string
}

function release(model: Three.Object3D) {
  const seen = new Set<object>()
  model.traverse(node => {
    const mesh = node as Three.Mesh
    if (mesh.geometry && !seen.has(mesh.geometry)) {
      mesh.geometry.dispose()
      seen.add(mesh.geometry)
    }
    if (!mesh.material) return
    for (const material of Array.isArray(mesh.material) ? mesh.material : [mesh.material]) {
      if (seen.has(material)) continue
      seen.add(material)
      for (const value of Object.values(material)) {
        if (!(value as Three.Texture)?.isTexture || seen.has(value)) continue
        seen.add(value)
        const map = value as Three.Texture
        if (map.image instanceof ImageBitmap) map.image.close()
        map.dispose()
      }
      material.dispose()
    }
    if ((mesh as Three.SkinnedMesh).isSkinnedMesh) (mesh as Three.SkinnedMesh).skeleton?.dispose()
  })
}

// FBX cannot describe an arbitrary UE graph. Only preview maps that the
// exporting material slot actually references; never match across the library.
async function applyUnrealMaps(THREE:typeof Three, model:Three.Object3D,files:PreviewFiles,
  fetchSource:(path:string)=>Promise<ArrayBuffer>,signal:AbortSignal) {
  if(!files.slots?.length)return
  const slots=files.slots
  const {TGALoader}=await import('three/addons/loaders/TGALoader.js')
  const cache=new Map<string,Three.DataTexture>()
  let errors=0
  async function map(path:string|undefined,srgb=false) {
    if(!path||!Object.prototype.hasOwnProperty.call(files.dependencies,path))return null
    const key=path+':'+srgb
    const previous=cache.get(key)
    if(previous)return previous
    signal.throwIfAborted()
    try{
      const bytes=await fetchSource(files.dependencies[path])
      signal.throwIfAborted()
      const header=new DataView(bytes)
      const w=header.getUint16(12,true),h=header.getUint16(14,true)
      if(!w||!h||w*h>64*1024*1024)throw Error('TGA 尺寸超过解码上限')
      const decoded=new TGALoader().parse(bytes) as {data:Uint8Array,width:number,height:number}
      const tex=new THREE.DataTexture(decoded.data,decoded.width,decoded.height)
      tex.flipY=true
      tex.wrapS=tex.wrapT=THREE.RepeatWrapping
      tex.magFilter=THREE.LinearFilter
      tex.minFilter=THREE.LinearMipmapLinearFilter
      tex.generateMipmaps=true
      tex.colorSpace=srgb?THREE.SRGBColorSpace:THREE.NoColorSpace
      tex.needsUpdate=true
      cache.set(key,tex)
      return tex
    }catch(e){
      if(signal.aborted)throw e
      errors++
      return null
    }
  }
  const meshes:Three.Mesh[]=[]
  model.traverse(node=>{if((node as Three.Mesh).isMesh)meshes.push(node as Three.Mesh)})
  const clean=(s:string)=>s.replace(/[^a-z0-9]/ig,'').toLowerCase()
  for(const mesh of meshes){
    const materials=Array.isArray(mesh.material)?mesh.material:[mesh.material]
    for(const [i,mat] of materials.entries()){
      if(!mat)continue
      const slot=slots.find(s=>mat.name&&(clean(s.material)===clean(mat.name)||clean(s.slot)===clean(mat.name)))
        ??slots.find(s=>s.index===i)
      if(!slot)continue
      if(!slot.textures.length){
        if(slot.translucent){mat.transparent=true;mat.opacity=0.32;mat.depthWrite=false}
        continue
      }
      const find=(paths:string[],pattern:RegExp)=>paths.find(p=>pattern.test(p.split('/').pop()??''))
      const channel=(chain:string[],rule:RegExp)=>find(chain,rule)??find(slot!.textures,rule)??(chain.length===1?chain[0]:undefined)
      const color=await map(channel(slot.baseColor,/(?:^|[_-])(?:base[_-]?colou?r|albedo|diffuse|color|d|bc)(?:[_.-]|$)/i),true)
      const normal=await map(channel(slot.normal,/(?:^|[_-])(?:normal|nor|nrm|n)(?:[_.-]|$)/i))
      const orm=find(slot.textures,/(?:^|[_-])orm(?:[_.-]|$)/i)
      const roughness=await map(channel(slot.roughness??[],/(?:^|[_-])(?:roughness|rough|orm)(?:[_.-]|$)/i)??orm)
      const metalness=await map(channel(slot.metallic??[],/(?:^|[_-])(?:metalness|metallic|orm)(?:[_.-]|$)/i)??orm)
      const occlusion=await map(channel(slot.occlusion??[],/(?:^|[_-])(?:ambientocclusion|ao|orm)(?:[_.-]|$)/i)??orm)
      signal.throwIfAborted()
      if(!color&&!normal&&!roughness&&!metalness&&!occlusion)continue
      const standard=new THREE.MeshStandardMaterial({
        name:mat.name,map:color,normalMap:normal,metalnessMap:metalness,roughnessMap:roughness,aoMap:occlusion,
        color:color?0xffffff:0xbfc3c9,normalScale:new THREE.Vector2(1,-1),
        metalness:metalness?1:0.05,roughness:roughness?1:0.62,side:slot.twoSided?THREE.DoubleSide:mat.side,
        transparent:slot.translucent||mat.transparent,opacity:slot.translucent?0.32:mat.opacity,
        depthWrite:!slot.translucent
      })
      if(Array.isArray(mesh.material))mesh.material[i]=standard
      else mesh.material=standard
      mat.dispose()
    }
  }
  return errors
}

async function renderModel(host: HTMLDivElement, asset: Asset, files: PreviewFiles, signal: AbortSignal,
  info: (label: string) => void, thumbnail: (url: string) => void, viewer?:Viewer) {
  const THREE = await import('three')
  const { OrbitControls } = await import('three/addons/controls/OrbitControls.js')
  const fetchSource = async (path: string) => {
    const result = await fetch(convertFileSrc(path), { signal })
    if (!result.ok) throw Error('无法读取预览文件 · ' + result.status)
    return result.arrayBuffer()
  }
  signal.throwIfAborted()
  const manager = new THREE.LoadingManager()
  let loadError = ''
  let waiting = false
  manager.onStart = () => {waiting=true}
  manager.onLoad = () => {waiting=false}
  signal.addEventListener('abort',()=>manager.abort(),{once:true})
  manager.onError = () => { loadError = '部分贴图加载失败' }
  // A Tauri asset URL contains an encoded absolute path. Resolve sidecars against the
  // library-relative model name, then convert only explicitly approved dependencies.
  const base = new URL(asset.relativePath.split('/').map(encodeURIComponent).join('/'), 'https://library.invalid/')
  manager.setURLModifier(raw => {
    if (/^(?:data|blob):/i.test(raw)) return raw
    const uri = raw.replace(/\\/g, '/')
    const resolved = new URL(uri, base)
    const relative = decodeURIComponent(resolved.pathname.slice(1))
    let path = resolved.origin === base.origin ? files.dependencies[relative] : undefined
    if (!path && resolved.origin === base.origin) {
      path=Object.entries(files.dependencies).find(([p])=>p.toLowerCase()===relative.toLowerCase())?.[1]
    }
    if (!path && asset.format === 'FBX') {
      path = Object.entries(files.dependencies).find(([p])=>p.split('/').pop()?.toLowerCase() === relative.split('/').pop()?.toLowerCase())?.[1]
    }
    if (typeof path !== 'string') throw Error('材质包含未授权的外部引用')
    return convertFileSrc(path)
  })
  if(asset.format==='FBX'&&files.slots?.length){
    // UE stores the author's original workstation paths in FBX, even when
    // the exported TGAs live elsewhere. Resolve UE maps explicitly below.
    const embedded=new THREE.TextureLoader(manager)
    embedded.load=()=>new THREE.Texture<HTMLImageElement>()
    manager.addHandler(/^\./,embedded)
  }else if (Object.keys(files.dependencies).some(x=>/\.tga$/i.test(x))) {
    const { TGALoader } = await import('three/addons/loaders/TGALoader.js')
    manager.addHandler(/\.tga$/i,new TGALoader(manager))
  }
  const data = await fetchSource(files.path)
  signal.throwIfAborted()
  let model: Three.Object3D
  if (asset.format==='FBX') {
    const { FBXLoader } = await import('three/addons/loaders/FBXLoader.js')
    signal.throwIfAborted()
    model = new FBXLoader(manager).parse(data, '')
    if(files.slots?.length)model.traverse(node=>{
      if(/^(?:UCX|UBX|USP|UCP)_/i.test(node.name)||/_LOD[1-9]\d*$/i.test(node.name))node.visible=false
    })
  } else if (asset.format==='OBJ') {
    const { OBJLoader } = await import('three/addons/loaders/OBJLoader.js')
    const loader = new OBJLoader(manager)
    const mtl = Object.entries(files.dependencies).find(([p])=>/\.mtl$/i.test(p))
    if (mtl) {
      const { MTLLoader } = await import('three/addons/loaders/MTLLoader.js')
      const text = new TextDecoder().decode(await fetchSource(mtl[1]))
      const path = '/' + mtl[0].slice(0,mtl[0].lastIndexOf('/')+1)
      loader.setMaterials(new MTLLoader(manager).parse(text,path))
    }
    signal.throwIfAborted()
    model = loader.parse(new TextDecoder().decode(data))
  } else {
    const { GLTFLoader } = await import('three/addons/loaders/GLTFLoader.js')
    const { MeshoptDecoder } = await import('three/addons/libs/meshopt_decoder.module.js')
    signal.throwIfAborted()
    model = (await new GLTFLoader(manager).setMeshoptDecoder(MeshoptDecoder).parseAsync(data,'')).scene
  }
  if (signal.aborted) {release(model); return}
  signal.addEventListener('abort',()=>release(model),{once:true})
  if(asset.format==='FBX'&&files.slots?.length){
    if(await applyUnrealMaps(THREE,model,files,fetchSource,signal))loadError='部分 UE 贴图解码失败'
    signal.throwIfAborted()
  }
  const bounds = new THREE.Box3().setFromObject(model)
  const radius = bounds.getBoundingSphere(new THREE.Sphere()).radius
  if (bounds.isEmpty() || !Number.isFinite(radius) || radius<=0) throw Error('未找到可显示的几何体')
  const group = new THREE.Group()
  group.add(model)
  group.position.copy(bounds.getCenter(new THREE.Vector3())).multiplyScalar(-1/radius)
  group.scale.setScalar(1/radius)
  const scene = new THREE.Scene()
  scene.add(group, new THREE.HemisphereLight(0xfff9f2,0x95a4be,1.9))
  const key = new THREE.DirectionalLight(0xfff2df,2.55)
  key.position.set(3,5,4)
  const rim = new THREE.DirectionalLight(0xa3c9ff,2.1)
  rim.position.set(-3,2,-4)
  scene.add(key,rim)
  const camera = new THREE.PerspectiveCamera(40,1,0.01,80)
  const renderer = new THREE.WebGLRenderer({alpha:true,antialias:true,powerPreference:'low-power'})
  renderer.setPixelRatio(Math.min(devicePixelRatio,1.5))
  renderer.toneMapping=THREE.ACESFilmicToneMapping
  host.appendChild(renderer.domElement)
  const controls = new OrbitControls(camera,renderer.domElement)
  controls.minDistance=0.4
  controls.maxDistance=10
  controls.enableDamping=false
  let frame=0
  let first=true
  let limited=false
  let textureCount=0
  const resized=new Map<object,HTMLCanvasElement>()
  function draw(){
    if(signal.aborted || frame) return
    frame=requestAnimationFrame(()=>{
      frame=0
      if(signal.aborted)return
      try {
        const used=new Set<Three.Texture>()
        if(first)model.traverseVisible(node=>{
          const mesh=node as Three.Mesh
          if(!mesh.material)return
          for(const mat of Array.isArray(mesh.material)?mesh.material:[mesh.material]){
            for(const value of Object.values(mat)){
              const map=value as Three.Texture
              if(!map?.isTexture || !map.image)continue
              used.add(map)
              const im=map.image as HTMLImageElement|ImageBitmap|HTMLCanvasElement
              const max=Math.max(im.width,im.height)
              if(max<=2048 || !Number.isFinite(max) || !(im instanceof HTMLImageElement || im instanceof ImageBitmap || im instanceof HTMLCanvasElement))continue
              const previous=resized.get(im)
              if(previous){map.image=previous;map.needsUpdate=true;continue}
              const canvas=document.createElement('canvas')
              canvas.width=Math.max(1,Math.round(im.width*2048/max))
              canvas.height=Math.max(1,Math.round(im.height*2048/max))
              const ctx=canvas.getContext('2d')
              if(!ctx)continue
              ctx.drawImage(im,0,0,canvas.width,canvas.height)
              resized.set(im,canvas)
              map.image=canvas
              map.needsUpdate=true
              limited=true
            }
          }
        })
        if(first)textureCount=used.size
        renderer.render(scene,camera)
        const triangles=renderer.info.render.triangles
        const label=triangles.toLocaleString()+' 三角面'+
          (files.proxies?' · 1K 预览贴图':limited?' · 贴图 ≤ 2K':'')+
          (files.slots?.length&&textureCount?' · 近似材质':'')+(loadError?' · '+loadError:'')
        info(label)
        if(viewer&&!waiting)Object.assign(viewer,{status:'ready',triangles,textures:textureCount,detail:label})
        if(first){
          first=false
          if(!waiting)thumbnail(snapshot(renderer.domElement))
        }
      }catch(e){
        const label='绘制失败 · '+String(e)
        if(viewer)Object.assign(viewer,{status:'error',detail:label})
        info(label)
      }
    })
  }
  function resize(){
    const w=Math.max(1,host.clientWidth),h=Math.max(1,host.clientHeight)
    camera.aspect=w/h
    camera.updateProjectionMatrix()
    renderer.setSize(w,h,false)
    draw()
  }
  function changeView(view:Angle,zoom:number){
    if(!Object.hasOwnProperty.call(directions,view)||!Number.isFinite(zoom)||zoom<0.5||zoom>4)throw Error('预览视角或缩放无效')
    const angle=Math.atan(Math.tan(Math.PI/9)*Math.min(1,camera.aspect))
    const [x,y,z]=directions[view]
    camera.position.set(x,y,z).setLength(1.12/Math.sin(angle))
    camera.zoom=zoom
    camera.updateProjectionMatrix()
    controls.target.set(0,0,0)
    controls.update()
    if(viewer)Object.assign(viewer,{angle:view,zoom})
    draw()
  }
  function reset(){changeView('iso',1)}
  if(viewer){
    viewer.camera=changeView
    viewer.capture=()=>{
      signal.throwIfAborted()
      renderer.render(scene,camera)
      return scaled(renderer.domElement,420).toDataURL('image/png')
    }
    controls.addEventListener('start',()=>{viewer.angle='custom';viewer.zoom=undefined})
  }
  const observer=new ResizeObserver(resize)
  observer.observe(host)
  controls.addEventListener('change',draw)
  host.addEventListener('reset-camera',reset)
  manager.onLoad=()=>{waiting=false;first=true;draw()}
  signal.addEventListener('abort',()=>{
    cancelAnimationFrame(frame)
    observer.disconnect()
    for(const original of resized.keys())if(original instanceof ImageBitmap)original.close()
    resized.clear()
    controls.dispose()
    renderer.dispose()
    renderer.forceContextLoss()
    renderer.domElement.remove()
    host.removeEventListener('reset-camera',reset)
  },{once:true})
  resize()
  reset()
}


type Surface=HTMLCanvasElement|ImageBitmap
function scaled(source:Surface,max:number) {
  const canvas=document.createElement('canvas')
  const factor=Math.min(1,max/Math.max(source.width,source.height))
  canvas.width=Math.max(1,Math.round(source.width*factor))
  canvas.height=Math.max(1,Math.round(source.height*factor))
  const ctx=canvas.getContext('2d')
  if(!ctx)throw Error('无法创建图像预览')
  ctx.imageSmoothingQuality='high'
  ctx.drawImage(source,0,0,canvas.width,canvas.height)
  return canvas
}
function snapshot(source:Surface){
  return scaled(source,240).toDataURL('image/webp',0.76)
}

async function loadImage(asset:Asset,files:PreviewFiles,signal:AbortSignal){
  const response=await fetch(convertFileSrc(files.path),{signal})
  if(!response.ok)throw Error('无法读取图片 · '+response.status)
  if(asset.format==='TGA'){
    const { TGALoader }=await import('three/addons/loaders/TGALoader.js')
    signal.throwIfAborted()
    if(!files.pixels||files.pixels>64*1024*1024)throw Error('TGA 尺寸无效或超过解码上限')
    const {data,width,height}=new TGALoader().parse(await response.arrayBuffer()) as {data:Uint8Array,width:number,height:number}
    return createImageBitmap(new ImageData(new Uint8ClampedArray(data),width,height))
  }
  return createImageBitmap(await response.blob())
}

type Save=(id:string,url:string)=>void
function storeImage(asset:Asset,files:PreviewFiles,url:string,remember:Save){
  if(!url.startsWith('data:image/webp;base64,'))return
  remember(asset.id,url)
  void desktop('save_thumbnail',{assetId:asset.id,key:files.key,sidecars:files.sidecars,url}).catch(()=>{})
}

// One small, visible asset at a time. A card never owns a persistent WebGL renderer.
async function makeCard(asset:Asset,outer:AbortSignal,remember:Save){
  const ctrl=new AbortController()
  const abort=()=>ctrl.abort()
  outer.addEventListener('abort',abort,{once:true})
  const signal=ctrl.signal
  const timer=setTimeout(abort,10000)
  const host=document.createElement('div')
  host.className='thumb-stage'
  try {
    const files=await desktop<PreviewFiles>('preview',{assetId:asset.id,thumbnail:true})
    if(signal.aborted||files.manualRequired)return
    if(textures.includes(asset.format)) {
      const im=await loadImage(asset,files,signal)
      try{if(!signal.aborted)storeImage(asset,files,snapshot(im),remember)}finally{im.close()}
    }else{
      document.body.appendChild(host)
      const url=await new Promise<string>((resolve,reject)=>{
        signal.addEventListener('abort',()=>reject(signal.reason),{once:true})
        void renderModel(host,asset,files,signal,label=>{
          if(label.startsWith('绘制失败'))reject(Error(label))
        },resolve).catch(reject)
      })
      if(!signal.aborted)storeImage(asset,files,url,remember)
    }
  }finally{
    clearTimeout(timer)
    outer.removeEventListener('abort',abort)
    abort()
    host.remove()
  }
}

export function useThumbnails(assets:Asset[],active?:string,enabled=true,scope='.card[data-asset]'){
  const [thumbs,setThumbs]=useState<Record<string,string>>({})
  const urls=useRef<Record<string,string>>({})
  function remember(id:string,url:string){
    const cache=urls.current
    if(cache[id]===url)return
    urls.current={...Object.fromEntries(Object.entries(cache).slice(-119)),[id]:url}
    setThumbs(urls.current)
  }
  useEffect(()=>{
    urls.current={}
    setThumbs({})
    if(!assets.length)return
    let cancelled=false
    const load=async()=>{
      for(let start=0;start<assets.length;start+=60){
        const assetIds=assets.slice(start,start+60).map(a=>a.id)
        const result=await desktop<Record<string,string>>('cached_thumbnails',{assetIds})
        if(cancelled)return
        urls.current={...result,...urls.current}
        setThumbs(urls.current)
      }
    }
    void load().catch(()=>{})
    return ()=>{cancelled=true}
  },[assets])
  useEffect(()=>{
    if(!enabled||!assets.length)return
    const page=new AbortController()
    const visible=new Set<string>()
    const attempted=new Set<string>()
    let timer:ReturnType<typeof setTimeout>|undefined
    let running=false
    const schedule=(delay:number)=>{
      if(running||timer!=null||page.signal.aborted||document.hidden)return
      timer=setTimeout(next,delay)
    }
    const next=async()=>{
      timer=undefined
      if(document.hidden||page.signal.aborted)return
      const asset=assets.find(a=>visible.has(a.id)&&a.id!==active&&!urls.current[a.id]&&!attempted.has(a.id)&&
        (a.size<4*1024*1024||(a.format==='TGA'&&a.ueClass))&&(models.includes(a.format)||textures.includes(a.format)))
      if(!asset)return
      attempted.add(asset.id)
      running=true
      try{
        await makeCard(asset,page.signal,remember)
      }catch{
        // The interactive preview reports any error. The browser keeps the format icon.
      }finally{
        running=false
        schedule(240)
      }
    }
    const observer=new IntersectionObserver(rows=>{
      for(const row of rows){
        const id=(row.target as HTMLElement).dataset.asset
        if(id)row.isIntersecting?visible.add(id):visible.delete(id)
      }
      schedule(600)
    })
    document.querySelectorAll(scope).forEach(el=>observer.observe(el))
    const resume=()=>schedule(550)
    document.addEventListener('visibilitychange',resume)
    return ()=>{
      page.abort()
      clearTimeout(timer)
      observer.disconnect()
      document.removeEventListener('visibilitychange',resume)
    }
  },[assets,active,enabled,scope])
  return {thumbs,remember}
}

export default function Preview({asset,thumbnail,poster,viewer}:{asset:Asset,thumbnail:Save,poster?:string,viewer:{current:Viewer|null}}){
  const host=useRef<HTMLDivElement>(null)
  const [manual,setManual]=useState(false)
  const [warning,setWarning]=useState('')
  const [info,setInfo]=useState('')
  const [error,setError]=useState('')
  const model=models.includes(asset.format)
  const audio=['WAV','MP3','FLAC','OGG'].includes(asset.format)
  const supported=model||audio||textures.includes(asset.format)
  const save=useRef(thumbnail)
  save.current=thumbnail
  const current=useRef(asset)
  current.current=asset
  useEffect(()=>{
    const node=host.current
    if(!node)return
    const asset=current.current
    const status:Viewer={assetId:asset.id,status:supported?'loading':'unsupported'}
    viewer.current=status
    if(!supported)return ()=>{if(viewer.current===status)viewer.current=null}
    const ctrl=new AbortController()
    const signal=ctrl.signal
    const timer=setTimeout(async()=>{
      try{
        const files=await desktop<PreviewFiles>('preview',{assetId:asset.id,manual})
        if(signal.aborted)return
        if(files.manualRequired){
          const detail=[size(files.bytes),files.triangles?files.triangles.toLocaleString()+' 三角面':'',
            files.edge?'最大贴图边长 '+files.edge+' px':''].filter(Boolean).join(' · ')
          Object.assign(status,{status:'manual',detail})
          setWarning(detail)
          return
        }
        const capture=(url:string)=>{if(!signal.aborted)storeImage(asset,files,url,save.current)}
        if(audio){
          const player=document.createElement('audio')
          player.controls=true
          player.preload='metadata'
          player.addEventListener('loadedmetadata',()=>{
            if(signal.aborted)return
            const detail=asset.format+' · '+player.duration.toFixed(1)+' 秒'
            setInfo(detail);Object.assign(status,{status:'ready',detail})
          })
          player.addEventListener('error',()=>{if(!signal.aborted){setError('无法解码此音频');status.status='error'}})
          signal.addEventListener('abort',()=>{player.pause();player.removeAttribute('src');player.load()},{once:true})
          player.src=convertFileSrc(files.path)
          node.appendChild(player)
        }
        else if(model)await renderModel(node,asset,files,signal,setInfo,capture,status)
        else{
          const img=await loadImage(asset,files,signal)
          try{
            if(signal.aborted)return
            const canvas=scaled(img,2048)
            canvas.className='photo'
            node.appendChild(canvas)
            Object.assign(status,{status:'ready',detail:img.width+' × '+img.height,capture:()=>scaled(canvas,420).toDataURL('image/png')})
            setInfo(img.width+' × '+img.height+(Math.max(img.width,img.height)>2048?' · 预览 ≤ 2K':''))
            capture(snapshot(canvas))
          }finally{img.close()}
        }
      }catch(e){
        if(!signal.aborted){Object.assign(status,{status:'error',detail:String(e)});setError(String(e));ctrl.abort()}
      }
    },160)
    return ()=>{if(viewer.current===status)viewer.current=null;clearTimeout(timer);ctrl.abort();node.replaceChildren()}
  },[asset.id,manual,model,audio,supported,viewer])
  return <div className="preview">
    <div ref={host} className="surface"/>
    {error?<p className="error">{error}</p>:!supported&&poster?<><img src={poster} alt={asset.name}/><span className="preview-info">{asset.ueClass??asset.format} · UE 缩略图</span></>:!supported?<div className="center"><Box/><span>{asset.ueClass??asset.format} · {asset.ueClass?'UE 原包':'仅索引'}</span></div>:
      warning?<div className="manual-preview"><span>{warning}</span><button onClick={()=>{setWarning('');setManual(true)}}>加载大文件</button><small>解码可能占用较多内存</small></div>:
      !info?<LoaderCircle className="spin"/>:null}
    {model&&info&&<button className="reset" aria-label="重置相机" title="重置相机" onClick={()=>host.current?.dispatchEvent(new Event('reset-camera'))}><RotateCcw/></button>}
    {info&&<span className="preview-info">{info}</span>}
  </div>
}
