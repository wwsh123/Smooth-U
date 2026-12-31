# Smooth U

> **个人分支 · 可选逍遥 OS 联动**　默认关闭。[安装、关闭、操作和保留联动的更新方法](docs/xyos.md)。下方原版下载链接指向 Walifun 的发布包，未包含此分支的联动功能。

**Windows 11 上的悬浮任务栏与开始菜单**　·　[下载最新版](https://github.com/Walifun/Smooth-U/releases/latest)　·　[中文使用指南](docs/zh-CN.md)　·　[English](docs/en.md)　·　[更新日志](CHANGELOG.md)

![Smooth U 的悬浮栏，包含系统监控、时钟、输入法、媒体胶囊和窗口按钮](docs/images/u-bar.png)

Smooth U 由 [Walifun](https://github.com/Walifun) 在 [fursonek/smooth](https://github.com/fursonek/smooth) 的基础上独立维护。

## 与上游版本的主要差别

- 独立的开始菜单。
- 隐藏任务栏后仍能看见的精简状态栏。
- 加入开机高优先级启动开关。
- 中国通迅软件通知的支持。
- 中国音乐app的支持。
- 更好的UI细节布局。
- 加入「液态玻璃」外观。
- 加入「灵动」动画。
- 更多的外观调节功能。
- 加入「平滑移动」功能。

## 0.7.2 更新

带操作的通知可在胶囊原地展开，支持直接回复。可在「设置 → 通知 → 其他应用」开启「提醒时持续跳动应用图标」，默认关闭。修复显示桌面后误闪烁、便携应用启动和 Google Play 游戏全屏还原问题。

[下载 0.7.2](https://github.com/Walifun/Smooth-U/releases/tag/v0.7.2) · [完整更新日志](CHANGELOG.md#072)

## 0.7.1 更新

胶囊支持通知操作按钮，通知面板支持文本回复。修复通知延迟、精简状态栏秒钟停走、显示桌面位置和窗口还原时误闪烁等问题，改进微信、SPlayer Next 与全屏游戏兼容性。

[下载 0.7.1](https://github.com/Walifun/Smooth-U/releases/tag/v0.7.1) · [完整更新日志](CHANGELOG.md#071)

## 0.7.0 更新

### 重大更新！

同步 [Smooth v0.7.0](https://github.com/fursonek/smooth/releases/tag/v0.7.0)，支持竖向任务栏、左右分区、虚拟桌面、歌词、显卡监控、设置搜索与导入导出。保留 Smooth U 的液态玻璃、简体中文、农历节日、网易云音乐控制及精简状态栏。可在「设置」左上角搜索功能。所有修复和新增功能请前往 [Smooth v0.7.0](https://github.com/fursonek/smooth/releases/tag/v0.7.0)查看。

### 桌面和窗口

- 支持在屏幕左右侧竖放任务栏，也能把组件分布在两端和中间。新增整条玻璃背景、显卡监控、虚拟桌面和按屏幕设置。
- 开始菜单支持多种尺寸、弹出位置、按字母查找、拖动分组及文件夹重命名。旧版分组和名称自动迁移。栏目可收起，只展示固定应用时增加两行空间。
- 后台图标可拖拽排序，支持本地悬停预览开关。横向布局可锁定应用栏，降低其他组件伸缩对它的影响。
- 加入窗口徽标和进度、拖放文件、触摸操作及窗口切换选项。整合上游任务栏、多屏、全屏和节能修复。

### 胶囊和工具

- 整合歌词、多播放器切换、下载完成提醒、大小写锁定提示、秒表和逐小时天气。保留网易云等桌面播放器的播放模式、音量与独立音频可视化。
- 主面板和时钟共用日历，支持附加历法。旧版中文配置自动启用农历，可查看节日、节气与日程。
- 支持图片文字识别、链接二维码、本地加密剪贴板和设置导入导出。设置增加搜索，支持从右到左的语言布局。
- 保留液态玻璃和灵动动画、精简状态栏、持续通知、国内聊天软件提醒、平滑滚动、无线设备电量和高优先登录启动。

### 界面和交互修复

- 胶囊恢复与其他悬浮栏相同的常规高度，修复音乐封面随播放器刷新消失的问题。专注计时按钮补全「分钟」。
- 横向任务栏的开始菜单从应用栏展开后在屏幕水平居中。「所有应用」与「已固定」「最近使用」两侧对齐。
- 输入法回到电量和日期之间，支持分别切换输入模式和输入法。
- 音量混合器恢复每个应用的独立静音按钮，静音时保留音量刻度。
- 状态面板默认收起可弹出的移动存储器，修正快捷按钮的箭头对齐，底部优先显示外设电量。

### 架构

- x64 沿用原下载文件名及签名备用渠道。原生 ARM64 构建使用独立文件名，只通过 GitHub 获取对应架构的更新。

[下载 0.7.0](https://github.com/Walifun/Smooth-U/releases/tag/v0.7.0) · [查看使用说明](docs/zh-CN.md#070-使用说明) · [合并记录](CHANGELOG.md#070)

## 0.6.4 更新

修复部分电脑打开系统状态或蓝牙面板时闪退的问题。

新版重做了“液态玻璃”提升了整体运行效率，且流畅度获得大幅提升，并支持[液态玻璃参数调整](docs/liquid-glass.md)，修复反复切换外观后的内存增长。

通知显示时长可选「持续」，点击或关闭后再显示下一条。更新检查新增[签名备用源](docs/update-mirror.md)。

[下载 0.6.4](https://github.com/Walifun/Smooth-U/releases/tag/v0.6.4) · [完整更新日志](CHANGELOG.md#064)

## 0.6.3 更新

点击时钟即可打开月历，选中日期查看当天日程。打开蓝牙面板，单击设备行即可连接或断开，右键可查看操作菜单。

开启「在胶囊中显示」后，Smooth U 会尝试隐藏重复的 Windows 通知横幅，保留通知中心记录。QQ、微信、钉钉等应用只在托盘闪烁时也能触发提醒。点击 QQ 提醒会优先唤起已登录的客户端，避免重复打开登录窗口。

[查看使用说明](docs/zh-CN.md#063-使用说明) · [下载 0.6.3](https://github.com/Walifun/Smooth-U/releases/tag/v0.6.3)

## 0.6.2 更新

在「设置 → 外观 → 动画 → 风格」选择 **灵动**，就能在所有背景模式下使用弹性形变。[液态玻璃](docs/liquid-glass.md)采用局部采集和 Direct3D 11 渲染，可调整八项光学参数。

本版修复了登录后实时背景发黑、唤醒或退出全屏后悬浮栏被压窄的问题。全屏时若 Windows 先打开了原生开始菜单，Smooth U 会尝试接管，关闭菜单后把焦点交还游戏。[查看完整更新](https://github.com/Walifun/Smooth-U/releases/tag/v0.6.2)

## 0.6.1 更新

音乐胶囊保留封面、曲目信息和音频可视条。点击展开后可切歌、播放或暂停，并按播放器能力调整播放模式和应用音量。新增单应用静音、液态玻璃、日期格式、分应用平滑滚动和无线设备电量。详见[使用指南](docs/zh-CN.md#061-使用说明)。

本次整合参考并移植了 [basarersek/smooth](https://github.com/basarersek/smooth/tree/5be2ab51199d86e924e522f6114b7dad1e5eec05) 的合成、设备、电量、滚动和音量控制，以及 [ShouHe158/Smooth-U](https://github.com/ShouHe158/Smooth-U/tree/65cd61a6c618982cd78de074affc2510461f8c86) 的媒体、音频会话与网易云控制实现。感谢两位作者及各项目贡献者。

## 0.6.0 更新

同步 [Smooth v0.6.0](https://github.com/fursonek/smooth/releases/tag/v0.6.0)。新增 16 种界面语言、多语言日程和计时、最小化窗口预览、剪贴板批量清理和个人日程倒计时。设置可保持打开，Win 和 Alt+Tab 在全屏游戏中也会遵循你的快捷键设置。

保留 Smooth U 的开始菜单收纳、输入法切换、精简栏、独立定位与高优先自启。圆形桌面按钮支持靠边放置。音乐胶囊继续使用当前播放器的音频，低音量时频谱更灵敏。[查看更新记录](CHANGELOG.md)

## 0.5.2 桌面音乐识别

播放网易云音乐后，胶囊可通过音频会话和窗口标题显示歌名与歌手。也支持 QQ 音乐、酷狗、酷我、Spotify 和 foobar2000 的常见标题格式。展开胶囊可切换来源。仅有标题信息时，点击「打开」回到播放器。详见[中文指南](docs/zh-CN.md)。

## 0.5.1 新功能

同步 [Smooth v0.5.0](https://github.com/fursonek/smooth/releases/tag/v0.5.0)。在快捷设置里固定托盘图标、分应用调音，在窗口预览里控制播放。悬浮栏新增多屏应用筛选、浮动面板、图标大小和中键关闭选项。[查看全部更新](CHANGELOG.md)

![托盘图标固定界面](docs/images/tray-pins.png) ![应用音量混合器](docs/images/mixer.png)

## 下载与运行

1. 在 [Releases](https://github.com/Walifun/Smooth-U/releases/latest) 下载 **Smooth-U-x64.zip**，解压到打算长期使用的位置。需要单文件时也可以下载 **Smooth-U.exe**。
2. 若正在运行原版或旧中文版，请先退出。双击解压目录中的 **Smooth U.exe**，按首次设置页面选择是否替代系统任务栏和接管快捷键。
3. 再次启动同一个程序即可打开设置。界面语言可在 **Settings → General → Language → 简体中文** 中切换。

退出时，右键时钟并选择「退出」。如果程序异常结束后 Windows 任务栏仍未恢复，请在程序所在文件夹打开 PowerShell，运行 `& '.\Smooth U.exe' --restore`。单文件下载的用户请把命令中的文件名换成 `Smooth-U.exe`。

## 从原版到 Smooth U

### 开始菜单

| 固定区和栏目折叠 | 收纳文件夹 |
| --- | --- |
| ![最近使用已折叠](docs/images/u-start-folded.png) | ![展开后可移出应用或解散文件夹](docs/images/u-start-folder.png) |

- **从应用栏展开**。菜单向屏幕中央弹性展开，窗口按钮保持可见。时钟面板从时钟栏展开。
- **拖动整理**。拖到图标之间可以排序，拖到另一个图标中央可以创建文件夹。解散文件夹会保留里面的应用。
- **按需折叠**。「已固定」「最近使用」「所有应用」分别记住展开状态。只展开固定区时，屏幕空间足够可直接显示 5 行 × 6 个栏位。
- **回收站**。右键系统回收站即可选择「清空回收站」，由 Windows 显示删除确认。

### 悬浮栏与输入法

| 精简状态栏 | 输入法菜单 |
| --- | --- |
| ![精简栏显示时间、电量和输入法等信息](docs/images/u-compact.png) | ![选择 Windows 键盘布局](docs/images/u-menu-language.png) |

| 功能 | 使用方法 |
| --- | --- |
| 调整位置 | 在「设置 → 悬浮栏」中拖动预览卡片排序，再为每个组件调整水平位置。 |
| 精简状态栏 | 隐藏完整栏时，单独保留时间、日期、电量、输入法或网络与音量状态。可独立选择屏幕边缘、水平位置和边距。 |
| 防误触与隐藏延迟 | 精简栏附近的同侧屏幕边缘不触发完整栏。鼠标离开后默认等待 400 毫秒，支持 0 至 3000 毫秒。 |
| 切换输入法 | 点击时钟旁的语言标识选择键盘布局，支持的输入法还可切换中英文模式。 |
| 阴影与对齐 | 在「设置 → 外观」中调整阴影的水平、垂直偏移和透明度。胶囊与其他常规栏高度一致，设置高亮贴合卡片边缘。 |
| 中文输入 | 搜索「计时 10 分钟」，或在日历中输入「明天下午3点看牙」。 |

### 登录时启动

在 **设置 → 常规 → 随 Windows 启动** 中选择「关闭」「常规」或「高优先」。常规模式使用 Windows 启动项。高优先模式使用当前用户的登录计划任务，不额外设置等待时间，初始化完成后恢复正常进程优先级。实际启动时间取决于系统负载。

![Smooth U 常规设置和登录启动选项](docs/images/u-settings-general.png)

## 数据、更新与迁移

- 设置和个人数据保存在 `%LOCALAPPDATA%\Smooth U`。升级旧中文版前，请先关闭旧版自启并退出程序，再参照[迁移步骤](docs/zh-CN.md#从旧版迁移)复制需要的设置。
- 自动检查更新使用本仓库的 [Releases](https://github.com/Walifun/Smooth-U/releases)，可在「设置 → 关于」中关闭。安装更新前程序会核对文件大小、SHA-256 和版本。此版本未进行代码签名。
- 剪贴板历史保存在本机。启用天气、日历订阅和 GitHub 动态等功能时，会向相应服务请求数据。请勿公开个人配置、剪贴板记录或包含私人信息的诊断文件。

## 构建与许可

使用 Windows 11、Rust 1.90 或更新版本和 Visual Studio C++ 构建工具。构建产物为 `target\release\smooth.exe`，发布时重命名为 `Smooth U.exe`。

```powershell
cargo test --workspace --locked
cargo build --release --locked -p smooth-shell
```

[参与开发](CONTRIBUTING.md) · [界面与架构](docs/DESIGN.md) · [原项目说明](https://github.com/fursonek/smooth/tree/bb7839b2af36fa1b388bcac12f394ab8915d536e)

最初基于 Smooth 0.4.0 的 [bb7839b](https://github.com/fursonek/smooth/commit/bb7839b2af36fa1b388bcac12f394ab8915d536e)，现已同步 [Smooth 0.6.0](https://github.com/fursonek/smooth/tree/v0.6.0)，由 Walifun 独立维护。感谢原作者和所有贡献者。Smooth U 是非官方衍生项目，与原作者和 Microsoft 均无隶属关系。

项目整体沿用 [GNU GPL v3.0](LICENSE)。`motion`、`shapes`、`compose` 保留各自的 MIT 或 Apache-2.0 许可。天气数据来自 [Open-Meteo](https://open-meteo.com/)（CC BY 4.0）。Windows 是 Microsoft 的商标。截图使用程序内置演示数据。

## 赞助作者

如果 Smooth U 让你的桌面更顺手，欢迎请 Walifun 喝杯咖啡。感谢你支持这个项目的持续开发与维护。

**[爱发电](https://ifdian.net/a/Walifun)**　·　**[Ko-fi](https://ko-fi.com/walifun)**

### 赞助名单 

[查看官网赞助名单](https://smoothu.walifun.com/#sponsors)

- reddaw
- CENT-壹佰 

