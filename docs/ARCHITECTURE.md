# 架构说明

## 项目定位

将本地 llm-gateway 进程作为 LLM 代理网关的极简 CLI 客户端。通过 Unix socket 直连本机 llm-gateway，发送 OpenAI 兼容的 chat completion 请求，流式接收 SSE 响应并输出到 stdout。

**一句话：** 比 `curl https://lg.jyj.cx/v1/chat/completions` 更快、更轻、零网络开销的本地 LLM 管道 CLI。

## 设计原则

1. **UDS-only** — 绝不经过公网 TCP/TLS。所有请求通过 `/run/llm-gateway.sock` 直连 llm-gateway 进程
2. **管道友好** — 位置参数/多个 `-f`/stdin 进、stdout 出、stderr 打日志。一次请求 → 一次输出
3. **零运行时依赖** — 编译为单二进制，`scp` 即可部署
4. **fail-fast** — 默认不 fallback，出错立刻报 exit code + stderr 信息。`--allow-fallback` 原 Python 版有，但本工具不实现（UDS 失败应修 socket 而非回落）
5. **SIGPIPE 静默退出** — 下游关闭（`| head`）时不刷栈，exit 141

## 模块职责

```
~/proj/llm-cli/
├── Cargo.toml          # Rust 依赖 + 包定义（package name: llm-cli）
├── README.md           # 入口文档
├── docs/
│   ├── STRUCTURE.md    # 代码地图（Agent 首选）
│   ├── ARCHITECTURE.md # 本文件
│   └── COMMANDS.md     # 命令参考
└── src/
    └── main.rs         # 全部源码，单文件
```

### 模块间数据流

```
位置参数 / 多个 -f / stdin（按 argv 顺序拼接）
  │
  ▼
Args::command().get_matches() ─── CLAP 参数解析
  │
  ▼
拼 ChatRequest 体 ─── serde 序列化为 JSON
  │
  ▼
hyper HTTP/1.1 client (UDS, read_buf_exact_size=256) ─── HTTP POST over UDS
  │
  ├─── stream=true ─── SSE 逐 chunk 解析 ─── write_out() → stdout
  │                       │
  │                       └── delta.images → 保存到 --output-image
  │
  └─── stream=false ─── 完整 JSON 解析 ─── write_out() → stdout
```

### 与 llm-gateway 的关系

```
llm CLI                       llm-gateway (PM2: llm-gateway-blue/green)
  │                                │
  │  POST (UDS)                    │
  ├───────────────────────────────→│  /v1/chat/completions
  │ ←──────────────────────────────│  SSE stream / JSON
  │                                │
  │                                ├── 上游通道（ark / OpenRouter / Gemini /
  │                                │        DeepSeek 等，含 failover 与亲和）
  │                                │
  │                                └── /run/llm-gateway.sock (UDS)
```

`llm` 只做本地 UDS 转发，不做 LLM 调用。llm-gateway 负责路由到上游
（通道注册表、会话亲和、限速切换，见 llm-gateway 仓库的 PROP-* 与并发架构文档）。

## 设计决策

| 特性 | 方案 A（选用）| 方案 B | 理由 |
|------|-------------|--------|------|
| 传输方式 | Unix socket | TCP/HTTPS | 零网络开销，无 TLS 握手，微秒级连接 |
| 语言 | Rust | Python / Go | 单二进制、零依赖、亚毫秒启动 |
| 流式默认 | SSE 流式 | 非流式 | 即时可见，用户体验好 |
| API 兼容 | OpenAI chat completions | 自定义协议 | 通用性强，可直连任意兼容端点 |
| 错误处理 | fail-fast | fallback 链 | 简单确定，UDS 失败应修 socket 而非回落 |
| 输出格式 | stdout=content, stderr=log | 混输出 | 管道友好 |

## 架构决策记录

| 日期 | 决策 | 理由 |
|------|------|------|
| 2026-06-19 | 单文件 `main.rs`（非多模块） | 全部逻辑 ~600 行，单文件一目了然，拆分反增心智负担 |
| 2026-06-19 | 使用 `reqwest` 而非 `hyper` 直用 | reqwest 对 UDS、timeout、JSON body 有封装，开发效率高 |
| 2026-06-19 | 无 `--allow-fallback` | 本工具定位 UDS 唯一，无需回落公网 |
| 2026-06-19 | 无 daemon 模式 | 当前单次 CLI 足够，高并发场景再考虑 |
| 2026-06-19 | `content` 字段用 untagged enum | 兼容纯文本(String)与图文(Vec)两种 OpenAI 格式 |
| 2026-08-21 | 改用 `hyper` 直用（废弃 reqwest） | reqwest/hyper 默认 read buffer 会把网关连续 SSE 事件合并成大 chunk，`bytes_stream` 一次返回整块、表现为一次性输出；改用 `hyper` 底层 `http1::Builder::read_buf_exact_size(256)` + `body.frame()` 逐帧读取并立即 `write_out`，实现真流式 |

## 与上游系统的关系

```
┌─────────────────────┐
│    llm CLI          │ 单二进制，scp 部署
│    3.2MB            │
└────────┬────────────┘
         │ Unix socket
         ▼
┌─────────────────────┐
│  llm-gateway       │ 本地进程，PM2 管理
│  /v1/chat/...       │
└────────┬────────────┘
         │ HTTP (one-api / proxy)
         ▼
┌─────────────────────┐
│  LLM Provider       │ dj.jyj.cx / OpenRouter / etc.
│  (远端 API)          │
└─────────────────────┘
```

## 依赖

| 包 | 版本 | 用途 | 替代方案 |
|----|------|------|----------|
| clap | 4 | 参数解析 | 手写 arg parse（不可维护） |
| hyper | 1 | HTTP/1.1 客户端 + `read_buf_exact_size` 控制流式粒度 | reqwest（read buffer 聚合 SSE，非真流式） |
| hyper-util | 0.1 | `TokioIo` 适配 UDS | 手写 IO 适配 |
| http / http-body-util / bytes | 1 | Request 构造 + `Full` body + 帧读取 | 手写 HTTP |
| tokio | 1 | async runtime + UDS + timeout | sync 阻塞（无法流式） |
| serde / serde_json | 1 | JSON 序列化/反序列化 | 手写 JSON（不安全） |
| base64 | 0.22 | 图片 base64 编码 | 手写编码 |
| anyhow | 1 | 错误传播 | Box<dyn Error> |
