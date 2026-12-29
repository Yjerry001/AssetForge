# AssetForge 产品需求文档

版本 0.1

状态 方案设计

更新时间 2026-12-29

## 1. 产品概述

AssetForge 是一个面向 3D 内容生产的跨平台资产管理平台。它把模型、材质、材质实例、纹理、动画、声音和 Unreal 原生资产放在统一的资产图谱中，提供可视化预览、AI 搜索、依赖检查、版本管理和引擎导入导出能力。

第一阶段以 Unreal Engine 为主要目标，后续通过引擎适配层支持 Unity、Godot、Blender 和其他 DCC 或实时引擎。

AssetForge 的核心目标是让用户和 AI 都能完成以下工作：

- 快速找到合适的资产
- 在导入前看到资产和技术信息
- 理解模型、材质、纹理和依赖关系
- 检查资产是否满足项目规范
- 将资产安全导入 Unreal 项目
- 跟踪资产版本和项目使用情况
- 在不同存储位置和项目之间复用资产

## 2. 产品定位

AssetForge 是 AI 原生的生产资产库和引擎导入工具。

它同时服务三类用户。

### 2.1 个人艺术家

需要在本地硬盘、移动硬盘和 NAS 中快速查找模型、材质、纹理和参考文件。

### 2.2 技术美术和项目工具开发者

需要检查资产质量、分析依赖关系、维护 Unreal 项目资产并执行批量导入。

### 2.3 AI Agent

需要通过结构化工具读取资产信息，进行筛选、比较、验证和执行经过确认的导入任务。

## 3. 产品目标

### 3.1 第一阶段目标

- 支持本地磁盘、服务器目录、NAS、WebDAV 和对象存储
- 建立统一资产索引和依赖图
- 支持 Static Mesh、Material、Material Instance Constant、Texture 和 FBX
- 生成 GLB 预览、缩略图和技术元数据
- 支持 AI 自然语言搜索和 MCP 工具
- 识别 Unreal 项目并导入资产
- 保存导入配置、导入结果和版本关系
- 在网络中断后能够继续使用已缓存的索引和预览

### 3.2 后续目标

- 支持 Skeletal Mesh、Animation、Niagara、Sound、Level 和 Blueprint
- 支持 Unity、Godot、Blender 和其他目标工具
- 支持团队权限、审核和评论
- 支持对象存储版本和远程任务执行
- 支持资产质量规则和自动修复

## 4. 非目标

第一阶段暂不包含以下能力。

- 完整替代 Unreal Content Browser
- 在 AssetForge 中编辑复杂 Material Graph
- 在 AssetForge 中编辑 Blueprint Graph
- 直接修改未经验证的 Unreal 二进制资产
- 自建大规模云端渲染集群
- 让 AI 无确认地覆盖、删除或移动生产资产

## 5. 核心概念

### 5.1 Asset Library

一个用户可以挂载和管理的资产库。资产库拥有独立的索引、配置、访问凭据和同步状态。

### 5.2 Storage Root

资产库中的一个存储根目录或远程存储空间。一个资产库可以包含多个 Storage Root。

### 5.3 Asset

由一个稳定 ID 表示的逻辑资产。资产可以拥有多个版本、源文件、预览文件、引擎绑定和依赖关系。

### 5.4 Asset Version

资产的不可变版本记录。版本由内容哈希、来源、创建时间、变更说明和衍生文件组成。

### 5.5 Derivative

由源资产生成的预览或优化文件，例如 GLB、缩略图、材质球预览、低模、压缩纹理和技术报告。

### 5.6 Engine Binding

资产与某个引擎项目中的对象之间的绑定关系，例如 Unreal 对象路径、引擎版本、导入配置和最后同步时间。

### 5.7 Asset Graph

资产之间的有向关系图，包括引用、父子、使用、生成、导入和导出关系。

## 6. 支持的存储位置

AssetForge 采用 Storage Provider 抽象。上层索引、搜索、预览和导入任务不直接依赖某一个存储协议。

### 6.1 本地磁盘

支持 Windows、macOS 和 Linux 的本地路径。

能力要求：

