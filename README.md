# AssetForge

AssetForge 是面向 3D 内容生产的本地优先资产管理平台。当前仓库已搭建 MVP-1 的桌面端前端骨架，技术栈为 React、TypeScript、Vite 和 Tauri 2。

## 当前状态

- 资产库侧栏和本地索引状态
- 资产搜索、类型筛选和网格/列表视图
- 资产预览占位、技术信息、标签和依赖关系
- Tauri 2 Rust 后端骨架和 `scan_library` 命令接口

## 开发

```powershell
npm install
npm run dev
npm run build
```

Rust/Tauri 原生构建需要安装 Rust、Cargo 和 Tauri 2 的系统依赖。前端可以独立使用 Vite 构建和预览。
