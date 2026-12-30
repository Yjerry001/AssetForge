import { invoke } from '@tauri-apps/api/core'
import { useMemo, useState } from 'react'
import { Activity, AlertTriangle, Box, ChevronDown, CircleHelp, Database, FolderOpen, Grid2X2, Image, Layers3, LayoutDashboard, ListFilter, LoaderCircle, Plus, Search, Settings2, Sparkles, Tag, UploadCloud } from 'lucide-react'
import { assets as mockAssets, libraries as mockLibraries } from './lib/mockData'
import type { Asset, AssetKind, Library } from './lib/types'
import './styles.css'

const kindLabels: Record<AssetKind, string> = { static_mesh: '静态网格', material: '材质', texture: '纹理', environment: '环境' }
const kindIcons: Record<AssetKind, typeof Box> = { static_mesh: Box, material: Layers3, texture: Image, environment: Grid2X2 }

type IndexedFile = { id: string, name: string, relativePath: string, size: number, modifiedAt: number, kind: string, format: string, tags: string[] }
type ScanSummary = { root: string, filesFound: number, assets: IndexedFile[], status: string }

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KB`
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MB`
  return `${(bytes / 1024 ** 3).toFixed(1)} GB`
}

function indexedToAsset(file: IndexedFile): Asset {
  const kind: AssetKind = file.kind === 'material' || file.kind === 'texture' || file.kind === 'environment' ? file.kind : 'static_mesh'
  const updatedAt = file.modifiedAt ? new Date(file.modifiedAt * 1000).toLocaleString('zh-CN', { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) : '刚刚'
  return { id: file.id, name: file.name, kind, format: file.format, dimensions: '待提取', size: formatBytes(file.size), updatedAt, tags: file.tags, color: kind === 'texture' ? '#607d58' : kind === 'material' ? '#854d3b' : '#597b83', status: 'indexed', description: file.relativePath, dependencies: [] }
}

function App() {
  const [libraryItems, setLibraryItems] = useState<Library[]>(mockLibraries)
  const [libraryRoots, setLibraryRoots] = useState<Record<string, string>>(Object.fromEntries(mockLibraries.map((library) => [library.id, library.path])))
  const [selectedLibrary, setSelectedLibrary] = useState(mockLibraries[0].id)
  const [assetItems, setAssetItems] = useState<Asset[]>(mockAssets)
  const [selectedAssetId, setSelectedAssetId] = useState(mockAssets[0].id)
  const [query, setQuery] = useState('')
  const [kind, setKind] = useState<AssetKind | 'all'>('all')
  const [view, setView] = useState<'grid' | 'list'>('grid')
  const [scanState, setScanState] = useState<'idle' | 'scanning' | 'error'>('idle')
  const [scanMessage, setScanMessage] = useState('')

  const activeLibrary = libraryItems.find((library) => library.id === selectedLibrary) ?? libraryItems[0]
  const selectedAsset = assetItems.find((asset) => asset.id === selectedAssetId) ?? assetItems[0] ?? mockAssets[0]
  const filteredAssets = useMemo(() => assetItems.filter((asset) => {
    const matchesQuery = `${asset.name} ${asset.tags.join(' ')} ${asset.description}`.toLowerCase().includes(query.toLowerCase())
    return matchesQuery && (kind === 'all' || asset.kind === kind)
  }), [assetItems, query, kind])

  async function scanRoot(root: string, libraryId: string, libraryName: string) {
    if (!root.trim()) return
    setScanState('scanning')
    setScanMessage('正在扫描本地目录...')
    try {
      const result = await invoke<ScanSummary>('scan_library', { root })
      const nextAssets = result.assets.map(indexedToAsset)
      setAssetItems(nextAssets)
      if (nextAssets[0]) setSelectedAssetId(nextAssets[0].id)
      setLibraryRoots((current) => ({ ...current, [libraryId]: root }))
      setLibraryItems((current) => current.map((library) => library.id === libraryId ? { ...library, count: result.filesFound, status: 'ready' } : library))
      setScanMessage(`已扫描 ${result.filesFound.toLocaleString()} 个资产，返回 ${nextAssets.length.toLocaleString()} 条记录`)
      setSelectedLibrary(libraryId)
    } catch (error) {
      setScanState('error')
      setScanMessage(`扫描失败：${String(error)}`)
      setLibraryItems((current) => current.map((library) => library.id === libraryId ? { ...library, status: 'ready' } : library))
    } finally {
      setScanState('idle')
    }
  }

  function handleAddLibrary() {
    const root = window.prompt('输入要扫描的本地目录路径', 'D:/Assets')
    if (!root?.trim()) return
    const name = root.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || 'Local Library'
    const id = `library-${Date.now()}`
    const library: Library = { id, name, path: root, count: 0, status: 'scanning' }
    setLibraryItems((current) => [...current, library])
    setLibraryRoots((current) => ({ ...current, [id]: root }))
    void scanRoot(root, id, name)
  }

  function handleScan() {
    const root = libraryRoots[selectedLibrary] || window.prompt('输入要扫描的本地目录路径', 'D:/Assets')
    if (root) void scanRoot(root, selectedLibrary, activeLibrary?.name ?? 'Local Library')
  }

  return <div className="app-shell">
    <aside className="sidebar">
      <div className="brand"><div className="brand-mark"><Sparkles size={17} /></div><span>AssetForge</span><small>0.1</small></div>
      <div className="workspace-label">工作区</div>
      <nav className="main-nav"><button className="nav-item active"><LayoutDashboard size={17} />资产总览</button><button className="nav-item"><Database size={17} />依赖图谱<span className="nav-badge">Beta</span></button><button className="nav-item"><Activity size={17} />任务队列<span className="nav-count">{scanState === 'scanning' ? '1' : '0'}</span></button></nav>
      <div className="sidebar-section-title"><span>资产库</span><button className="icon-button" title="添加资产库" onClick={handleAddLibrary}><Plus size={15} /></button></div>
      <div className="library-list">{libraryItems.map((library) => <button key={library.id} className={`library-item ${selectedLibrary === library.id ? 'selected' : ''}`} onClick={() => setSelectedLibrary(library.id)}><span className={`status-dot ${library.status}`} /><span className="library-copy"><strong>{library.name}</strong><small>{library.count.toLocaleString()} 个资产</small></span>{library.status === 'scanning' && <LoaderCircle className="spin" size={14} />}</button>)}</div>
      <div className="sidebar-bottom"><button className="nav-item"><Settings2 size={17} />设置</button><button className="nav-item"><CircleHelp size={17} />帮助与反馈</button><div className="storage-meter"><div className="storage-header"><span>本地缓存</span><span>42%</span></div><div className="meter"><span /></div><small>8.4 GB / 20 GB</small></div></div>
    </aside>
    <main className="main-content">
      <header className="topbar"><div className="breadcrumbs"><span>资产库</span><ChevronDown size={14} /><strong>{activeLibrary?.name}</strong></div><div className="topbar-actions"><button className="secondary-button"><UploadCloud size={16} />导入资产</button><button className="primary-button" onClick={handleAddLibrary}><Plus size={16} />添加资产库</button><div className="avatar">YJ</div></div></header>
      <div className="content-wrap">
        <section className="page-heading"><div><div className="eyebrow">ASSET LIBRARY / LOCAL INDEX</div><h1>资产总览</h1><p>{activeLibrary?.path ?? '本地资产库'} · 连接本地目录后显示真实索引</p></div><button className="scan-button" onClick={handleScan} disabled={scanState === 'scanning'}>{scanState === 'scanning' ? <LoaderCircle className="spin" size={16} /> : <LoaderCircle size={16} />}扫描变更</button></section>
        {scanMessage && <div className={`scan-message ${scanState === 'error' ? 'scan-error' : ''}`}>{scanMessage}</div>}
        <section className="stats-row"><div className="stat-card"><div className="stat-icon blue"><Box size={18} /></div><div><span>总资产</span><strong>{assetItems.length.toLocaleString()}</strong><small className="positive">实时索引</small></div></div><div className="stat-card"><div className="stat-icon purple"><Layers3 size={18} /></div><div><span>已生成预览</span><strong>{assetItems.filter((asset) => asset.status === 'indexed').length.toLocaleString()}</strong><small>{assetItems.length ? '基础元数据已读取' : '等待扫描'}</small></div></div><div className="stat-card"><div className="stat-icon amber"><AlertTriangle size={18} /></div><div><span>需要关注</span><strong>{assetItems.filter((asset) => asset.status === 'warning').length.toLocaleString()}</strong><small className="warning">文件检查</small></div></div><div className="stat-card"><div className="stat-icon green"><Activity size={18} /></div><div><span>索引状态</span><strong className="ready-text">{scanState === 'scanning' ? '扫描中' : '已就绪'}</strong><small>{scanMessage || '可连接本地目录'}</small></div></div></section>
        <section className="toolbar"><div className="search-box"><Search size={17} /><input value={query} onChange={(event) => setQuery(event.target.value)} placeholder="搜索资产名称、标签或依赖..." /><kbd>⌘ K</kbd></div><div className="filter-group"><button className={`filter-button ${kind === 'all' ? 'active' : ''}`} onClick={() => setKind('all')}>全部 <span>{assetItems.length.toLocaleString()}</span></button>{(Object.keys(kindLabels) as AssetKind[]).slice(0, 3).map((assetKind) => <button key={assetKind} className={`filter-button ${kind === assetKind ? 'active' : ''}`} onClick={() => setKind(assetKind)}>{kindLabels[assetKind]}</button>)}<button className="filter-icon-button"><ListFilter size={16} /></button></div><div className="view-switch"><button className={view === 'grid' ? 'active' : ''} onClick={() => setView('grid')}><Grid2X2 size={15} /></button><button className={view === 'list' ? 'active' : ''} onClick={() => setView('list')}><ListFilter size={15} /></button></div></section>
        <section className={view === 'grid' ? 'asset-grid' : 'asset-list'}>{filteredAssets.map((asset) => <AssetCard key={asset.id} asset={asset} selected={selectedAsset.id === asset.id} onSelect={() => setSelectedAssetId(asset.id)} view={view} />)}</section>
      </div>
    </main>
    <aside className="detail-panel"><div className="detail-header"><span>资产详情</span><button className="icon-button"><ChevronDown size={16} /></button></div><div className="preview" style={{ background: `linear-gradient(145deg, ${selectedAsset.color}, #161b2b)` }}><div className="preview-grid" /><div className="preview-shape">{selectedAsset.kind === 'texture' ? <Image size={54} strokeWidth={1.3} /> : selectedAsset.kind === 'material' ? <Layers3 size={54} strokeWidth={1.3} /> : <Box size={54} strokeWidth={1.3} />}</div><span className="preview-label">{selectedAsset.format}</span></div><div className="detail-content"><div className="detail-kind"><span className="kind-pill">{kindLabels[selectedAsset.kind]}</span><span className={`health-pill ${selectedAsset.status}`}>{selectedAsset.status === 'indexed' ? '已索引' : selectedAsset.status === 'warning' ? '需检查' : '待生成预览'}</span></div><h2>{selectedAsset.name}</h2><p className="detail-description">{selectedAsset.description}</p><div className="detail-actions"><button className="primary-button wide"><FolderOpen size={16} />在文件夹中打开</button><button className="secondary-button icon-only"><Sparkles size={16} /></button></div><div className="detail-section"><div className="detail-section-title">技术信息</div><div className="info-grid"><InfoRow label="格式" value={selectedAsset.format} /><InfoRow label="尺寸" value={selectedAsset.dimensions} /><InfoRow label="文件大小" value={selectedAsset.size} />{selectedAsset.triangles && <InfoRow label="几何体" value={selectedAsset.triangles} />}</div></div><div className="detail-section"><div className="detail-section-title">标签 <Tag size={14} /></div><div className="tag-list">{selectedAsset.tags.map((tag) => <span key={tag}>{tag}</span>)}</div></div><div className="detail-section"><div className="detail-section-title">依赖关系 <span className="muted-count">{selectedAsset.dependencies.length}</span></div><div className="dependency-list">{selectedAsset.dependencies.length === 0 ? <span className="empty-state">暂无依赖</span> : selectedAsset.dependencies.map((dependency) => <button key={dependency}><span className="dependency-dot" />{dependency}<ChevronDown size={13} /></button>)}</div></div></div></aside>
  </div>
}

function InfoRow({ label, value }: { label: string, value: string }) { return <div className="info-row"><span>{label}</span><strong>{value}</strong></div> }
function AssetCard({ asset, selected, onSelect, view }: { asset: Asset, selected: boolean, onSelect: () => void, view: 'grid' | 'list' }) { const Icon = kindIcons[asset.kind]; return <button className={`asset-card ${selected ? 'selected' : ''} ${view === 'list' ? 'list-card' : ''}`} onClick={onSelect}><div className="asset-thumb" style={{ background: `linear-gradient(135deg, ${asset.color}, #1b2134)` }}><div className="thumb-grid" /><Icon size={view === 'list' ? 25 : 34} strokeWidth={1.4} /><span className="format-badge">{asset.format}</span>{asset.status === 'warning' && <span className="warning-dot"><AlertTriangle size={12} /></span>}</div><div className="asset-card-body"><div className="asset-card-title"><strong>{asset.name}</strong><span>{kindLabels[asset.kind]}</span></div><div className="asset-card-meta"><span>{asset.size}</span><span>{asset.updatedAt}</span></div><div className="tag-list compact">{asset.tags.slice(0, 2).map((tag) => <span key={tag}>{tag}</span>)}</div></div></button> }

export default App