- 目录扫描
- 文件变更监控
- 大文件分块读取
- 断点续传到其他存储
- 文件哈希
- 直接打开所在目录
- 缓存和预览文件存放在本地

### 6.2 服务器目录

支持挂载到系统中的服务器目录和共享目录，包括 Windows UNC 路径和操作系统挂载点。

能力要求：

- 将服务器目录视为普通文件系统根
- 识别网络延迟和连接中断
- 限制并发扫描数量
- 批量读取元数据
- 避免频繁写入共享目录
- 将索引缓存保存到本地或共享库的 `.assetforge` 目录

### 6.3 NAS

NAS 第一阶段通过 SMB、NFS 或系统挂载路径接入。应用不假设 NAS 支持本地文件系统的全部锁语义。

能力要求：

- 可配置低并发扫描
- 本地元数据缓存
- 批量事务写入
- 远程文件变更检测
- 断线后恢复扫描
- 文件锁失败时退避重试
- 支持多个用户访问同一个资产库

共享 NAS 库的索引文件采用 SQLite WAL 之前需要做能力检测。检测不通过时使用本地索引和可合并的 JSONL 变更日志，减少网络文件锁风险。

### 6.4 WebDAV

WebDAV 作为远程文件协议接入，支持基本认证、摘要认证和基于 HTTPS 的服务。

能力要求：

- 目录列举
- 文件读取
- 分块上传
- 文件下载
- 文件删除和移动
- ETag、Last-Modified 和大小缓存
- 断点续传
- 连接测试
- 凭据安全存储

WebDAV 的远程目录列举和随机读取成本较高。AssetForge 会使用本地索引、ETag 和远程清单缓存，避免每次打开资产库都重新遍历所有目录。

### 6.5 对象存储和云端

第一阶段优先支持 S3 兼容 API。目标包括 AWS S3、MinIO、Cloudflare R2 和其他 S3 兼容服务。后续可以加入 Azure Blob、Google Cloud Storage 和阿里云 OSS 适配器。

能力要求：

- Bucket 和 Prefix 配置
- Access Key、Secret Key 或临时凭据
- 分片上传
- 断点续传
- ETag 和版本 ID
- 生命周期和缓存策略
- 预签名 URL
- 对象标签
- 服务器端加密选项
- 本地离线缓存

对象存储保存原始文件和衍生文件，AssetForge 本地保存索引和任务状态。团队版可以使用 PostgreSQL 作为共享元数据服务。

## 7. 存储抽象接口

所有 Storage Provider 都实现统一接口。

```text
list(path, cursor)
stat(path)
read(path, range)
write(path, stream, options)
move(source, target)
copy(source, target)
delete(path)
watch(path)
get_etag(path)
get_capabilities()
create_signed_url(path, expires)
```

Provider 返回统一的文件记录。

```json
{
  "provider": "s3",
  "rootId": "root_01",
  "path": "models/door/model.fbx",
  "size": 18432000,
  "etag": "...",
  "modifiedAt": "2026-12-29T10:00:00Z",
  "contentHash": "..."
}
```

## 8. 资产类型

### 8.1 第一阶段

- FBX
- OBJ
- GLB 和 glTF
- Static Mesh
- Material
- Material Instance Constant
- Texture 2D
- Texture Cube
- HDRI
- PNG、JPG、TGA、EXR、HDR
- Unreal `.uasset` 和 `.umap` 的索引、预览和依赖信息

### 8.2 第二阶段

- Skeletal Mesh
- Animation
- Sound Wave
- Niagara System
- Niagara Emitter
- Level
- Blueprint
- Data Asset
- USD
- Alembic
- Blender 文件

## 9. 资产索引流程

```text
发现文件
  -> 读取文件元数据
  -> 计算快速指纹
  -> 计算内容哈希
  -> 识别资产类型
  -> 提取技术属性
  -> 提取依赖关系
  -> 生成预览任务
  -> 生成缩略图和 GLB
  -> 生成 AI 摘要和标签
  -> 写入索引
```

索引任务需要支持：

- 增量扫描
- 取消
- 暂停和恢复
- 失败重试
- 任务优先级
- 并发限制
- 失败原因记录
- 只读取变化文件
- 预览和 AI 任务分离

