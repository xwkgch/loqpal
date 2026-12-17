# 配置与运维

[首页](../../README.md) · [English](../en/operations.md) · [CLI](cli.md) · [架构](architecture.md)

## 配置目录

以下路径遵循 XDG 环境变量。配置、状态与程序由运行服务的用户持有。

| 默认路径 | 内容 |
|---|---|
| `~/.config/loqpal/settings.toml` | 模型根目录、引擎根目录、监听、探针、翻译和动画源 |
| `~/.config/loqpal/registry.json` | 框架、模型、合法上下文与默认值 |
| `~/.config/loqpal/initial.json` | 控制器首次启动使用的模型和上下文。日常切换用 `loqpal use` |
| `~/.config/loqpal/apikey` | 初始密钥文件，权限 0600。相对密钥路径以配置目录为基准 |
| `~/.local/state/loqpal/` | 选档、操作记录和最近成功计划。由控制器写入 |
| `$XDG_RUNTIME_DIR/loqpal/` | 运行计划、锁文件、每次启动的临时文件和就绪记录 |
| `~/.local/share/loqpal/` | 安装清单、回退副本和动画帧包 |

### 接入自己的模型

1. 在 `settings.toml` 的 `[paths]` 中设置 `MODELS_DIR` 和 `PROJECT_DIR`。路径支持绝对路径、`~/` 以及显式定义的变量，如 `${MODELS_DIR}/model.basalt`。
2. 参考 [Basalt 示例](../../defaults/registry.example.json) 或 [双引擎示例](../../defaults/registry.dual.json)。在 `frameworks` 中核对 `executable` 和 `cwd`。Basalt 使用可执行引擎和包含 `serve` 包的工作目录。Strata 使用虚拟环境的 Python 和包含 `serve.server` 的工作目录。
3. 在 `models` 中使用唯一 ID。Basalt 填 `pack` 和 `alias`，Strata 填 `config`。每个模型的 `contexts` 引用顶层上下文 ID，`defaultContext` 必须在支持列表中。修改 ID 时一并检查 `defaultModel` 和初始选档。
4. 运行 `loqpal validate` 和 `loqpal doctor --json`。控制器已运行时执行 `loqpal reload`，随后按需执行 `loqpal apply`。删除当前选中的模型前先切换到另一个有效模型。

## 网络和翻译

使用翻译时，请给安装和初始化命令都传入 `--with-translation`。已有配置可在 `[translation]` 设置 `enabled = true`，安装联动单元后重载并应用。代理为内建于二进制的原生 Rust 实现，启动时通过回环地址连接本次推理端口，无需单独的 Python 环境。

| 路径 | 用途 |
|---|---|
| 推理端口 `/health`、`/v1/models` | 健康检查和模型列表。启用密钥时，模型列表要求 Bearer 鉴权 |
| 翻译端口 `POST /translate` 或 `POST /` | JSON 请求包含 `source_lang`、`target_lang`、`text_list` 和可选 `placeholders` |
| 翻译端口 `/v1` | 模型列表及聊天，默认关闭思考，保留调用方显式指定的模板参数 |
| 翻译端口 `/pdf2zh/v1` | PDF 客户端的基础路径，强制关闭思考。支持流式输出 |

代理会使用服务端密钥。若只允许远程访问推理，请执行 `loqpal set mt-remote off --apply`。不要将代填密钥的代理暴露给不受信的网络。

## 桌面与自动启动

要在用户登录后启动控制器，执行 `systemctl --user enable --now loqpal-backend.service`。模型仍通过 `loqpal on` 按需启动。

| 入口 | 安装及使用 |
|---|---|
| Plasma 6 | `./install.sh --with-plasma`，在桌面添加 Loqpal 小部件 |
| Quickshell | `./install.sh --with-quickshell`，运行 `quickshell -c loqpal` |
| DMS | `./install.sh --with-dms`，在宿主内启用插件 |

使用动画时准备有权使用的透明 WebM 和支持 VP9 Alpha 的 FFmpeg。在 `[assets]` 指定 `source`，默认为 `~/Videos/loqpal`。文件名和裁切边界见 [acts.json](../../defaults/acts.json)。可在配置目录放置完整的 `acts.json` 和 `seasons.json` 覆盖内置定义，变更后重新构建。无帧包时仍可使用服务控制功能。

```bash
loqpal acts build --phase p1
loqpal acts check
```

## 排查问题

| 现象或错误 | 建议 |
|---|---|
| 远程网页打不开 | 比较 `loqpal set --json` 的保存值和 `active`，用 `ss -ltn` 检查端口。从两台设备分别请求主机的 `/health`，再排查网络规则 |
| `BACKEND_UNAVAILABLE` | 核对当前用户的会话总线和 `systemctl --user status loqpal-backend.service` |
| 重启后小部件显示后端未运行 | 控制器未启用自启。执行 `systemctl --user enable --now loqpal-backend.service`；模型仍按需启动 |
| `AUTH_CONFIG_INVALID`、`LAN_AUTH_REQUIRED` | 检查密钥文件路径和权限，用 `loqpal set api-key` 设置非空密钥 |
| `TARGET_NOT_EMPTY` | 配置已存在且不同。查看并编辑已有文件，初始化不会覆盖它们 |
| `PENDING_SELECTION`、`RELOAD_REQUIRED` | 核对 `selected` 与 `running`，处理尚未应用的选档。手工改过配置时先重载 |
| `BUSY`、`ACTIVITY_UNKNOWN` | 等待请求完成，检查模型指标来源后重试 |
| `PORT_CONFLICT`、`PROXY_PORT_CONFLICT` | 确认监听进程和端口。通过 `loqpal set` 改用空闲端口 |
| `PROXY_NOT_LINKED` | 用 `./install.sh --with-translation` 安装联动单元 |
| `START_LIMIT` | 推理单元 30 分钟内限启动 3 次。检查日志并等待窗口释放，集中应用变更 |

## 更新与卸载

选择空闲时段更新。先停止推理，等待停机成功后再更新文件并重启控制器。已有选装组件会保留，最后一条命令按需执行。

```bash
loqpal off
./install.sh
systemctl --user restart loqpal-backend.service
loqpal on
```

`./install.sh --rollback` 恢复上次安装文件，配置单独保留。

卸载前停止模型并停用控制器。卸载保留模型、配置和用户数据。

```bash
loqpal off
systemctl --user disable --now loqpal-backend.service
./uninstall.sh
```
