# DNS Proxy - Windows 全局 DNS 代理软件

一款 Windows DNS 处理工具，支持系统 DNS 接管、本地缓存和多协议上游解析，使用 Tauri + React + Rust 构建。界面显示名为「果冻网络加速」。

<p align="center">
  <img src="docs/screenshots/dashboard.png" alt="仪表盘界面" width="800">
</p>

## ✨ 特性

- 🌐 **全局 DNS 接管** - 通过系统 DNS 设置一键把本机解析指向本地代理，随时可恢复
- **多协议** - 本地 UDP / TCP 监听，上游支持 UDP、TCP、DoH 和 DoT
- **实时日志与统计** - 查看 DNS 请求、响应、延迟与缓存命中，支持导出 CSV
- 💾 **轻量级** - Tauri 打包，体积小，资源占用低

## 📸 功能概览

| 页面 | 功能 |
|------|------|
| 仪表盘 | 服务启停、系统 DNS 接管状态、统计卡片（查询数/阻止数/延迟/缓存命中/QPS/内存）、请求量趋势与延迟分布图表、最近查询 |
| DNS 设置 | 监听配置、缓存、DNS 策略（顺序/最快/负载均衡/并行）、上游服务器管理、延迟测试 |
| 应用设置 | 启动行为（开机自启、延迟启动）、界面显示（字体/主题）、稳定性维护（定时重启 DNS 服务） |
| 日志查看 | 实时日志流、搜索过滤、导出 CSV |

## 🛠️ 技术栈

| 层级 | 技术 |
|------|------|
| 前端 | React 18 + TypeScript + Tailwind CSS |
| 后端 | Rust + Tokio + trust-dns |
| 框架 | Tauri v2 |
| 构建 | Vite + Cargo |

## 📦 安装

### 下载安装包

从 [Releases](https://github.com/PVPWHGAMES/dns-proxy/releases) 页面下载最新版本的 NSIS 安装包（`DNS Proxy_<版本>_x64-setup.exe`）：

- 安装到 `C:\Program Files\DNS Proxy`（perMachine，安装时需要管理员权限）
- 双击运行会自动弹出 UAC 提权

> ⚠️ 监听本地 53 端口需要**管理员权限**；若 53 端口已被其他 DNS 服务（如本机 DNS 缓存服务）占用，需先停用冲突服务

### 从源码构建

**前置要求**：
- Node.js >= 18
- Rust >= 1.70
- Visual Studio Build Tools (Windows)

```bash
git clone https://github.com/PVPWHGAMES/dns-proxy.git
cd dns-proxy
npm install
npm run tauri dev    # 开发模式
npm run tauri build  # 生产构建（生成 NSIS 安装包）
```

## 🚀 快速开始

1. 启动程序（需管理员权限，双击运行自动弹 UAC）
2. 在 **DNS 设置** 页面配置上游服务器和全局选择策略。
3. 在「运行模式」选择默认的「独立 DNS 代理」，点击「保存并应用」。若服务未运行，请到首页启动。接管前会先验证本地解析；停止服务时会尝试还原网卡 DNS。

## 使用说明

### DNS 选择策略

| 策略 | 说明 |
|------|------|
| 按顺序 | 使用第一个可用的 DNS 服务器 |
| 最快响应 | 并发查询，选择响应最快的 |
| 负载均衡 | 轮询分配请求到多个服务器 |
| 并行请求 | 同时请求所有服务器，使用最快响应 |

### 与 FlowZ 配合

FlowZ 负责 TUN 和域名分流。DNSProxy 选择「联动 DNS」并点击「保存并应用」，不接管网卡 DNS。DNSProxy 运行后，将 FlowZ 的国内 DNS 上游设为 `udp://127.0.0.1:5353`（默认监听地址），不要把 DNSProxy 的上游指回 FlowZ。

## 📁 项目结构

```
dns-proxy/
├── src-tauri/              # Rust 后端
│   ├── src/
│   │   ├── main.rs         # 入口
│   │   ├── lib.rs          # Tauri 命令、系统托盘、自动启动
│   │   ├── config.rs       # 配置管理（TOML）
│   │   ├── system_dns.rs   # 系统 DNS 接管/恢复
│   │   └── dns/
│   │       ├── server.rs   # DNS 服务器（UDP/TCP 监听）
│   │       ├── handler.rs  # 查询处理、上游转发与缓存
│   │       ├── pool.rs     # 上游连接池（UDP socket 复用 + DoT 长连接）
│   │       ├── cache.rs    # DNS 缓存（TTL + LRU）
│   │       ├── bootstrap.rs# DoH 主机名引导解析
│   │       └── ecs.rs      # EDNS Client Subnet 支持
│   └── Cargo.toml
├── src/                    # React 前端
│   ├── pages/
│   │   ├── Dashboard.tsx   # 仪表盘
│   │   ├── Settings.tsx    # DNS 设置
│   │   ├── AppSettings.tsx # 应用设置
│   │   ├── Logs.tsx        # 日志查看
│   │   └── About.tsx       # 关于
│   ├── components/         # UI 组件
│   └── lib/api.ts          # Tauri IPC 接口
├── docs/
│   ├── architecture.md     # 架构设计
│   └── screenshots/        # README 截图
└── package.json
```

## 🔧 开发

```bash
npm install                 # 安装依赖
npm run dev                 # 仅启动 Vite 前端（默认 9000 端口）
npm run tauri dev           # 开发模式（前后端热重载）
npm run build               # TypeScript 类型检查并构建前端
npx tauri build             # 生产构建（生成 NSIS 安装包）
npx tauri build --no-bundle # 仅编译 exe，不生成安装包
cd src-tauri && cargo check  # 检查 Rust 编译
cd src-tauri && cargo test   # 运行 Rust 测试
```

> ⚠️ 不要用 `cargo build --release` 生成最终产物：这样编译出的 exe 带 `cfg=dev` 标记，会尝试连接开发服务器而非内嵌前端，启动后显示「连接已中断」。请使用 `npx tauri build --no-bundle`。

## 📄 许可证

MIT License

## 🙏 致谢

- [Tauri](https://tauri.app/) - 桌面应用框架
- [trust-dns](https://github.com/bluejekyll/trust-dns) - DNS 库