AI 推断结果先进入待审核状态。用户确认后才能成为正式标签或分类。

## 10. 预览系统

### 10.1 模型预览

统一生成 GLB 预览文件，用于 Three.js 或 React Three Fiber 显示。

预览包含：

- 轨道相机
- 旋转、缩放和平移
- 网格线和坐标轴
- 包围盒
- 线框模式
- 材质模式
- 法线检查
- 贴图通道检查
- 面数和尺寸信息
- 多角度缩略图

### 10.2 材质预览

Material 和 Material Instance 使用标准预览球、平面、立方体和自定义模型。

显示内容包括：

- Base Color
- Normal
- Roughness
- Metallic
- Emissive
- Ambient Occlusion
- 透明度
- UV 平铺
- 纹理分辨率
- Unreal Shading Model
- Blend Mode
- Two Sided

### 10.3 Unreal 权威预览

浏览器预览用于快速浏览。Unreal 插件可以生成真实渲染预览，用于确认复杂材质、Nanite、虚拟纹理和引擎专用效果。

两类预览都保存来源和生成时间。

## 11. 资产图谱

AssetForge 必须保存以下关系：

```text
Source File
  -> Preview
  -> Imported Asset
  -> Material Slot
  -> Material
  -> Material Instance
  -> Texture
  -> Unreal Project Object
```

关系类型包括：

- `references`
- `parent_of`
- `uses`
- `generated_from`
- `imported_as`
- `exported_from`
- `same_content_as`
- `supersedes`
- `belongs_to_project`

关系图需要支持反向查询和影响分析。

示例查询：

- 哪些模型使用这个纹理
- 修改这个父材质会影响哪些材质实例
- 这个 FBX 导入 Unreal 后产生了哪些对象
- 这个资产缺少哪些远程文件
- 这个项目使用了哪些外部库资产

## 12. Unreal 集成

### 12.1 Unreal 插件

插件名称为 `AssetForgeBridge`，第一阶段只用于 Editor。

插件职责：

- 发现 Unreal 项目和引擎版本
- 扫描 AssetRegistry
- 提取资产类型和对象路径
- 提取 Static Mesh 技术属性
- 提取 Material 和 Material Instance 参数
- 提取纹理依赖
- 提取硬引用和软引用
- 生成 Unreal 权威预览
- 执行导入和导出任务
- 回传任务进度和错误
- 写回 AssetForge Manifest

### 12.2 导入流程

```text
用户或 AI 选择资产
  -> 选择 Unreal 项目
  -> 选择目标目录
  -> 选择导入配置
  -> 检查依赖和引擎版本
  -> 生成导入计划
  -> 用户确认
  -> AssetForgeBridge 执行导入
  -> AssetRegistry 刷新
  -> 回写对象路径和依赖
```

### 12.3 导入配置

导入配置包含：

- 目标目录
- Static Mesh 或 Skeletal Mesh 类型
- FBX 坐标和单位
- 法线和切线计算方式
- 生成碰撞设置
- LOD 设置
- Nanite 设置
- 材质创建策略
- 纹理导入策略
- 命名规则
- 重名处理方式
- 失败回滚策略

### 12.4 导出流程

导出 Unreal 资产时，插件收集：

- 被选中的资产
- 硬引用和软引用
- Material 和 Material Instance
- Texture
- Skeleton 和 Animation
- 对象路径
- 引擎版本
- AssetRegistry 标签
- 预览图

之后生成 `.aweave` 包或导出到外部格式。

## 13. AI 能力

### 13.1 AI 查询

```text
search_assets
get_asset_manifest
preview_asset
inspect_asset
inspect_dependencies
find_similar_assets
find_unused_assets
check_asset_quality
check_unreal_import_status
list_project_assets
```

### 13.2 AI 执行

```text
prepare_import_plan
validate_import_plan
import_asset_to_unreal
export_unreal_asset
package_asset
sync_asset_library
```

涉及写入、删除、移动、覆盖和导入的操作必须先生成计划并请求确认。

### 13.3 AI 返回结构

