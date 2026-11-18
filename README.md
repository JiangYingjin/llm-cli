# llm-cli

UDS-only LLM CLI 工具。将本地 llm-gateway 作为 LLM 代理网关，通过 Unix socket 发送 OpenAI 兼容的 chat completion 请求，只输出 content 到 stdout，适合管道/重定向形成脚本 LLM 流水线。

## 安装

### 前置条件

- Linux（编译产物为 ELF x86-64）
- 运行中的 llm-gateway（提供 `/run/llm-gateway.sock`）

### 安装

```bash
# 从源码构建（Cargo 产物名为 llm-cli）
cd ~/proj/llm-cli
cargo build --release
cp target/release/llm-cli ~/.local/bin/llm

# 或 scp 到同架构机器（零依赖）
scp target/release/llm-cli user@host:~/.local/bin/llm
```

## 依赖

| 依赖 | 类型 | 用途 |
|------|------|------|
| clap 4 | Rust crate | 参数解析 |
| reqwest 0.12 | Rust crate | HTTP 客户端（UDS 传输） |
| tokio 1 | Rust crate | async runtime |
| futures-util 0.3 | Rust crate | 流式 SSE 读取 |
| serde 1 / serde_json 1 | Rust crate | JSON 序列化/反序列化 |
| base64 0.22 | Rust crate | 图片 base64 编码 |
| anyhow 1 | Rust crate | 错误处理 |

不包括 Rust toolchain 时，产物是**单二进制 3.2MB**，零运行时依赖。

## 配置

| 配置项 | 来源 | 默认值 |
|--------|------|--------|
| API key | `--api-key` > `JYJ_API_KEY` > `LLM_REQUEST_API_KEY` > 默认 | `sk-jiangyj` |
| Unix socket | `--socket` | `/run/llm-gateway.sock` |
| 默认模型 | `-m` / `LLM_REQUEST_MODEL` | `ds/flash:none` |
| 超时 | `-t` / `LLM_REQUEST_TIMEOUT` | `120` 秒 |

`~/.env` 在启动时自动加载（PATH 格式 `KEY=VALUE`，不覆盖已有环境变量）。

## 快速开始

```bash
# 最简单的管道提问
echo '用一句话说什么是机器学习' | llm

# 指定模型
echo '证明勾股定理' | llm -m think

# 系统消息 + 前缀/后缀
echo '地球' | llm -S '只回答一个词' --prefix '同义词：'

# 从文件读 prompt（可多个）
llm -f prompt.txt
llm -f part1.md "继续" -f part2.md

# 位置参数 + 文件 + 管道混排（按命令行顺序拼接）
llm "先读这条要求" -f spec.md -f data.txt
cat extra.txt | llm -f base.md "补充"

# 图文混合输入
echo '描述这张图片' | llm --image-file photo.png
llm '描述这张图片' -f photo.png
llm -f instructions.txt -f screenshot.png '重点检查右下角'

# 图像生成
echo '一只猫' | llm -m gemini-flash-image --output-image /tmp/cat.png

# 管道到 tee 保存
echo '分析内容' | llm -m think:or | tee output.md
```

## 故障排除

| 现象 | 原因 | 解决 |
|------|------|------|
| `llm: Unix socket 不存在` | llm-gateway 未运行 | 检查 `/run/llm-gateway.sock` 是否存在 |
| `llm: user prompt 为空` | 未提供位置参数、`-f` 或管道 stdin | 传入 prompt、用 `-f` 或管道输入 |
| `llm: HTTP 4xx/5xx` | 上游报错 | 加 `-v` 看请求体和错误详情 |
| `operation timed out` | 上游响应超时 | 增大 `-t` 值 |
| Broken pipe 无报错（exit 141）| 下游已关闭（如 `\| head`）| 正常行为 |

## 技术文档

| 文档 | 定位 |
|------|------|
| [docs/STRUCTURE.md](docs/STRUCTURE.md) | 代码地图（给 Agent 的首选文档） |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 架构设计与决策 |
| [docs/COMMANDS.md](docs/COMMANDS.md) | 命令完整参考 |

## 与 Python llm_request.py 的关系

`llm-cli` 是 `~/.cursor/scripts/llm_request.py` 的 Rust 重写版本，功能完全等价，额外支持 `--no-stream`（非流式响应）。性能差异体现在启动开销：

| 指标 | Rust `llm` | Python `llm_request.py` |
|------|-----------|------------------------|
| user CPU | ~0.002s | ~1.02s |
| sys CPU | ~0.001s | ~0.11s |
| 冷启动 | ~3ms | ~400ms |
| 二进制 | 3.2MB 单文件 | 依赖 Python + 5 个 pip 包 |
