# 开工提示词

启动和续接前在模型选择器选一个**非 GPT** 模型（禁止 GPT 直连、别名、转发或回退）。

在 G:/Work/PdxNext-Rust 的 Codex 对话中发送下列文字。有正在写这个目录的团队时，把消息发给该团队接续。

> 现在开始实施 **现有 PdxNext 全功能重写**。工作目录是 G:/Work/PdxNext-Rust，先读 `../../AGENTS.md`、`IMPLEMENTATION-PLAN.md` 和 `../design/UI-SPEC.md`。旧项目 G:/Work/paradox启动器 是只读功能基线。根据现有源码、导航、测试和发布记录列出全部用户工作流与游戏支持矩阵，然后按矩阵实现完整产品。
>
> 遵守 AGENTS.md 的执行模型硬性规则。所有执行对话和子 agent 仅使用非 GPT 模型，派发及重试显式指定模型，禁止 GPT 和 GPT 回退。模型不可用时报告阻塞。
>
> **SWARM IT。** 我明确授权你使用可用的 subagent 并发槽。马上并行派至少 3 名 subagent，分别接产品 UI、游戏/启动/播放集、Steam/工坊，同时由你负责 Windows 构建、接口与集成。容量允许就继续派存档/成就/诊断、设置/账号/MCP、QA/安装更新，槽位一空立即续派。每路从开工起拥有独立文件并交付可验收实现。
>
> 用 Rust + GPUI Kit 从零实现。UI 采用统一的 GPUI Kit 组件和主题，使用独立的新应用数据。完整交付游戏库与启动、播放集与 Mod 库、Steam 工坊、Mod 创建发布、DLC、存档备份、成就、崩溃分析、诊断、账号与设置、MCP、安装和自动更新，以及基线中其余实际可用功能。按基线保留每款已支持游戏的实际能力。已有 HOI4 工程只作为可复用起点和回归样例。无参数启动进入完整应用并发现真实游戏。
>
> 按 `../design/UI-SPEC.md` 实施（唯一权威规范；IMPLEMENTATION-PLAN.md 只管范围与时间表）。以 Linear 现代暗色为全局基准，Longbridge Pro 与 Zed 指导密集操作，Spotify 与旧版 PdxNext 指导游戏内容展示。按既有页面归属接续，每页保留真实业务操作并提交同尺寸实机对照图，截图与交互证据按 `../design/UI-SPEC.md` 第 8 节的矩阵落到 evidence/screenshots/ui-spec 与 evidence/qa/ui-spec。
>
> 从收到这条消息起限时 4 小时，直接开工。第 20 分钟落盘功能矩阵与分工，第 120 分钟跑通主链并接入其他工作流，第 240 分钟给出 Release、安装包、提交号、逐项验收、同机性能对照和剩余项。实现不完也保持全量验收清单，写明缺口和证据。任何仅有 demo、占位页或 fixture 的结果都不能报作完整产品。
