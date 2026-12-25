# 个人文件夹转移工具（PftTool）

轻量、安全的 Windows 个人文件夹迁移小工具，使用 **Rust + egui（eframe 0.29）** 编写。

用来替代老款 `pft.exe` 一类包含 14 个转移项的工具：界面**只保留 Windows 最常用的六个个人文件夹**（桌面、文档、下载、图片、音乐、视频），默认全部勾选，专注把一件事做好。

- **项目主页**：https://github.com/xxlittlebee/pftool
- **作者**：iceshell
- **版本**：v1.2.0（发布日期：2026-12-25）
- **开源协议**：[MIT License](LICENSE)

## 直接下载（免编译）

- 最新正式版 Release：https://github.com/xxlittlebee/pftool/releases/latest
- `pftool-1.2.0.exe` 直链：https://github.com/xxlittlebee/pftool/releases/download/v1.2.0/pftool-1.2.0.exe

## 系统支持与运行环境

- **Windows 11**（完整支持无边框圆角、详细系统版本显示等特性）与 **Windows 10**（六个常用文件夹转移同样适用，Win11 专属的圆角属性会自动忽略）。在启动时通过 `RtlGetVersion` + 注册表自动识别系统版本、Build/UBR 与位数。
- 仅支持把目标设置在**本地固定磁盘**上（自动拦截 U 盘等可移动盘与 UNC 网络路径）。
- 修改当前用户的 Known Folder 指向使用官方 Shell 接口，**通常不需要管理员权限**；若原目录里存在受 ACL 保护的文件导致 `robocopy` 报错，软件会终止任务并保留原目录。
- 只依赖 Windows 自带系统 DLL 与 `robocopy`，无需安装额外运行库，单文件 EXE 约 5 MB。

## 功能特性

1. **精简到六个常用文件夹**：桌面（Desktop）、文档（Documents）、下载（Downloads）、图片（Pictures）、音乐（Music）、视频（Videos），不再出现 IE 缓存、Cookies 等历史遗留项目。
2. **默认目标目录直观好找**：自动挑选剩余可用空间最大的非系统固定盘，在其根目录下建立 `<盘符>:\UserData`（例如 `D:\UserData`）。只需在上方一个「目标根目录」框中填写或浏览选择；下方以双列三行紧凑卡片显示各文件夹当前系统路径，迁移后的目标即为该根目录下的标准英文名子文件夹（`Desktop`、`Documents` 等），点击开始转移时会在确认弹窗中逐项列出完整目标路径供核对。
3. **两种工作模式**：勾选「转移现有文件」时会真正搬移数据；取消勾选则**只修改系统指向**、原位置文件保持不动。当某行目标与当前位置相同时，会标记「位置相同」并自动跳过。
4. **填入 Windows 默认位置（两步安全改回）**：点击「恢复 Windows 默认」只把上方目标根目录改为当前用户目录（`%USERPROFILE%`，如 `C:\Users\<你>`），下方勾选卡片的目标地址框同步变为 `Desktop`、`Documents` 等系统默认位置（此步不修改系统、不搬动文件）；核对无误后点击「开始转移所选」，走与正常迁移一致的整批预检与安全搬移流程统一改回。
5. **独立「重启资源管理器」按钮**：关闭并重新拉起 `explorer.exe`，带二次确认，不强制注销系统。
6. **现代化纯 Rust 自绘界面**：与窗口融为一体的自定义标题栏、无缝圆角卡片（六张卡片直接使用 `imageres.dll` 系统原生彩色图标）、深色滚动日志面板、创建即居中，右上角 `ⓘ` 按钮可查看「关于」信息（作者、协议、项目主页链接、发布日期）。
7. **自定义个人根目录图标与显示名（v1.2.0 新增）**：可单独给当前电脑已生效的个人文件夹根目录设置自定义图标或显示名称（默认显示名「个人」，与系统「桌面」显示中文名同理，只改 `desktop.ini` 的 `LocalizedResourceName` / `IconResource`，不影响真实英文路径）。图标使用 `%SystemRoot%\System32\imageres.dll` 便携写法，换电脑或 Win10 也能读取；若勾选图标选项后再点「开始转移」，待所有勾选文件夹迁移全部成功后，会自动给迁移后的新个人根目录加上所选图标。

## 安全设计（为什么比老 pft 稳）

- **官方 Known Folder 接口**：通过 `SHGetKnownFolderPath` / `SHSetKnownFolderPath`（带 `KF_FLAG_CREATE`）修改系统指向，写入后**立即读回核对**，若被第三方桌面整理/同步软件改回旧值，立即报错并**保留原目录数据**。
- **事务顺序：文件准备 → 修改指向并读回验证 → 确认生效后才清理源文件**
  - 同盘且目标原本不存在时优先尝试原子改名；若随后改指向失败，**立即把目录改回原名**。
  - 跨盘或目标已存在的合并场景：`robocopy` **只复制不删除源**（绝不加 `/MOV` 或 `/MOVE`），只有新指向验证通过后才清理源目录中的普通文件。
