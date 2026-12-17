# 架构与验证

[首页](../../README.md) · [English](../en/architecture.md) · [CLI](cli.md) · [配置与运维](operations.md)

## 组件与边界

每个用户会话只有一个控制器。桌面组件可以随时关闭，systemd 用户服务负责进程生命周期。HTTP 客户端直接连接推理引擎或翻译代理。

```text
Quickshell / DMS ── CLI ──┐
Plasma ───────────────────┴─ session D-Bus ── loqpal-backend.service (tray)
                                                          │
                                                    systemd --user
                                                          │
HTTP ── 8571 ── loqpal-server.service (Basalt / Strata) ──┤
                       ↑ loopback                         │
HTTP ─ 30002 ── loqpal-mt.service (optional) ─────────────┘
```

图中端口为默认值。网络暴露范围和代理权限见[配置与运维](operations.md)。

| 源码位置 | 职责 |
|---|---|
| `crates/core` | 配置约束、模型选择、引擎参数、指标解析、生命周期转移规则 |
| `crates/loqpal/src/main.rs`、`settings.rs`、`storage.rs` | CLI、配置读写、文件锁和原子替换 |
| `bus.rs`、`control.rs` | 会话总线、托盘、请求串行化、操作记录和状态发布 |
| `runtime.rs`、`systemd/` | 运行计划、单元和端口归属、引擎启动、就绪检查和清理 |
| `adapters/` | 随二进制分发的 Python 鉴权代码；翻译代理为原生 Rust。每个请求读取密钥，已建立的流沿用原鉴权结果 |
| `defaults/`、`assets.rs`、`qml/`、`frontends/` | 配置模板、帧包构建、共享动画和各桌面宿主的桥接 |

## 状态与控制

会话总线名称为 `io.github.gch.loqpal`，对象路径为 `/io/github/gch/loqpal`，接口为 `io.github.gch.loqpal.Control2`。Plasma 和 CLI 使用 JSON 字符串调用接口。Quickshell 和 DMS 通过 `loqpal watch --jsonl` 订阅。

1. 客户端通过 `GetSnapshot` 和 `Changed` 获取快照，在同一个 `epoch` 内按 `seq` 排序。模型或动作目录版本变化时，再调用 `GetCatalog` 或 `GetScene`。
2. `Submit` 携带 `requestId` 和 `expectedRevision`。控制器串行处理请求，拒绝过期写入。相同请求重试时复用已记录的结果。通过 `GetOperation` 区分受理、完成和失败。
3. `selected` 是持久化的目标，`running` 描述已识别的实例。手工编辑文件后用 `loqpal reload` 接受配置。用 `loqpal set` 修改监听会自动尝试重载，`loqpal apply` 将变更应用到正在运行的实例。
4. 切换前检查文件、凭据、端口归属和活动请求，再交由 systemd 停止和启动。旧进程组退出后才能复用端口。控制器核对运行计划、单元实例与就绪探针，确认目标模型。显式 `loqpal off` 可取消待启动操作。
5. 控制器重启后，对照已记录的操作阶段和当前单元恢复状态，避免重复发起启动。前端断线重连后重新取快照，结果不明的操作按 ID 查询。

## 验证与发布

在源码根目录执行以下检查。除编译环境外，需要 Bash、jq 和 Python 3.11 以上。这组测试使用隔离目录，无需 GPU。

```bash
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p loqpal
./tests/cli.sh
./tests/install.sh
python3 -B tests/check_resources.py
python3 -B tests/live_contract.py
python3 -B tests/check_docs.py
```

进程联调需要 `dbus-run-session` 和创建本地套接字的权限。测试使用私有总线、模拟服务管理器和 HTTP 引擎。

```bash
cargo build --locked -p loqpal --features fixture-manager
./tests/integration.sh
```

| 可选验证 | 条件与影响 |
|---|---|

| `cargo test --workspace --locked -- --include-ignored` | 额外加载本机示例引擎的 Python 模块，使用模拟模型状态 |
| `./tests/desktop.sh --render` | 需要 Plasma 6、Qt 6 开发环境与配置好的源素材，离屏预览写入 `target/desktop-preview/` |
| `./tests/host.sh` | 只读检查已安装服务的配置、选档、端口与单元 |
| `python3 tests/live.py` | 只读预检。需要双引擎示例、已启用翻译、选中 Basalt 1M 且三个单元均已停止 |
| `python3 tests/live.py --run --switch` | 实际占用 GPU，依次启动 Basalt 1M、Strata 512K 和 256K。预留三次启动额度，结束后检查服务已停止且选档已恢复 |

运行 `./package.sh` 生成安装包。进入 `dist/`，用 `sha256sum -c *.sha256` 核对文件。发布包无需 Cargo，源码测试脚本单独保留在仓库内。

在隔离目录用 `./tests/package.sh` 验证打包、校验、安装、更新和卸载。
