# Agent 额度

纯 Rust 编写的 Windows 桌面悬浮窗，自动检测本机 AI Coding Agent、识别会员等级并查询额度与余额。

![Application icon](assets/app-icon-preview.png)

## 支持的 Agent

- **Codex**：`Free` / `Go` / `Plus` / `Pro` / `Team` / `Enterprise` / `API`，实时额度接口 + 本地会话回退
- **Claude Code**：`Free` / `Pro` / `Max 5x` / `Max 20x` / `Team` / `Enterprise` / `API`，多窗口 OAuth 额度
- **Antigravity**：版本与账号状态检测（`个人` / `Workspace`）
- **OpenCode / Kilo Code**：DeepSeek、OpenRouter、SiliconFlow、Moonshot 余额查询
- **GitHub Copilot**：`未订阅` / `Free` / `Pro` / `Pro+` / `Business` / `Enterprise` 额度查询
- **OMP / Cursor / Trae / Gemini CLI / Windsurf / Kiro**：本地状态与配置识别

支持点击查看详情、筛选隐藏单个 Agent、只看实时额度、设置自动刷新频率（持久化至 `%LOCALAPPDATA%\AgentQuota\settings.json`）。

## 构建与运行

```powershell
# 若仓库路径含中文，windows-gnu 构建前请先设置：
# $env:PATH = "C:\msys64\mingw64\bin;$env:PATH"
# $env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\Temp\agent-quota-target"

cargo test
cargo run -- --probe
cargo build --release
```
