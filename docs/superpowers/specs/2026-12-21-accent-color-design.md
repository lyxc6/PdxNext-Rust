# 全局强调色：跟随游戏 / 自定义颜色设计

日期：2026-12-21

## 背景

设置侧栏“当前游戏”条目的黄色小竖条和选中底色读取全局 `theme::ACCENT()`。当前默认色来自 `AppSettings.accent_color`（`#e9b44c`），启动时通过 `palette::set_accent_override` 应用；透明度（选中 `0x24`、hover `0x14`）是布局常量。

代码里有按游戏区分强调色的 `home::accent_for`，但它只写入首页美术主题 `HomeTheme.accent`，没有影响全局 palette，所以切换游戏时侧栏不变色。

## 需求

在“外观与背景”提供强调色设置：

- 默认“跟随当前游戏”，让侧栏高亮、按钮、焦点等全局强调色随当前游戏变化。
- 用户可切换“自定义颜色”，用颜色选择器指定全局强调色。
- 自定义主题模式下，默认仍保留主题自己的强调色；显式选择“自定义颜色”时，用户颜色覆盖全局强调色。

## 架构与数据流

### 设置模型

- 在 `AppSettings` 增加 `accent_mode: String`：
  - `follow_game`（默认）
  - `custom`
- 保留 `accent_color: String` 作为“自定义颜色”，默认 `#e9b44c`。
- `AppSettings::normalized` 将未知 `accent_mode` 归一化为 `follow_game`，并校验 `accent_color` 可解析，否则回退默认值。

### 颜色来源

新增统一入口，例如 `AppView::apply_accent_for_current_game` / `palette::set_accent_override` 的调用层：

1. `accent_mode == custom`：使用 `settings.accent_color` 全局覆盖。
2. `accent_mode == follow_game`：从当前活动游戏解析强调色；复用 `home::accent_for` 的映射，未知游戏或无活动游戏时清除覆盖。
3. 自定义主题（Appearance = Custom）且模式为 `follow_game`：不覆盖主题强调色，避免用户编辑的主题被游戏色悄悄改掉。
4. 自定义主题且模式为 `custom`：用户颜色覆盖全局强调色。

### 触发时机

- 应用启动时，加载设置后应用一次。
- 当前游戏变化时（`set_active_game`、首次发现后设置活动游戏）重新应用。
- 用户在设置中修改 `accent_mode` 或 `accent_color` 时立即应用。
- 切换外观模式（系统 / 浅色 / 深色 / 自定义主题）时重新应用，确保优先级正确。
- palette generation 变化由现有 `render` 检查驱动 `apply_kit_theme`，无需新增定时器。

### UI

“外观与背景”新增“强调色”分组：

- 分段控件：跟随游戏 / 自定义。
- 当模式为自定义时显示颜色选择控件，绑定 `settings.accent_color`。
- 设置说明明确：跟随游戏会影响全局强调色；自定义主题在“跟随游戏”模式下保留主题强调色。

### 测试

- 设置层：未知 `accent_mode` 归一化、非法 `accent_color` 回退。
- 模式层：follow_game / custom 的优先级；自定义主题 follow_game 不覆盖；custom 覆盖。
- UI 层：外观页在 custom 模式下显示颜色选择器，在 follow_game 模式下隐藏。

## 非目标

- 不改侧栏选中底色和 hover 的透明度常量。
- 不把游戏强调色写回首页美术主题以外的资源文件。
- 不新增逐游戏用户自定义颜色映射；跟随游戏使用现有内置映射。
