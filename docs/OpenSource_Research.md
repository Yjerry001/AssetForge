# AssetForge 开源项目调研

更新时间 2026-12-29

## 结论

AssetForge 有意义，但产品边界需要聚焦。

通用的本地 3D 资产浏览已经有 OpenDAM、Manyfold、Electron DAM 等项目。Unreal 资产索引和 AI 读取也出现了 Omnidex、BlenderAssetBrowser、unreal-asset-mcp 等项目。AssetForge 的价值应集中在以下组合能力：

- 外部源资产和 Unreal 原生资产的统一索引
- Static Mesh、Material、Material Instance、Texture 的关系图
- AI 可调用的搜索、检查、预览和导入工具
- Unreal 依赖完整性和可迁移资产包
- Tauri 跨平台桌面端与后续引擎适配层

不建议把第一版做成泛用型 DAM，也不建议从头实现所有 3D 格式解析器。

## 重点开源项目

### OpenDAM

仓库：[LawLaw09/OpenDAM](https://github.com/LawLaw09/OpenDAM)

许可证：MIT

特点：

- Tauri v2、Rust、React、Vite、Three.js、Zustand
- SQLite FTS5 全文搜索
- 每个资产库使用独立的 `.opendam/library.sqlite`
- 面向 NAS 和本地文件夹
- FBX、OBJ、GLTF、GLB、CAD 和纹理预览
- Python 预览工作进程，使用 Pillow、OpenImageIO、Assimp、FFmpeg 等
- 可视化网格、Space 快速预览、标签和集合

价值判断：

这是最接近 AssetForge 桌面壳和本地索引层的参考项目。它目前更像通用 3D/CAD 资产浏览器，重点在文件视觉化和 NAS 工作流。公开资料中没有看到 Unreal 原生资产、Material Instance 关系和 AI 导入闭环。

建议：学习其本地库、SQLite、预览任务和 NAS 设计。是否直接复用代码需要单独审查仓库实现和第三方许可证。

### Omnidex

仓库：[Umbra-Lab/Omnidex](https://github.com/Umbra-Lab/Omnidex)

许可证：MIT

特点：

- 专门扫描 Unreal Engine 和 Fab 资产库
- 读取 `.uasset` 和 `.umap`
- Rust napi 插件解析 Unreal 资产和提取缩略图
- Electron 41、React 19、tRPC、better-sqlite3
- 本地虚拟化资产网格、搜索、过滤、排序和集合
- Fab 库同步和资产元数据增强
- CLI 方式执行扫描、缩略图提取和资产增强

价值判断：

这是目前最接近 Unreal 资产索引产品的开源项目。它证明了“AI 可以读取本地 Unreal 资产库”这条路线有实际价值。当前重点是资产包浏览和 Fab 元数据增强，公开资料中没有看到完整的 Material、Material Instance、源 FBX、UE 导入任务和跨引擎适配层。

建议：重点研究其 `native/uasset`、SQLite 迁移、扫描任务、缩略图提取和 CLI job 设计。AssetForge 可以使用相同的“原生解析器 + 本地索引 + 后台任务”思路，同时采用 Tauri 技术栈。

### BlenderAssetBrowser

仓库：[Andrew-modeler/BlenderAssetBrowser](https://github.com/Andrew-modeler/BlenderAssetBrowser)

许可证：Apache 2.0

特点：

- Unreal Engine 5.3+ 插件
- Blender 风格的中央资产目录
- 跨项目资产库
- AI 自动标签
- Blender Bridge
- 来源追踪
- 模糊搜索
- SQLite 资产库
- Assimp、ONNX Runtime、SigLIP2
- 缩略图缓存

价值判断：

它更偏 Unreal 编辑器插件，适合参考 AssetRegistry、Slate UI、AI 标签和跨项目目录。项目规模和公开活动较小，当前更适合作为技术验证和模块参考。

建议：参考它的 Unreal 插件模块划分、AI 标签数据格式、来源追踪和 SQLite 目录设计，不把 AssetForge 限制为 Unreal 内部插件。

### unreal-asset-mcp

仓库：[elliotttate/unreal-asset-mcp](https://github.com/elliotttate/unreal-asset-mcp)

特点：

- MCP Server
- 直接解析 `.uasset` 和 `.umap`
- 建立 SQLite 索引
- 提供 `unreal_search` 和 `inspect_asset`
- AI 可以在不启动 Unreal Editor 的情况下搜索和检查资产

价值判断：

这是 AssetForge 的 AI 接口方向最直接的参考。项目更像只读分析器，适合参考 MCP 工具命名、资产查询返回结构和离线索引方式。

### UAssetGUI

仓库：[atenfyr/UAssetGUI](https://github.com/atenfyr/UAssetGUI)

许可证：MIT

特点：

- UE 资产低层检查和修改
- C# GUI
- UAssetAPI 子模块
- 约 1.1k GitHub stars

价值判断：

它是成熟的低层 Unreal 资产解析参考，但定位是手工检查和修改，不是资产库或导入工具。AssetForge 可以关注它对版本兼容、二进制结构和映射数据的处理方式。

### Manyfold

仓库：[manyfold3d/manyfold](https://github.com/manyfold3d/manyfold)

许可证：AGPL-3.0

特点：

- 自托管 Web 资产库
- 主要面向 3D 打印模型
- Rails、Three.js、PostgreSQL
- 标签、搜索、预览、集合和多用户

价值判断：

适合参考 Web DAM、权限和多用户数据模型。其 3D 打印领域模型与 Unreal 生产资产差异较大，AGPL 也不适合作为 AssetForge 的直接代码基础。

## 与商业工具的差异

Connecter Suite 提供本地优先 DAM、视觉预览、标签、版本、团队协作和 Unreal 依赖打包。它的桌面客户端有免费功能，但 Suite 是商业订阅服务，官方没有提供公开开源仓库。

Quixel Bridge 和 Fab 擅长内容商店、集合、分辨率选择、拖拽到 Unreal、材质预设和下载流程。

Unreal Content Browser 擅长项目内资产操作、过滤、Collections、迁移和编辑器集成。

AssetForge 应该把这些流程组合起来，同时增加 AI 资产图谱和跨项目索引。

## AssetForge 的差异化边界

### 1. 资产图谱

```text
FBX
  -> GLB Preview
  -> Static Mesh
  -> Material Slot
  -> Material Instance
  -> Texture
  -> Unreal Project Object
```

### 2. AI 工具接口

```text
search_assets
get_asset_manifest
preview_asset
inspect_dependencies
find_similar_assets
check_unreal_import_status
validate_asset
import_asset_to_unreal
export_unreal_asset
package_asset
```

### 3. Material 和 Material Instance 一等公民

AssetForge 要直接展示父材质、参数组、Scalar、Vector、Texture、Static Switch、覆盖值和使用该材质的模型。

### 4. Unreal 依赖包

定义 `.assetforge` 包，包含：

- Manifest
- 原始源文件或 UE 资产
- 预览模型
- 缩略图
- 纹理和材质依赖
- Unreal 目标路径
- 导入配置
- Engine Version
- 依赖图

### 5. 引擎适配层

```text
engine-adapters/
  unreal/
  unity/
  godot/
  blender/
```

AI 使用统一的 `import_asset`，具体实现由引擎适配器负责。

## 技术决策建议

- 采用 Tauri 2、Rust、React、TypeScript、Vite、SQLite
- 采用 Three.js 或 React Three Fiber 做预览
- 使用 GLB 作为统一预览缓存
- 使用 Unreal Editor 插件获取权威的 AssetRegistry、依赖、材质参数和导入结果
- 外部 Rust 解析器用于快速索引和只读检查
- 所有长任务进入任务队列，并支持取消、重试和进度事件
- 资产文件保持在本地磁盘、NAS 或用户选择的对象存储中
- SQLite 保存索引、元数据和关系
- AI 标签先进入待审核区，确认后再写入正式标签

## 第一版范围

1. 目录扫描
2. FBX、贴图和 GLB 预览
3. Static Mesh 元数据
4. Material 和 Material Instance 元数据
5. 资产依赖图
6. AI 自然语言搜索
7. Unreal 项目检测
8. 一键导入 Unreal
9. 导入结果和版本回写
10. `.assetforge` 资产包

## 最终判断

AssetForge 有意义，前提是它定位为 AI 原生的生产资产图谱和 Unreal 导入系统。

OpenDAM 解决视觉资产库，Omnidex 解决 Unreal/Fab 资产索引，BlenderAssetBrowser 解决 Unreal 编辑器资产目录，unreal-asset-mcp 解决 AI 读取 Unreal 资产。AssetForge 的机会在于把这些能力合并为一套跨平台、可执行、可扩展的工作流，并把 Material、Material Instance 和依赖完整性放到核心位置。

