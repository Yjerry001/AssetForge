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