```json
{
  "assetId": "asset_01",
  "name": "SM_OldApartmentEntrance",
  "kind": "static_mesh",
  "summary": "老式中式公寓入口静态网格",
  "preview": "asset://preview/asset_01.glb",
  "technical": {
    "triangles": 156000,
    "materialSlots": 6,
    "uvChannels": 2
  },
  "dependencies": [
    "material_wall",
    "texture_wall_basecolor"
  ],
  "engineBindings": [
    {
      "engine": "unreal",
      "project": "To_the_Top",
      "objectPath": "/Game/Environment/Apartment/SM_Entrance"
    }
  ]
}
```

### 13.4 MCP

AssetForge 提供本地 MCP Server。MCP Server 通过 AssetForge Core 访问索引，不直接访问凭据或任意文件路径。

权限范围包括：

- 只读搜索
- 只读预览
- 读取 Manifest
- 生成导入计划
- 执行已确认导入
- 管理索引任务

删除、覆盖和远程写入默认关闭。

## 14. 数据模型

主要表包括：

```text
libraries
storage_roots
storage_credentials
files
assets
asset_versions
asset_derivatives
asset_metadata
asset_tags
asset_relations
projects
engine_bindings
import_profiles
jobs
job_events
ai_annotations
collections
```

每个资产至少包含：

```text
id
library_id
canonical_name
asset_kind
current_version_id
source_file_id
status
created_at
updated_at
```

文件记录至少包含：

```text
id
storage_root_id
relative_path
size
etag
content_hash
modified_at
availability
```

## 15. 本地索引和服务器索引

### 15.1 单机模式

- SQLite 数据库放在用户数据目录
- 二进制文件留在用户选择的存储位置
- 预览缓存放在本地缓存目录
- 支持多个资产库
- 无需账号和服务器

### 15.2 共享库模式

- 资产文件留在 NAS、服务器或对象存储
- 元数据可以放在共享 `.assetforge` 目录
- 多用户模式使用 API 服务和 PostgreSQL
- 客户端保存本地只读缓存
- 通过版本号和变更日志同步索引

### 15.3 云端模式

- 对象存储保存文件和衍生文件
- API 服务保存元数据和权限
- PostgreSQL 保存资产关系和任务状态
- S3 事件触发索引任务
- 客户端支持离线浏览已缓存内容

## 16. 权限和安全

权限对象包括：

- 资产库
- Storage Root
- 资产集合
- 具体资产
- 远程任务

权限类型包括：

- 查看
- 下载
- 上传
- 编辑元数据
- 执行导入
- 导出
- 删除
- 管理成员

安全要求：

- WebDAV 和云端凭据使用系统安全存储
- 日志禁止写入 Access Key、Secret Key 和密码
- MCP 默认只读
- 远程写入需要用户确认
- 删除和覆盖需要二次确认
- 云端使用 HTTPS
- 远程任务记录操作者和时间
- 资产库支持撤销远程凭据

## 17. 技术架构

```text
React + TypeScript UI
        |
Tauri IPC / Local MCP
        |
Rust AssetForge Core
        |
+----------------+----------------+----------------+
| Index Service  | Task Service   | Storage Layer  |
+----------------+----------------+----------------+
        |
SQLite / PostgreSQL / File Cache
        |
Local / Server / NAS / WebDAV / S3
        |
Preview Workers / Unreal Bridge / Engine Adapters
```

技术选型：

- 桌面壳使用 Tauri 2
- 本地核心使用 Rust
- 界面使用 React、TypeScript 和 Vite
- 状态管理使用 Zustand
- 本地数据库使用 SQLite 和 FTS5
- 团队服务使用 PostgreSQL
- 预览使用 Three.js 或 React Three Fiber
- 模型转换优先使用 Blender Headless、Assimp 和 glTF 工具链
- Unreal 集成使用 C++ Editor Plugin，必要时调用 Python
- AI 接口使用本地 MCP Server

## 18. 任务系统

任务状态包括：

```text
queued
running
paused
cancelling
cancelled
succeeded
failed
partial
```

任务必须支持：

