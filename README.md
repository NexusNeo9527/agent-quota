# Agent 额度 (Agent Quota)

一个纯 Rust 编写的轻量级 Windows 桌面悬浮窗，用于自动检测本机安装的多个 AI Coding Agent，识别各自的会员等级或计费模式，并分别查询剩余额度与账户余额。

![Application icon](assets/app-icon-preview.png)

## 特性

- **100% 纯 Rust**：基于 `Slint + winit + WinHTTP` 原生构建，无 Electron、Node.js、Python 或浏览器扩展依赖
- **多 Agent 自动检测与等级识别**：
  - **Codex**：识别 `Free` / `Go` / `Plus` / `Pro` / `Team` / `Enterprise` / `API`，订阅模式优先查询实时额度接口，失败时自动回退本地会话快照
  - **Claude Code**：识别 `Free` / `Pro` / `Max 5x` / `Max 20x` / `Team` / `Enterprise` / `API`，支持 OAuth 多窗口额度与过期提醒
  - **OpenCode**：识别本地配置的 API 服务商，自动查询 DeepSeek、OpenRouter、SiliconFlow、Moonshot 余额
  - **GitHub Copilot**：识别 `未订阅` / `Free` / `Pro` / `Pro+` / `Business` / `Enterprise`，查询高级请求、对话与补全额度
  - **Gemini CLI / Cursor**：检测本机登录状态与对应会员额度
- **简洁悬浮样式**：支持“全部总览”与单 Agent 详情标签页切换、置顶、拖拽、最小化、窗口位置记忆与 30 秒后台自动刷新

## 开发与构建

环境要求：Windows、Rust stable 工具链（`windows-gnu` 构建时需确保 `C:\msys64\mingw64\bin` 在 `PATH` 中；若仓库路径包含非 ASCII 字符，请设置纯 ASCII 的 `CARGO_TARGET_DIR`，`build.rs` 会自动处理链接库与图标嵌入）。

```powershell
# 若仓库路径含中文，建议先设置：
# $env:PATH = "C:\msys64\mingw64\bin;$env:PATH"
# $env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\Temp\agent-quota-target"

# 运行单元测试
cargo test

# 命令行探测当前本机 Agent 与额度（不启动窗口）
cargo run -- --probe

# 启动悬浮窗
cargo run

# 构建发布版可执行文件
cargo build --release
```

生成的可执行文件位于 `target\release\agent-quota.exe`。

## 隐私说明

程序仅在本地读取当前用户的 Agent 配置文件，并通过 Windows 原生 WinHTTP 直接请求对应官方余额/额度接口，所有凭据仅用于内存中的请求认证，不会上传或打印任何密钥与令牌。
