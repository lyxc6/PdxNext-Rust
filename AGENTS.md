# PdxNext-Rust 接手指令

## 执行模型硬性规则

- 本项目允许使用任意**非 GPT** 模型执行开发、审查、测试、构建、打包和文档任务。主对话、独立页面对话、子 agent 与自动化任务均适用。禁止 GPT 系列模型，包括直连、别名、代理转发和失败回退。
- 模型管理由母对话统一负责。母对话在新建、恢复、重试或转交时显式指定非 GPT 模型并核对一次会话配置，负责路由和回退管理。独立开发对话和子代理无需自检模型、查询路由、等待路由证据或汇报模型信息，直接执行分配的业务任务。母对话不重复轮询。发现使用 GPT 时停止该执行实例，保留工作树，改用非 GPT 模型接续。无非 GPT 模型可用时报告阻塞。
- 模型路由应从候选和回退中排除 GPT。验收时区分会话配置与实际后端，只有路由证据才能证明实际供应模型。

## 项目范围与分工

交付范围是现有 PdxNext Windows 产品的全部用户功能和当前支持的游戏。用 Rust + GPUI Kit 从零实现，采用新的视觉和交互设计。旧 WinUI 仓库 G:/Work/paradox启动器 是只读功能基线。新版使用自己的应用数据，游戏和 Steam 的实际输入输出以现有可用行为为准。

- 先读 `docs/planning/IMPLEMENTATION-PLAN.md` 与 `docs/design/UI-SPEC.md`。`docs/planning/START-HERE.md` 是完整的开工提示词。这四份文档取代此前将任务限制为 HOI4 单页的开工说明。现存 HOI4 程序、README、验收记录是该原型的历史产物，按接口和测试结果判断哪些部分可复用。
- **SWARM IT。** 开工即同时派出 UI、启动/播放集/游戏适配、工坊/Steam 三条实施线。负责人同步接管工作区、预热 Release、锁公共接口和拆分文件所有权。有更多并发槽就立即派存档/诊断、设置/账号/MCP 和 QA/打包。按实施计划用满并发槽，及时续派。
- 产品 UI 遵循 `docs/design/UI-SPEC.md`（唯一权威规范）。`docs/planning/IMPLEMENTATION-PLAN.md` 只保留范围与时间表，视觉细节以 `docs/design/UI-SPEC.md` 为准。Linear 暗色全局、Longbridge 与 Zed 的工具布局、Spotify 与旧版的游戏美术。已有并行分工优先，主对话管理共用主题与集成。
- 页面控件按 `docs/design/UI-SPEC.md` 第 0 节第 8 条和第 5.2 / 6.0 节落地：优先 `gpui-kit 0.11.0` / `gpui-component 0.11.0` 官方控件，再由主对话在共享层做薄封装，确有缺口才自绘。共享层由主对话独占，页面不得重复绑定点击/焦点/键盘处理。交接时列出手写控件替换清单、例外理由及键盘、缩放、业务逻辑回归结果。
- 四小时从接到新开工指令开始计时。第一小时的试通是集成检查。最终按功能矩阵逐项验收，T+240 以实际状态交付，只有全量通过才能写完成。未完成、失败和待实测都继续保留在交付清单里。
- 只在 G:/Work/PdxNext-Rust 实施。已有未提交成果先核对、再接续。负责人协调各路提交和集成，避免互相覆盖。

## 文件归位规则

- 根目录只保留 `AGENTS.md`、`README.md`、`Cargo.toml`、`Cargo.lock`、`.gitignore`，以及 `src/`、`tests/`、`scripts/`、`fixtures/`、`examples/`、`installer/`、`dist/`、`target/` 等构建运行目录。
- 计划、规范与验收文档放 `docs/` 对应分类。开工提示词与实施计划放 `docs/planning/`，视觉规范放 `docs/design/`，功能矩阵与验收记录放 `docs/acceptance/`。
- 截图放 `evidence/screenshots/<用途>/`，QA 记录放 `evidence/qa/`，历史命令日志放 `evidence/logs/<build|test|format|probe|installer|workshop>/`。
- 应用运行数据只写入数据根，数据根来自 `PDXNEXT_DATA_ROOT`、`--data-root` 或 `%LOCALAPPDATA%\PdxNext-Rust\data`，不得散落在仓库根。
- 本地临时数据根、设置快照、构建缓存与草稿产物放 `local-artifacts/`，该目录不进入版本库。不要移动正在运行的数据根或 `target/`。

## 改码协议（追加；完整版见 docs/planning/CODE-EDIT-PROTOCOL.md）
- 改码前先在 local-artifacts 建立 src 原字节快照并记录清单哈希；快照含未跟踪文件。
- 禁止默认编码覆盖：不得用 Set-Content/Out-File/>/>> 回写源码，须显式 UTF-8 或字节级读写。
- 逐文件校验：用 scripts/Safe-EditFile.ps1 以预改 SHA256 为准，哈希不符（并发变更）即拒绝覆盖。
- 每次写入前后用 scripts/Test-StrictUtf8.ps1 校验；中文与直/弯引号不得损坏。
- 损坏时用 scripts/Restore-FileFromSnapshot.ps1 单文件恢复；先在隔离目录用 scripts/Test-EncodingSafety.ps1 验证。
