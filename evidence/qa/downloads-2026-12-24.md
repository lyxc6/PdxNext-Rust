# 下载确认与下载管理验收 · 2026-12-24

使用 `PdxNext-Downloads-Verified.exe` 调试构建、独立应用数据根、隔离都市 II Mod 目录和模拟 Paradox 宿主。真实账号检查使用另一个独立 SDK 数据目录和官方 SDK 宿主。

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 2 项、100% 字体缩放 | 通过 | 从播放集缺失入口点击新建及确认。按名称展示两项，禁用的第三项未入预览。全取消、单项勾选、全选及按钮计数通过。[截图](../screenshots/downloads-qa/short-100.png) |
| 39 项、150% 字体缩放 | 通过 | 从「云端播放集 → 核对缺失项」进入。列表显示修复与订阅。滚到第 39 项时操作栏仍可见，全部取消后只勾第 39 项，模拟宿主只收到该项订阅。[顶部](../screenshots/downloads-qa/long-150.png) · [滚动到底](../screenshots/downloads-qa/long-150-scrolled.png) |
| 下载与失败恢复 | 通过，模拟 | 分别验证成功落盘、模拟磁盘空间不足、重开读回、单项重试。重试执行 download，未重复 subscribe。播放集自动刷新安装状态。修复了加载提示与缺失配置提示同屏触发的无障碍节点 ID 重复崩溃。 |
| 统一下载管理 | 部分通过 | Steam 模拟等待项启动时恢复，和 Paradox 成功及失败同时显示。验证活动数、平台筛选、ID 搜索、重试和无结果状态。[任务与错误](../screenshots/downloads-qa/manager-failure.png) · [筛选空状态](../screenshots/downloads-qa/manager-empty.png) |
| 真实 Paradox 只读 | 阻塞 | 法律文件待确认数为 0。云端播放集列表返回 forbidden / forbidden-access，官方 SDK 把它包装成 Mods.UnableToComplete；产品宿主读回 forbidden。未创建真实云端集、订阅或写游戏目录。 |
| 自动化 | 通过 | Paradox 模块 58 项、Workshop 模块 99 项、侧栏 6 项、Steam 工坊集成 13 项。 |

Steam 下载进度取 Steamworks 或本地采样。Paradox 只展示任务阶段和安装确认，SDK 宿主尚无实时传输字节和速度。真实 Steam 下载、真实账号写入、逐款游戏验收、跨平台批量更新和修复仍待完成。