- **整批预检，宁停勿错**：任一勾选项目标非法（磁盘根目录、Windows 系统目录内、与源目录互相嵌套、非本地固定磁盘、UNC 路径、跨盘剩余空间不足），**整批直接拦截、零改动**。
- **重解析点保护**：全程 `/XJ` 并跳过符号链接 / Junction（交接点），避免 OneDrive 或目录联接引发死循环或误搬其他磁盘内容；清理源目录时同样跳过重解析点。
- **旧路径留档**：每次变更前把上一次路径记录到 `%LOCALAPPDATA%\pftool\previous_paths.tsv`（每个文件夹保留最近一次修改前的路径）。

## 使用注意

- 涉及系统文件夹指向变更，**操作前请自行确认重要数据已有备份**，并关闭正在占用这些目录中文件的软件。
- 若使用 OneDrive「文件夹备份/已知文件夹移动」接管了桌面或文档，请先在 OneDrive 设置中了解其重定向关系。
- 个别已打开的程序在路径修改后仍缓存旧路径，点一下软件里的「重启资源管理器」或注销重新登录即可。
- 修改当前用户 Known Folder 一般不需要管理员权限；但如果原目录含受 ACL 保护的文件，请检查权限后再试。

## 从源码编译

仓库**只包含纯文本源码**：编译时由 `build.rs` 用纯 Rust（有向距离场 SDF + 4×4 超采样）自动生成 7 档尺寸的无损图标并写入 Windows 版本信息资源，无需在仓库里存放二进制 `.ico` 文件。

### 1. MSVC 工具链（Windows 官方推荐）

安装 [Rust](https://rustup.rs/)（`stable-x86_64-pc-windows-msvc`）以及 Visual Studio Build Tools（含 Windows 10/11 SDK，提供 `rc.exe`）后：

```powershell
cargo test --lib
cargo build --release
```

编译产物位于 `target/release/pftool.exe`（包名与库名均为 `pftool`）。仓库自带 `build.rs` 会自动查找 `windres`（binutils），找不到时自动回退调用 Windows SDK 的 `rc.exe`。

> **发布文件命名约定**：对外分发或上传 Release 时，统一将编译产物重命名为 `pftool-<版本号>.exe`（例如 `pftool-1.0.0.exe`），纯英文文件名避免中文在部分下载器、网盘或跨系统场景下的编码兼容问题。

### 2. GNU 工具链（无需 Visual Studio，需要 MinGW binutils）

确保工具链为 `stable-x86_64-pc-windows-gnu`，且包含 `windres`、`as`、`dlltool` 的 binutils 目录以及 Rust `self-contained` 目录已加入当前会话 `PATH`：

```powershell
$root = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu"
$env:PATH = "$env:USERPROFILE\mingw64\bin;$root\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$root\bin;" + $env:PATH
cargo test --lib
cargo build --release
```

> 国内网络拉取 crates 较慢时，可自行在本地新建 `.cargo/config.toml` 配置 rsproxy 等镜像（该目录已加入 `.gitignore`，不会被提交）。

### 测试说明

`cargo test --lib` 运行 9 个单元测试（5 个在 `src/core.rs` 中验证「改指向失败回滚」「合并复制失败保留源文件」「验证成功后才清理源」等逻辑，3 个在 `src/folder_icon.rs` 中验证 `desktop.ini` 读写与图标路径便携转换，1 个在 `src/icon.rs` 中验证图标像素不透明），全部在临时目录模拟执行，**不会修改或移动你电脑真实的桌面/文档文件夹**。

## 源码结构

- `src/lib.rs`：库模块导出（供 `src/main.rs` 与单元测试复用 `core`、`icon`、`folder_icon`）。
- `src/core.rs`：六个 Known Folder 定义、`SHGetKnownFolderPath`/`SHSetKnownFolderPath` 封装、路径词法清理、嵌套/盘符/空间预检、事务式搬移与回滚核心、默认根目录选择及单元测试。
- `src/folder_icon.rs`：个人根目录自定义图标与显示名（`desktop.ini` 读写、`IconResource` 写入自动转为 `%SystemRoot%` 便携形式、`SHChangeNotify` 刷新通知、图标提取与缓存源处理）及单元测试。
- `src/icon.rs`：纯 Rust SDF + 4×4 超采样的应用图标渲染（蓝底圆角方块 + 白色文件夹 + 绿色迁移箭头徽章），同时供 `build.rs` 生成 `.ico` 和运行时窗口/任务栏图标调用，保证两处图标完全一致。
- `src/main.rs`：egui 界面（自定义标题栏、六卡片原生图标布局、自定义图标/显示名行与图标选择弹窗、确认/结果/关于弹窗）、后台工作线程与 channel 消息泵、系统版本读取（`RtlGetVersion` 与注册表）、初始居中与 Win11 圆角设置。
- `build.rs`：纯 Rust 生成多尺寸图标 `.ico` 与 `.rc` 版本资源，并调用 `windres` 或 `rc.exe` 链接进 EXE。
