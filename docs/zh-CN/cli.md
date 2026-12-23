# 命令手册

[首页](../../README.md) · [English](../en/cli.md) · [配置与故障排查](operations.md) · [架构](architecture.md)

`loqpal` 不带参数时显示状态。用 `loqpal --help` 查看命令列表，用 `loqpal set --help` 等子命令帮助查看参数。下面的模型名称来自双引擎示例。

## 初始化与检查

| 命令 | 行为 |
|---|---|
| `loqpal init` | 在空配置目录创建 Basalt 示例、初始选项和私有随机密钥。相同配置重复执行不会更换密钥 |
| `loqpal init --dry-run` | 预览初始化结果，不写文件。可与下面的初始化选项组合 |
| `loqpal init --with-strata` | 使用双引擎模板，包含三个模型、四个可用档位 |
| `loqpal init --with-translation` | 启用翻译，需要安装时也选择 `--with-translation` |
| `loqpal init --local-only` | 将两个地址设为 `127.0.0.1` |
| `loqpal validate` | 检查配置结构、初始选档及动画定义 |
| `loqpal doctor --json` | 查看服务单元、端口归属、依赖和各档位错误。检查 `slots[].error`，不要只看退出码 |
| `loqpal list`、`loqpal model list` | 列出框架、模型和上下文。后端不可达时读取本机配置 |
| `loqpal model scan ~/Models` | 列出该目录首层的 JSON、Basalt 和 GGUF 候选文件。不会自动注册 |

## 服务和选档

| 命令 | 行为 |
|---|---|
| `loqpal status` | 查看已选档位、实际运行信息、指标和诊断 |
| `loqpal status --offline` | 只读磁盘选档，无法确认运行状态 |
| `loqpal on` | 启动当前选档。已有就绪实例时保留该实例，睡眠实例则唤醒 |
| `loqpal off` | 取消进行中的切换并停止受管实例，可能中断请求 |
| `loqpal sleep` | 睡眠：把显存状态转入内存，恢复秒级，服务保持存活。Basalt 经驱动检查点，保留进程、会话与专家放置，保持让卡直到显式 `wake`；Strata 无此能力，等同 `unload`（休眠） |
| `loqpal wake` | 唤醒睡眠的模型并恢复显存。Basalt 从内存检查点恢复，引擎进程曾被卸载时改为重新加载；Strata 重新加载 |
| `loqpal unload` | 休眠：结束引擎进程，显存与内存全部释放，服务保持存活。Basalt 走 `/v1/unload`；Strata 同 `sleep` |
| `loqpal load` | 重新加载模型。Basalt 走 `/v1/load`；Strata 同 `wake` |
| `loqpal restart` | 重新启动当前受管实例 |
| `loqpal reload` | 校验并接受手工编辑的设置与模型目录，保留当前实例 |
| `loqpal apply` | 对运行中的实例应用已接受的配置和选档 |
| `loqpal restore` | 如果输入文件和配置仍匹配，启动最近一次成功的运行计划 |
| `loqpal log` | 显示最近 60 条推理日志并跟踪，Ctrl+C 退出 |
| `loqpal serve --no-tray` | 前台运行控制器，省略 `--no-tray` 可显示托盘。同一会话只运行一个控制器 |

模型被释放时状态相位为 `asleep`。术语区分：睡眠 = 把显存状态转入内存（Basalt 驱动检查点，恢复秒级）；休眠 = 显存与内存全部释放（结束引擎进程，恢复需重载）。桌面部件在电源按钮左侧显示休眠按钮（Breeze 雪花-ZZZ 图标）：左键 `unload` 休眠；右键菜单 `sleep` 项为睡眠（Breeze 月亮-ZZZ；Strata 无睡眠能力，选项置灰，其命令等同 `unload`）。状态行区分两者：「已睡眠 · 显存已转入内存」与「已休眠 · 显存与内存已释放」；点击后先显示「睡眠中」「休眠中」或「唤醒中」，操作完成后再显示稳定状态；已释放时左键 `wake` 唤醒。两者都不中断在途请求（引擎会拒绝），需要立即停止服务请用 `loqpal off`。

