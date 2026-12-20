# PdxNext-Rust 接手指令

## 执行模型硬性规则

- 本项目允许使用任意**非 GPT** 模型执行开发、审查、测试、构建、打包和文档任务。母对话、唯一主线、主线内部 subagent 与自动化任务均适用。禁止 GPT 系列模型，包括直连、别名、代理转发、失败回退，并禁止 SubQ。
- 模型策略由母对话统一负责并只指定一次（交接时核对一次会话配置；配置不等于实际后端）：默认非 GPT MoreFree group/group low，负责路由与回退，候选必须排除 GPT 与 SubQ。主线及内部 subagent 不反复自查、轮询或催报模型信息，只传必要上下文并直接执行。发现 GPT/SubQ 时停止该实例、保留工作树并改用合规模型；无合规模型时报告阻塞。
- 模型路由和回退候选必须排除 GPT 与 SubQ。验收时区分会话配置与实际后端，只有路由证据才能证明实际供应模型。

## 项目范围与分工

交付范围是现有 PdxNext Windows 产品的全部用户功能和当前支持的游戏。用 Rust + GPUI Kit 从零实现，采用新的视觉和交互设计。旧 WinUI 仓库 旧 WinUI 仓库 是只读功能基线。新版使用自己的应用数据，游戏和 Steam 的实际输入输出以现有可用行为为准。

- 按任务需要查阅 `docs/planning/IMPLEMENTATION-PLAN.md` 与 `docs/design/UI-SPEC.md` 的对应章节，不反复读全篇或历史。`docs/planning/START-HERE.md` 是完整的开工提示词。这四份文档取代此前将任务限制为 HOI4 单页的开工说明。现存 HOI4 程序、README、验收记录是该原型的历史产物，按接口和测试结果判断哪些部分可复用。
- **单一主线。** 母对话统一需求优先级、模型策略与验收，只对接一个主线。主线统一负责需求拆分、按需在自己内部开 subagent 执行小任务、审查集成、唯一串行构建与验收，并向母对话汇报。subagent 不递归派发、不另开独立对话；不得沿用要求多条实施线、用满并发槽或按页面新开独立对话的旧规则。
- 简单任务由主线自己做；已有工作收尾时只做必要整合和验证，不重复派发。确有可独立切分的小任务才在主线内部派 subagent，写明文件边界、输入与验收；模块表只作按需拆分参考，不再强制同时开工或占满并发。
- 产品 UI 遵循 `docs/design/UI-SPEC.md`（唯一权威规范）。`docs/planning/IMPLEMENTATION-PLAN.md` 只保留范围与时间表，视觉细节以 `docs/design/UI-SPEC.md` 为准。Linear 暗色全局、Longbridge 与 Zed 的工具布局、Spotify 与旧版的游戏美术。主线管理共用主题与集成，已有模块归属只作维护边界参考。
- 页面控件按 `docs/design/UI-SPEC.md` 第 0 节第 8 条和第 5.2 / 6.0 节落地：优先 `gpui-kit 0.11.0` / `gpui-component 0.11.0` 官方控件，再由主线在共享层做薄封装，确有缺口才自绘。共享层由主线独占，页面不得重复绑定点击/焦点/键盘处理。交接时列出手写控件替换清单、例外理由及键盘、缩放、业务逻辑回归结果。
- 按功能矩阵逐项验收，以实际状态交付；未完成、失败和待实测保留在交付清单，只有全量通过才能写完成。只按需查规范的对应节，不反复读全篇、历史或扫描全库。
- 只在 仓库根 实施。已有未提交成果先核对、再接续。主线协调提交和集成，避免互相覆盖。
- 开发期按风险最小验证：同批改动由主线统一跑相关测试，失败只重跑受影响项，已有有效结果复用；纯文档改动不跑 Cargo。全目标检查、全量测试与 Release 仅在正式交付、明确请求或跨模块风险需要时执行。不以编译代替界面实测，不删除或削弱断言。真实数据写入仍需隔离、备份与回滚保护。
- 只报完成、阻塞和需决策事项，附短摘要与日志路径；不做机械计时、固定频率报告、重复计划或等待。

## Git 规范

- 日常开发在 `dev` 分支；`main` 只接收完整验收后的稳定版本。
- 主线每完成一个独立功能按功能分组提交；内部 subagent 不动 Git。
- 按风险做最小验证，不要求每个提交都全量构建；全量/Release 限正式交付、明确请求或跨模块风险。
- 推送需明确授权；只推 `dev`，不强推、不推 `main`、备份或标签。
- 暂存只列明确路径，禁止全仓盲加；排除临时文件、个人路径/密钥、运行数据、未审核第三方 DLL 与补丁资产（如 cream_api），并保留这些本地文件。
## 文件归位规则

- 根目录只保留 `AGENTS.md`、`README.md`、`Cargo.toml`、`Cargo.lock`、`.gitignore`，以及 `src/`、`tests/`、`scripts/`、`fixtures/`、`examples/`、`installer/`、`dist/`、`target/` 等构建运行目录。
- 计划、规范与验收文档放 `docs/` 对应分类。开工提示词与实施计划放 `docs/planning/`，视觉规范放 `docs/design/`，功能矩阵与验收记录放 `docs/acceptance/`。
- 截图放 `evidence/screenshots/<用途>/`，QA 记录放 `evidence/qa/`，历史命令日志放 `evidence/logs/<build|test|format|probe|installer|workshop>/`。
- 应用运行数据只写入数据根，数据根来自 `PDXNEXT_DATA_ROOT`、`--data-root` 或 `%LOCALAPPDATA%\PdxNext-Rust\data`，不得散落在仓库根。
- 本地临时数据根、设置快照、构建缓存与草稿产物放 `local-artifacts/`，该目录不进入版本库。不要移动正在运行的数据根或 `target/`。

## 改码协议（追加；完整版见 docs/planning/CODE-EDIT-PROTOCOL.md）
- 每批次在 local-artifacts 建立一次可复用的 src 原字节快照并记录清单哈希，内部共享，不重复创建或全量验证；后续变化和新增文件在首次写入前补单文件备份。
- 禁止默认编码覆盖：不得用 Set-Content/Out-File/>/>> 回写源码，须显式 UTF-8 或字节级读写。
- 逐文件校验：用 scripts/Safe-EditFile.ps1 以预改 SHA256 为准，哈希不符（并发变更）即拒绝覆盖。
- 写入前后严格 UTF-8 一次（中文与直/弯引号不得损坏）；Safe-EditFile 已覆盖的预哈希、并发拒写与写后校验自动执行，不手工重复，缺项合在一次调用。禁止循环打印哈希、脚本、日志或反复检查进程。
- 损坏时用 scripts/Restore-FileFromSnapshot.ps1 单文件恢复；先在隔离目录用 scripts/Test-EncodingSafety.ps1 验证。
