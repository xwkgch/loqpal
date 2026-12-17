# Loqpal

[English](README.en.md) · [命令手册](docs/zh-CN/cli.md) · [配置与运维](docs/zh-CN/operations.md) · [架构](docs/zh-CN/architecture.md)

Loqpal 是 Linux 上的本地大模型服务管理器与桌面伙伴。单个 Rust 二进制承载 CLI、服务后端、原生翻译代理与动画资产管线，经会话 D-Bus 向 CLI、托盘和 Plasma / DMS / Quickshell 前端提供同一套状态与控制契约。

![运行中的桌面部件：Basalt 空闲，显示上下文与 GPU/显存/内存](docs/images/widget-ready.png)
![切换框架后：Strata 显示实时解码/预填吞吐](docs/images/widget-busy.png)

## 特点

- **单二进制**：CLI、控制器、SNI 托盘、原生翻译代理与帧资产管线全部编进一个可执行文件；无系统 Python / PyQt 依赖。
- **多引擎级联**：声明式 registry 管理框架（Basalt / Strata）、模型与上下文；`loqpal use` 自动跟随与钳制，新增模型只改数据、不改代码。
- **实时可观测**：GPU / 显存 / 内存、解码与预填吞吐（tok/s）、健康与就绪探针，经 D-Bus 推送给所有前端。
- **桌宠部件**：A1-lite 帧序列动画（内存有界），状态 / 时间 / 时节 / 事件 / 随机五维触发；KDE Plasma、DMS、Quickshell 三形态共享同一 QML 核心。
- **翻译代理**：原生 Rust，兼容 Immersive Translate 与 pdf2zh；回环免 key、远程调用必须出示服务 key。
- **安全与稳健**：密钥不落命令行、0600 权限、LAN 暴露强制 key、原子写与文件锁、幂等控制协议（requestId / expectedRevision）与崩溃恢复。

## 架构

```text
Quickshell / DMS ── CLI ──┐
Plasma ───────────────────┴─ session D-Bus ── loqpal-backend.service (tray)
                                                      │ systemd --user
HTTP ── 8571 ── loqpal-server.service (Basalt/Strata) ◄┤
                       ↑ loopback                      │
HTTP ─ 30002 ── loqpal-mt.service (native proxy) ──────┘
```

每个用户会话只有一个控制器；进程生命周期归 systemd；HTTP 客户端直连引擎或翻译代理。详见 [架构](docs/zh-CN/architecture.md)。

## 安装与快速开始

需要 Linux、systemd 用户服务、会话 D-Bus 与 cgroup v2。在解压包或源码目录运行：

```bash
./install.sh
export PATH="$HOME/.local/bin:$PATH"
loqpal init
loqpal set api-key
systemctl --user enable --now loqpal-backend.service
loqpal on
loqpal status
```

`loqpal init` 生成独立随机密钥；`loqpal set api-key` 设置客户端密钥。默认允许远程访问，仅本机用 `--local-only`。更多见 [命令手册](docs/zh-CN/cli.md)。

## 开发与发布

```bash
cargo test --workspace --locked
./package.sh
```

发布包与 SHA-256 生成在 `dist/`。模型、引擎、个人配置与动画素材由用户自行提供。

## 素材与授权

- 程序不内置动画素材：帧包由用户自备的透明 WebM 经 `loqpal acts build` 在本地构建。
- 本页截图中的桌面形象来自用户本地资产库，仅作效果演示；公开发布或再分发前请自行确认其授权与署名。
- Loqpal 为非官方项目，与阿里巴巴集团无关。