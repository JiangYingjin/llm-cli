# 命令参考

`llm` 为单命令工具（无子命令），通过参数控制行为。

## 使用方式

```bash
echo '<prompt>' | llm [options]
llm [options] <prompt>
llm [options] -f <prompt_file> [-f <more_prompt_file> ...]
```

## 参数

### 模型与端点

| 参数 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `-m` / `--model` | string | `ds/flash:none` | 模型名 |
| `--socket` | path | `/run/llm-gateway.sock` | Unix socket 路径；也可用 `LLM_GATEWAY_SOCKET` 设置 |
| `--api-key` | string | 见下方 | API key 认证 |
| `-t` / `--timeout` | float | `120` | 请求超时秒数 |

API key 优先级：`--api-key` > `LLM_API_KEY` (env) > `JYJ_API_KEY` (env) > `LLM_REQUEST_API_KEY` (env) > `sk-local`（默认）。后两个是旧版本兼容名。

### Prompt 输入

| 参数 | 类型 | 可多次 | 说明 |
|------|------|--------|------|
| (stdin) | — | ❌ | 管道输入，自动追加在显式来源之后；TTY 下不读取 |
| 位置参数 `<prompt>` | string | ✅ | 用户消息片段；连续位置参数用空格合并 |
| `-f` / `--prompt-file` | path | ✅ | 从文件读用户消息片段；PNG/JPEG/GIF/WebP/BMP 按图片附件读取 |
| `-f -` 或位置参数 `-` | — | ✅ | 在该位置插入 stdin |
| `--no-stdin` | bool | ❌ | 完全不读取 stdin（含 `-` 标记） |

**拼接顺序：** 位置参数与 `-f` 按**命令行出现顺序**累积；连续文本段之间按原规则用空格或 `\n\n` 连接。`-f` 图片会作为图片内容块插入该位置，图片前后的文本仍属于同一条 user 消息。未显式标记的管道 stdin 追加在最后。

```bash
llm "先读要求" -f spec.md -f data.txt      # 要求 → spec → data
llm -f part1.md "继续" -f part2.md         # part1 → 继续 → part2
llm -f instructions.txt -f screenshot.png "重点检查右下角" # 文本 → 图片 → 文本
cat extra.txt | llm -f base.md "补充"      # base → 补充 → extra
llm --no-stdin "只使用这条"                # 忽略管道输入
```

### 消息内容

| 参数 | 类型 | 可多次 | 说明 |
|------|------|--------|------|
| `-s` / `--system` | string | ✅ | 系统消息，多条自动拼接（兼容 `-S`） |
| `--system-file` | path | ✅ | 从文件读系统消息 |
| `--prefix` | string | ❌ | 拼接在 user prompt 前 |
| `--suffix` | string | ❌ | 拼接在 user prompt 后 |
| `--prefix-file` | path | ❌ | 从文件读前缀 |
| `--suffix-file` | path | ❌ | 从文件读后缀 |

拼接顺序：`prefix_file + prefix + [各 user 片段按 argv 顺序] + suffix + suffix_file`

多个 `-s`（或 `-S`）和 `--system-file` 按传入顺序用 `\n\n` 拼接成一条 system 消息。

### 图片输入

| 参数 | 类型 | 可多次 | 说明 |
|------|------|--------|------|
| `--image-file` | path | ✅ | 本地图片路径，自动 base64 嵌入 |
| `--image-url` | string | ✅ | 远程图片 URL |

`-f` 遇到 `.png`、`.jpg`、`.jpeg`、`.gif`、`.webp` 或 `.bmp` 文件时，会按图片附件读取并 base64 编码；扩展名大小写不敏感。其它 `-f` 文件仍按 UTF-8 文本读取。一次调用中的位置参数、文本文件和 `-f` 图片会序列化到**一条** `role: "user"` 消息中，并依次作为 `content` 数组里的文本/图片部分；这不是额外创建一条 user message。显式 `--image-file` / `--image-url` 仍追加在这些 prompt 内容之后。

有图片时 user message 变为 `content` 数组：
```json
[
  {"type": "text", "text": "<prompt>"},
  {"type": "image_url", "image_url": {"url": "data:image/png;base64,..."}},
  {"type": "image_url", "image_url": {"url": "https://..."}}
]
```

### 图片输出（图像生成）

| 参数 | 类型 | 说明 |
|------|------|------|
| `--output-image` | path | 保存生成的第一张图像 |
| `--modalities` | string | 逗号分隔的模态列表，如 `image,text`；传入 `--output-image` 时自动补 `image` |

输出格式：
- 纯图像模型（无文字）：`<path>\n`
- 图文模型：`<文字>\n<path>\n`

### Agent 模式参数（已弃用，保留兼容）

| 参数 | 类型 | 说明 |
|------|------|------|
| `--session-id` | string | 会话 ID |
| `--workspace` | path | 指定 agent workspace |
| `--use-cwd` | bool | 使用当前工作目录作为 workspace（`--workspace` 优先） |
| `--home` | path | 指定 HOME 目录 |

Agent 模式当前已弃用，这些参数保留但不再维护。

### 输出控制

| 参数 | 类型 | 说明 |
|------|------|------|
| `-v` / `--verbose` | bool | 将模型/请求信息输出到 stderr |
| `--no-stream` | bool | 关闭流式输出，等全部完成再输出 |

## 输出格式

### stdout

仅模型响应 content。无进度、无日志、无前缀后缀。

```
模型输出的文本内容...
```

有 `--output-image` 时：

```
文字描述内容...
/path/to/saved_image.png
```

纯图像生成模型（无文字）：
```
/path/to/saved_image.png
```

### stderr（仅 `-v` 时）

```
llm: model=flash socket=/run/llm-gateway.sock
llm: stream=true
llm: messages_len=1
llm: request_body={"model":"flash","messages":[...],"stream":true}
```

### 退出码

| 退出码 | 含义 |
|--------|------|
| 0 | 成功 |
| 1 | 错误（参数错误、请求失败、超时等） |
| 130 | KeyboardInterrupt（Ctrl+C） |
| 141 | 下游已关闭（SIGPIPE / `\| head`） |

## 示例

### 基本管道

```bash
echo '用一句话说什么是机器学习' | llm
echo '证明勾股定理' | llm -m think
```

### 系统消息 + 格式控制

```bash
echo '地球' | llm -S '只回答一个词'
echo '苹果' | llm -S '你是中文助手。' -S '只输出一个词。'
```

### 前缀/后缀

```bash
echo '苹果' | llm --prefix '用一句话说说' --suffix '（20字以内）'
echo '苹果' | llm --prefix-file /tmp/pre.txt --suffix-file /tmp/suf.txt
```

### 多文件上下文

```bash
llm -m think \
  --system-file spec.md \
  --system-file instructions.md \
  -f prompt.txt
```

### 图文输入

```bash
echo '描述这张图片' | llm --image-file photo.jpg
llm '描述这张图片' -f photo.jpg
llm -f prompt.txt -f a.png '再看这张' -f b.webp
echo '比较两张图' | llm --image-file a.png --image-file b.png
echo '描述这张图' | llm --image-url 'https://example.com/image.jpg'
```

### 图像生成

```bash
echo '一只红色小猫' | llm -m image-model --output-image /tmp/cat.png
echo '生成猫图并描述' | llm -m image-model --modalities image,text --output-image /tmp/cat.png
```

### 非流式

```bash
echo 'hi' | llm --no-stream
```

### 保存输出

```bash
echo '分析内容' | llm -m think | tee output.md
echo '第一问' | llm ... | tee -a results.md
echo '第二问' | llm ... | tee -a results.md
```
