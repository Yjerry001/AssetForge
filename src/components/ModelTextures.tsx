import { Image, Layers } from 'lucide-react'
import { size } from '../lib/bridge'
import type { Asset, ModelTexture } from '../lib/types'
import { useThumbnails } from './Preview'

function mapName(name:string) {
  const suffix=name.split(/[_-]/).pop()??name
  switch(suffix.toLowerCase()){
    case 'basecolor': case 'albedo': case 'diffuse': case 'bc': return '基础色'
    case 'n': case 'normal': case 'nrm': return '法线'
    case 'roughness': return '粗糙度'
    case 'metalness': case 'metallic': return '金属度'
    case 'ao': return '环境光遮蔽'
    case 'orm': return 'ORM'
    case 'emissive': return '自发光'
    default: return suffix.length>3?suffix:name
  }
}

type Props = { items:ModelTexture[],active?:string,enabled:boolean,select:(map?:Asset)=>void }
export default function ModelTextures({items,active,enabled,select}:Props){
  const {thumbs}=useThumbnails(items,active,enabled,'.model-map[data-asset]')
  if(!items.length)return null
  const labels=items.map(t=>mapName(t.name))
  return <section className="model-maps" aria-label="模型贴图">
    <div className="row"><h4>关联贴图</h4><span>{items.length} 张</span>
      {items.some(t=>t.modelCount>1)&&<small title="同一张贴图可以关联多个模型"><Layers/>共享</small>}
    </div>
    <div className="map-grid">
      {items.map((map,i)=>{
        const shared=map.modelCount>1?' · '+map.modelCount+' 个模型共享':''
        const title=map.relativePath.split('/').pop()+' · '+size(map.size)+shared
        return <button className="model-map" key={map.id} data-asset={map.id} aria-pressed={active===map.id}
          aria-label={'预览 '+map.name+shared} title={title} onClick={()=>select(active===map.id?undefined:map)}>
          <span>{thumbs[map.id]?<img src={thumbs[map.id]} alt=""/>:<Image/>}
            {shared&&<Layers className="shared-map"/>}</span>
          <small>{labels.indexOf(labels[i])===labels.lastIndexOf(labels[i])?labels[i]:map.name}</small>
        </button>
      })}
    </div>
  </section>
}
