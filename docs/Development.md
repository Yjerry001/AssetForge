# AssetForge 开发环境

## 已验证的 Windows 组合

- Windows 11 x64
- Node.js 25.9.0 和 npm 11.16.0
- Rust 1.97.0 `x86_64-pc-windows-msvc`
- Visual Studio Community 2026，MSVC 14.52 和 Windows SDK
- WebView2 Runtime 159.0.4402.78
- Tauri CLI 2.13.x，Tauri API 2.13.x

项目通过 `rust-toolchain.toml` 固定 Rust MSVC 工具链，通过 `.cargo/config.toml` 将 Rust 编译并发限制为 1，关闭增量编译并启用网络重试。这样可以降低 Windows 桌面构建的资源峰值。

## 首次安装

```powershell
npm install --registry=https://registry.npmjs.org
npx tauri info
```

如果 Clash Verge 使用 TUN 模式，Rust、npm 和 Git 的 HTTPS 请求应通过同一代理链路。项目不会修改 Clash 的系统设置。遇到 TLS 握手中断时，先确认 Clash Verge 正在运行，再重试命令。

## 构建

```powershell
npm run typecheck
npm run build
npx tauri build
```

`npm run build` 只构建前端。`npx tauri build` 会编译 Rust 并生成 Windows 安装包，建议关闭其他高负载程序后执行。

## 构建验证记录

### 2026-12-29 22:00（本机时间）

- 条件：UE5 项目已关闭，未主动运行其他高负载应用
- 工具链：Rust 1.97.0 MSVC、Visual Studio Community 2026、Tauri 2.x
- 编译约束：`CARGO_BUILD_JOBS=1`，`codegen-units=1`，关闭增量编译
- 开始前可用内存：约 16.15 GB / 31.62 GB
- 前端阶段：`npm run build` 通过
- 原生阶段：在 `syn 2.0.119` crate 处触发 `rustc STATUS_ACCESS_VIOLATION`
- 结果：未生成 EXE/MSI。已停止重试并保留日志条件，避免再次触发系统不稳定


### 2026-12-29 23:51（本机时间）

- 前置条件：UE5 已关闭，本次启动后未出现新的 WHEA 事件，约 17.45 GB 可用内存
- 工具链：Rust 1.97.0 MSVC，`CARGO_BUILD_JOBS=1`，`codegen-units=1`
- 进展：前端构建通过，Rust 已编译通过 `syn`、`percent-encoding` 等前序 crate
- 失败位置：`serde_with 3.25.0`，`rustc STATUS_ACCESS_VIOLATION`
- 结果：未生成 EXE/MSI，已停止并清理  Rust 中间产物


## 软件环境排查记录

### 2026-12-29

- Rust 1.97.0 MSVC、Cargo 1.97.0、LLVM 22.1.6 版本一致
- Rust 工具链安装目录存在，最小 `rustc` 程序编译并运行成功
- 空 Cargo 项目执行 `cargo check --offline -j1` 成功
- AssetForge `cargo metadata --offline --no-deps` 成功
- 因此基础 Rust/Cargo 软件链路正常
- Tauri 依赖构建在不同 crate 上随机触发 `rustc STATUS_ACCESS_VIOLATION`
- DISM CheckHealth 和 SFC verifyonly 需要管理员终端，本次未执行
- Clash Verge 仅作为网络代理保留，未修改系统网络设置


### 2026-12-29 系统完整性检查

- DISM `/RestoreHealth`：成功完成
- SFC：发现损坏文件并成功修复
- CHKDSK `C: /scan`：文件系统无问题，坏扇区 0 KB
- 可用磁盘空间：约 162.7 GB
- 结论：系统组件曾有损坏，磁盘表面检查未发现问题


### 2026-12-30 01:07（本机时间）

- 前置条件：DISM/SFC 已完成修复，重启后无新的 WHEA 事件，UE5 未运行
- 构建环境：通过 VS 2026 `VsDevCmd.bat` 初始化完整 MSVC 环境，Rust 1.97 MSVC，单任务，`codegen-units=1`
- 进展：已越过 `vswhom-sys` C++ 构建阶段，说明 MSVC 环境变量问题已解决
- 失败位置：`schemars 0.8.22`，`rustc STATUS_ACCESS_VIOLATION`
- 结果：未生成 EXE/MSI，已清理 Rust 中间产物

