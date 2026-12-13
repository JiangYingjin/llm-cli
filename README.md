# llm-cli

[![CI](https://github.com/JiangYingjin/llm-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/JiangYingjin/llm-cli/actions/workflows/ci.yml)

管道友好的 LLM 命令行工具：把 OpenAI 兼容的 chat completion 请求通过 Unix socket 发给本地 LLM 网关，只把模型输出的 content 写到 stdout。适合用管道/重定向把 LLM 嵌进 shell 脚本流水线。

**主仓库：[gitea.jyj.cx/j/llm-cli](https://gitea.jyj.cx/j/llm-cli)** · 镜像：[github.com/JiangYingjin/llm-cli](https://github.com/JiangYingjin/llm-cli)

```
echo '用一句话解释什么是机器学习' | llm
```

## 特性

- **UDS 直连**：请求走 Unix socket，不经过公网 TCP/TLS，启动开销约 3ms
- **管道优先**：stdin / 位置参数 / 多个 `-f` 按命令行顺序拼成一条 user message；stdout 只有模型输出，日志和错误走 stderr
- **流式输出**：SSE 逐帧解析并立即写出，`| head` 时静默退出（exit 141）
- **多模态**：本地图片自动 base64 嵌入（`-f photo.png` 或 `--image-file`），支持 `--image-url`
- **图像生成**：`--output-image` 保存生成的第一张图并输出文件路径
- **单二进制**：零运行时依赖，`cargo build --release` 产物可直接拷贝到同架构机器

## 安装

### 前置条件

- Rust 工具链（构建时）
- Linux 或 macOS（Unix socket）
- 一个在本机 Unix socket 上提供 OpenAI 兼容 `/v1/chat/completions` 的网关（例如自建的 llm-gateway）

### 从源码构建

```bash
git clone https://gitea.jyj.cx/j/llm-cli.git
cd llm-cli
cargo build --release
install -m755 target/release/llm-cli ~/.local/bin/llm
```

或安装到 Cargo 的 bin 目录：

```bash
cargo install --path . --bin llm-cli
# 可执行文件名为 llm-cli，可按需重命名/建别名
```

产物是单文件二进制，无运行时依赖，可直接复制到其它同架构机器使用。

## 配置

| 配置项 | 来源 | 默认值 |
|--------|------|--------|
| Unix socket | `--socket` > `LLM_GATEWAY_SOCKET` | `/run/llm-gateway.sock` |
| API key | `--api-key` > `LLM_API_KEY` > `JYJ_API_KEY` > `LLM_REQUEST_API_KEY` | `sk-local` |
| 默认模型 | `-m` / `--model` | `ds/flash:none`（有 `--output-image` 时为 `nano-banano-2`） |
| 超时 | `-t` / `--timeout` | `120` 秒 |

- `LLM_GATEWAY_SOCKET` 适合把 socket 路径写进 shell 配置，免去每次传 `--socket`。
- `JYJ_API_KEY` / `LLM_REQUEST_API_KEY` 是旧版本兼容的环境变量名，新配置建议用 `LLM_API_KEY`。
- 启动时会尝试加载 `$HOME/.env`（`KEY=VALUE` 格式，不覆盖已存在的环境变量）。
- 默认模型名是作者网关的别名示例；接入其它网关时请用 `-m` 指定实际模型名。

## 快速开始

```bash
# 最简单的管道提问
echo '用一句话说什么是机器学习' | llm

# 指定模型
echo '证明勾股定理' | llm -m think

# 系统消息 + 前缀/后缀
echo '地球' | llm -s '只回答一个词' --prefix '同义词：'

# 从文件读 prompt（可多个）
llm -f prompt.txt
llm -f part1.md "继续" -f part2.md

# 位置参数 + 文件 + 管道混排（按命令行顺序拼接）
llm "先读这条要求" -f spec.md -f data.txt
cat extra.txt | llm -f base.md "补充"

# 自定义 socket 路径
LLM_GATEWAY_SOCKET=/run/my-gateway.sock llm '你好'
llm --socket /run/my-gateway.sock '你好'

# 图文混合输入
echo '描述这张图片' | llm --image-file photo.png
llm '描述这张图片' -f photo.png
llm -f instructions.txt -f screenshot.png '重点检查右下角'

# 图像生成
echo '一只猫' | llm -m gemini-flash-image --output-image /tmp/cat.png

# 管道到 tee 保存
echo '分析内容' | llm -m think | tee output.md
```

## 故障排除

| 现象 | 原因 | 解决 |
|------|------|------|
| `llm: Unix socket 不存在` | 网关未运行或路径不对 | 检查 socket 是否存在，用 `--socket` 或 `LLM_GATEWAY_SOCKET` 指定 |
| `llm: user prompt 为空` | 未提供位置参数、`-f` 或管道 stdin | 传入 prompt、用 `-f` 或管道输入 |
| `llm: HTTP 4xx/5xx` | 上游报错 | 加 `-v` 看请求体和错误详情；确认 API key 与模型名 |
| `operation timed out` | 上游响应超时 | 增大 `-t` 值 |
| Broken pipe 无报错（exit 141）| 下游已关闭（如 `\| head`）| 正常行为 |

## 依赖

| 依赖 | 用途 |
|------|------|
| clap 4 | 参数解析（含环境变量默认值） |
| tokio 1 | async runtime、UDS 连接、超时 |
| hyper 1 / hyper-util 0.1 | HTTP/1.1 client over UDS，控制读取粒度保证真流式 |
| http 1 / http-body-util 0.1 / bytes 1 | 请求构造与响应帧读取 |
| serde 1 / serde_json 1 | JSON 序列化/反序列化 |
| base64 0.22 | 图片 base64 编码 |
| anyhow 1 | 错误处理 |

## 技术文档

| 文档 | 定位 |
|------|------|
| [docs/STRUCTURE.md](docs/STRUCTURE.md) | 代码地图 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 架构设计与决策 |
| [docs/COMMANDS.md](docs/COMMANDS.md) | 命令完整参考 |

## 与早期 Python 版本的关系

`llm-cli` 是作者早期 Python 版 `llm_request.py` 的 Rust 重写，功能等价并额外支持 `--no-stream`。性能差异主要来自启动开销：

| 指标 | Rust `llm` | Python 版 |
|------|-----------|-----------|
| user CPU | ~0.002s | ~1.02s |
| sys CPU | ~0.001s | ~0.11s |
| 冷启动 | ~3ms | ~400ms |
| 产物 | 单文件二进制 | 依赖 Python 与多个 pip 包 |

## License

[MIT](LICENSE)
