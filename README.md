# CtsClick

一个用 **Rust** 编写的 macOS Finder 右键菜单增强工具，功能对标 [iRightMouse](https://www.irightmouse.com/)。

右键即可：新建文件/文件夹、复制路径/文件名、在终端打开、压缩、移到废纸篓……菜单内容由一份 JSON 配置驱动，改完即时生效。

| 右键菜单 | 设置窗口 |
| --- | --- |
| ![右键菜单](docs/context-menu.png) | ![设置窗口](docs/settings.png) |

## 特性

| 类别 | 功能 |
| --- | --- |
| 新建 | 新建文件（txt / md / json / html 模板，可自定义）、新建文件夹 |
| 复制 | 复制 POSIX 路径、file:// URL、相对路径、文件名、`cd` 片段、父目录 |
| 打开 | 在终端打开、在编辑器打开、新窗口显示、Quick Look |
| 压缩 | 压缩为 ZIP / tar.gz（同名自动编号） |
| 其他 | 移到废纸篓（可撤销）、显示简介、在 Finder 中显示 |

菜单项支持按选择状态过滤：仅在选中文件时显示、仅在选中文件夹时显示、仅在右键空白处时显示。

## 架构

```
┌──────────────────────────── CtsClick.app ────────────────────────────┐
│                                                                      │
│  Contents/MacOS/CtsClick          主 App (AppKit + objc2)             │
│      · 首次启动写入默认配置                                            │
│      · 引导用户启用扩展                                                │
│                                                                      │
│  Contents/PlugIns/CtsClickFinder.appex    ← FinderSync 扩展           │
│      Contents/MacOS/CtsClickFinder        Rust cdylib                 │
│          · define_class! 定义 FIFinderSync 子类                       │
│          · 加载时注册 Objective-C 类（__mod_init_func）                │
│                                                                      │
│  Contents/Resources/bin/ctsclick-cli      CLI 工具                    │
└──────────────────────────────────────────────────────────────────────┘
```

三个 Rust crate：

| crate | 职责 | 依赖 AppKit |
| --- | --- | --- |
| `crates/core` | 菜单模型、配置、文件操作。**纯 Rust，可单测** | 否 |
| `crates/finder-extension` | `FIFinderSync` 子类，把菜单模型变成 `NSMenu` | 是 |
| `crates/app` | 宿主 App 窗口，启用扩展、写配置 | 是 |
| `crates/cli` | 命令行，脚本调用 / 测试各动作 | 否 |

设计要点：

- **业务逻辑与 UI 分离**：`core` 里没有任何 AppKit 依赖，菜单项用 `Action` 枚举 + tag 表达，因此可以在普通单测里验证全部分发逻辑。
- **配置热更新**：扩展在每次右键（`menuForMenuKind:`）时重新读取配置，编辑 `config.json` 后无需重启 Finder。
- **优雅降级**：在 Finder 之外调用控制器返回 NULL 时菜单为空，不会崩溃。
- **模板内容**：子菜单项用 `representedObject` 携带模板名，分发时从配置查内容，避免在菜单里重复编码。

## 构建

要求：macOS 12+、Xcode 命令行工具、Rust 1.71+。

```bash
# 构建（默认 ad-hoc 签名，本地可用）
./scripts/build.sh

# 有开发者证书时
SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" ./scripts/build.sh
```

产物：`build/CtsClick.app`

## 安装与启用

```bash
./scripts/install.sh
```

1. 打开一次 `/Applications/CtsClick.app`，它会写入默认配置。
2. 在 **系统设置 → 通用 → 登录项与扩展 → 访达扩展** 中启用 **CtsClick**。
3. 在 Finder 中右键即可看到菜单。

> FinderSync 扩展必须签名才能被系统加载。没有证书时 ad-hoc 签名（`-`）在大多数本机环境可用；分发时请使用 Developer ID 并公证。

## 配置

配置文件：`~/Library/Application Support/CtsClick/config.json`

```json
{
  "schema": 1,
  "monitored": ["/"],
  "menu": {
    "items": [
      {
        "action": "copyPosixPath",
        "title": "复制路径",
        "icon": "doc.on.doc",
        "visibility": "requiresSelection"
      }
    ],
    "newFileTemplates": [
      { "name": "notes.md", "content": "# Notes\n", "icon": "doc.richtext" }
    ]
  }
}
```

- `action`：见下方动作列表。
- `title`：支持占位符 `{name}`、`{parent}`、`{path}`。
- `icon`：任意 [SF Symbols](https://developer.apple.com/sf-symbols/) 名称。
- `visibility`：`always` / `requiresSelection` / `backgroundOnly` / `foldersOnly` / `filesOnly`。
- `newFileTemplates`：子菜单里新建文件的模板，`content` 为初始内容。
- `terminal`：对 `openInTerminal` 和 `revealInTerminal` 生效，选择用哪个终端打开。值为预设名或 `cmd:` 自定义命令：

  | 预设 | 说明 |
  | --- | --- |
  | 省略 / `terminal` | 系统「终端」 |
  | `iterm2` | iTerm2 |
  | `ghostty` | Ghostty（`--working-directory`） |
  | `wezterm` | WezTerm（`start --cwd`） |
  | `kitty` / `alacritty` / `warp` / `hyper` | 各自对应的目录参数 |

  自定义：`"terminal": "cmd:open -a Warp --args --cwd {dir}"`，命令经 `sh -c` 执行，`{dir}` 替换为带引号的目录。未安装的预设会回退到系统「终端」。

  在 app 窗口里点选「在终端中打开」或「在终端中显示」，就能在下方设置区下拉选择终端，无需改文件。

- `editor`：对 `openInEditor` 生效，选择用哪个编辑器打开文件（省略时为 TextEdit）。

  | 值 | 说明 |
  | --- | --- |
  | 省略 / `textedit` | 文本编辑（TextEdit，`open -e`） |
  | `vscode` / `cursor` / `zed` / `sublime` / `bbedit` / `nova` / `xcode` / `intellij` / `pycharm` | 对应应用（需已安装，未安装则回退到 TextEdit） |
  | `app:/Applications/Foo.app` | 任意应用，按 bundle 路径 |
  | `cmd:code {file}` | 自定义命令，经 `sh -c` 执行，`{file}` / `{dir}` 替换为带引号的文件路径 / 所在目录 |

  在 app 窗口里点选「用编辑器打开」，即可在下方下拉选择编辑器，或点「选择其他应用…」从 `/Applications` 挑一个。

### 动作列表

`newFile`、`newFolder`、`copyPosixPath`、`copyFileUrl`、`copyRelativePath`、`copyFileNames`、`copyCdsnippet`、`openInTerminal`、`revealInTerminal`、`openInEditor`、`openWith`、`compressToZip`、`compressToTarGz`、`moveToTrash`、`showInNewWindow`、`showInfo`、`copyParentPath`、`openGitRepo`、`rename`、`quickLook`

## 命令行

```bash
ctsclick list-actions
ctsclick copy-path ~/Documents/a.txt      # 复制到剪贴板
ctsclick new-file ~/Desktop notes.md
ctsclick compress-zip a.txt b.txt
ctsclick show-config
```

## 测试

```bash
cargo test --workspace
```

- `core` 单元测试：动作 tag 往返、占位符替换、可见性过滤、序列化。
- `core` 集成测试：新建文件去重、压缩、相对路径、空选择处理。

## 开发时验证扩展

不必启用 Finder 扩展也能验证菜单构建：

```bash
./scripts/build.sh
# 用一个小程序 dlopen 扩展并调用 menuForMenuKind:，
# 检查类已注册、菜单项与 tag 正确
```

（见 `scripts/verify-extension.sh`。）

## 已知限制

- 仅支持 macOS。
- 菜单动作在扩展进程内执行；重操作（如压缩大目录）会占用扩展进程，建议后续改为 XPC 调用主 App。
- 未做本地化（界面文案当前为中英混合，可按需替换）。

## 许可证

MIT