`loqpal use` 按 ID、名称或唯一子串选择目标。显式指定 `fw`、`model`、`ctx` 可消除歧义。服务停止时只保存选项。运行中默认尝试应用，`--next` 只保存，适合推理期间预选。以下示例逐条选用。

```bash
loqpal use fw strata --next
loqpal use ctx 256K --next
loqpal apply
loqpal use model qwen4-35b-basalt
```

切换框架时优先使用目标框架的默认模型。如果新模型支持当前上下文，保留该上下文。手动选择不支持的上下文会返回 `INCOMPATIBLE_CONTEXT`，保留原选项。

## 监听和 API Key

| 命令 | 行为 |
|---|---|
| `loqpal set` | 查看保存的地址、端口、代理启用情况和密钥状态。不同的运行地址会另行显示 |
| `loqpal set remote on` | 允许两个服务监听所有 IPv4 接口。用 `off` 改为本机访问 |
| `loqpal set server-remote on` | 只设置推理服务的监听范围，支持 `on`、`off` |
| `loqpal set mt-remote off` | 只设置代理的监听范围，支持 `on`、`off`。不更改代理启用状态 |
| `loqpal set port 8571` | 保存推理端口。代理自动使用新的上游端口 |
| `loqpal set mt-port 30002` | 保存翻译端口。两个启用的端口不能相同，范围为 1 至 65535 |
| `loqpal set --apply` | 重载并按需应用监听配置，也可将 `--apply` 加在最后一条监听命令上 |
| `loqpal set api-key` | 通过终端隐藏提示输入，或从标准输入读取一行。也可写作 `loqpal set apikey` |
| `loqpal set api-key --clear` | 仅在所有已启用服务都已切到本机监听时允许匿名请求 |

**保存与生效有时间差。** 默认先写入配置，在线控制器同时重载。正在运行的进程保留原地址，直到应用变更或再次启动。离线保存返回 `saved_offline`，恢复连接后运行 `loqpal set --apply`。已停止的模型保持停止。运行中的模型通常只需一次重启。

例如，让推理可以远程访问，翻译仅限本机，并统一应用端口设置。

```bash
loqpal set server-remote on
loqpal set mt-remote off
loqpal set port 8571
loqpal set mt-port 30002 --apply
loqpal set --json
```

JSON 中 `server` 和 `translation` 为保存值，`active` 是可核实的就绪计划，无法确认时为 `null`。密钥状态由 `apiKeyConfigured` 表示。端口变更后同步修改客户端和网络规则。

密钥由请求开始时读取，已通过鉴权的流不受轮换影响。使用单行可见 ASCII 字符，不能包含空格或逗号。不要把密钥放在命令行参数中。取消输入或空输入会保留原文件。远程监听需要非空密钥。**翻译代理为调用方添加上游密钥，开放代理时应限制可访问的客户端。**

## 脚本与桌面素材

| 命令 | 行为 |
|---|---|
| `loqpal watch --jsonl` | 每行输出一个状态快照，断线后调用方重新订阅 |
| `loqpal op <id>` | 按操作 ID 查询执行结果 |
| `loqpal scene` | 读取后端当前发布的动画目录 |
| `loqpal acts build --phase p1` | 从配置的 WebM 目录生成帧包，支持 `base`、`p1`、`p2`、`p3`、`all`。用 `--include-optional` 加入备选 |
| `loqpal acts check` | 检查当前帧包 |
| `loqpal acts rollback` | 恢复上一份可用帧包 |

`--json` 输出机器可读结果。`--no-wait` 返回受理状态和 `operationId`，`accepted` 仍需后续查询。对单次服务控制请求，可将快照中的 `revision` 传给 `--expected-revision`，并用 `--request-id` 标识本次请求。重试必须使用同一 ID、版本和参数。复合配置命令 `set` 自行管理请求 ID。

活动请求或指标不明会阻止需要重启的操作。`--interrupt` 明确允许中断请求。退出码 0 表示命令成功或已按要求受理，2 表示参数错误，3 表示操作冲突，4 表示控制器不可达，5 表示其他执行错误，6 表示等待超时或结果未知。