- 唯一任务 ID
- 进度百分比
- 当前文件
- 预计剩余时间
- 日志摘要
- 可取消
- 可重试
- 子任务
- 错误码
- 结果引用

高成本任务包括：

- 大目录扫描
- 哈希计算
- FBX 转 GLB
- 预览渲染
- AI 标签
- 远程上传
- Unreal 批量导入

## 19. MVP 交付范围

### MVP-1 资产库基础能力

- Tauri 桌面窗口
- 本地磁盘和挂载目录
- SQLite 索引
- 文件扫描
- 标签、搜索和集合
- FBX、GLB、OBJ 和纹理预览
- 缩略图缓存

### MVP-2 远程存储

- SMB/NAS 挂载目录
- WebDAV
- S3 兼容对象存储
- 断点传输
- 本地索引缓存
- 连接测试和错误恢复

### MVP-3 Unreal 资产

- Unreal 项目检测
- Static Mesh 导入
- Material 和 Material Instance 索引
- Texture 依赖
- AssetRegistry 同步
- 依赖图
- 导入结果回写

### MVP-4 AI 工作流

- Manifest
- 自然语言搜索
- MCP Server
- AI 资产摘要
- 导入计划
- 用户确认后执行导入

## 20. 验收标准

### 存储

- 本地库可以扫描 10 万个文件并支持增量更新
- NAS 连接中断后可以继续扫描
- WebDAV 可以恢复中断的下载和上传
- S3 兼容服务可以上传和读取大文件
- 不同 Storage Provider 的资产可以出现在同一个搜索结果中

### 预览

- FBX 可以生成可交互的 GLB 预览
- 资产卡片必须有缩略图或明确的不可预览状态
- Material 和 Material Instance 可以显示参数和依赖
- 预览生成失败不会阻塞资产入库

### Unreal

- 能识别当前 Unreal 项目和引擎版本
- 能把一个 FBX 及其贴图导入指定目录
- 能记录导入后的对象路径
- 能显示导入失败的具体原因
- 能提取 Material Instance 的父材质和参数覆盖

### AI

- AI 可以按自然语言找到资产
- AI 可以返回资产技术属性和依赖
- AI 可以生成导入计划
- AI 在执行写入或覆盖前必须等待确认
- AI 不能越过 Storage Root 权限访问文件

## 21. 版本规划

### 0.1

本地资产库、模型预览、索引、搜索和项目结构。

### 0.2

NAS、WebDAV、S3、远程缓存和任务队列。

### 0.3

Unreal Static Mesh、Material、Material Instance 和 Texture 导入。

### 0.4

Manifest、MCP、AI 搜索和导入计划。

### 0.5

资产包、版本、依赖图和跨项目同步。

### 1.0

团队权限、云端服务、审核、评论和稳定的跨平台发布。

## 22. 风险和应对

### Unreal 版本兼容

`.uasset` 和 `.umap` 与引擎版本有关。AssetForge 以 AssetRegistry 和 Editor Plugin 作为权威来源，并在 Manifest 中保存 Engine Version。

### NAS 文件锁和网络延迟

使用低并发、批量事务、本地缓存和变更日志。检测到 SQLite 共享锁不可靠时切换到本地索引合并模式。

### WebDAV 服务差异

通过能力探测决定是否支持范围读取、ETag、移动和分块上传。缺少能力时回退到安全的整文件操作。

### 云端成本

默认不上传无需同步的预览和源文件。支持缓存策略、生命周期策略和用户选择的对象存储。

### AI 错误操作

所有写入、覆盖、删除、移动和导入操作都经过计划、验证和确认。

### 第三方转换器

转换器作为独立 Worker 运行，记录版本、输入哈希和输出哈希，避免转换结果无法追溯。

## 23. 当前决策

- 产品名暂定为 AssetForge
- 首要引擎是 Unreal Engine
- 首要资产类型是 Static Mesh、Material、Material Instance、Texture 和 FBX
- 存储目标包括本地、服务器目录、NAS、WebDAV 和 S3 兼容云存储
- 本地优先，云端作为可选能力
- AI 通过 Manifest 和 MCP 使用资产能力
- Tauri 2、Rust、React、SQLite 是确定的首版技术栈
