# 代码结构

## 📂 文件映射

| 文件 | 行数 | 职责 | 如果你要... |
|------|------|------|------------|
| `src/main.rs` | 全部源码（单文件）。CLI 参数 → user prompt 组装 → 请求构建 → UDS 发送 → SSE 解析 → 输出 | 改任何逻辑 |

---

## 🧠 关键函数指引

### `src/main.rs`

#### 数据模型（行 14–213）

| 类型 | 行号 | 用途 |
|------|------|------|
| `Args` (struct) | 14 | clap derive cli args，所有命令行参数 |
| `ChatRequest` (struct) | 106 | OpenAI chat completion 请求体 |
| `MessageContent` (enum) | 118 | 单条消息内容：纯文本 `Text(str)` 或图文 `Parts(vec)` |
| `ContentPart` (enum) | 130 | 消息内容组件：`Text{type,text}` 或 `ImageUrl{type,image_url}` |
| `ExtraBody` (struct) | 148 | agent mode 额外参数（workspace/session_id/home） |
| `ChatChunk` (struct) | 162 | SSE 流式响应片段，`choices[].delta.content` |
| `Delta` / `ImageData` | 175 | SSE delta 中的文本 + 图像内容 |
| `ChatResponse` (struct) | 199 | 非流式完整响应 |

**修改指引：**
- 新增 CLI 参数 → 改 `Args` 结构体，clap 自动生成 `--help`
- 改请求体字段 → 改 `ChatRequest` / `MessageContent` / `ContentPart`
- 改 SSE 解析逻辑 → 改 `Delta` / `ChatChunk` 响应类型

#### 辅助函数

| 函数 | 行号 | 签名 | 调用链 | 修改场景 |
|------|------|------|--------|----------|
| `load_dotenv` | 219 | `(path: &Path)` | `main() → home_or_root()` | 改 `.env` 文件格式/路径 |
| `get_api_key` | — | `(args: &Args) → String` | `main()` | 改 API key 优先级/默认值 |
| `build_user_content_parts` | `(&ArgMatches, &Args, prefix, suffix) → Result<Vec<ContentPart>>` | `main()` | 改 user message 来源、图片识别与顺序（位置参数 / 多个 -f / stdin） |
| `image_mime_from_ext` / `mime_from_ext` | — | `(path: &Path) → Option<&str>` / `&str` | `main()` → `ContentPart::ImageUrl` | 新增图片 MIME 类型或 `-f` 图片扩展名识别 |
| `write_out` | 269 | `(s: &str)` | `main()`, `process_sse_chunk()` | 改输出格式/缓冲策略 |
| `process_sse_chunk` | 285 | `(buf, chunk, text_out, img_out, saved) → Result<bool>` | `main()` | 改 SSE 解析逻辑、图像提取 |
| `home_or_root` | 631 | `() → String` | `main()` → `load_dotenv()` | 改用户 home 目录策略 |

#### `main()` — 入口（行 360）

完整执行链：

```
main()
  ├── load_dotenv(~/.env)                   行 362–363
  ├── Args::parse()                         行 365
  ├── 组装 user 内容 parts（位置参数/-f/stdin 按 argv 顺序；-f 图片成为 image_url part）
  ├── 拼 prefix + suffix 包装整条 user 消息
  ├── 拼 system messages（-S + --system-file）行 409–418
  ├── 构建 Message 数组                     行 421–466
  │   ├── 有 system → MessageContent::Text
  │   ├── 有图片  → MessageContent::Parts（同一 user message 内按序混排 text + image_url）
  │   └── 无图片  → MessageContent::Text
  ├── 构建 modalities ＋ extra_body         行 469–505
  ├── verbose 输出到 stderr                 行 508–524
  ├── 序列化 ChatRequest                    行 526–532
  ├── 检查 socket 存在                      行 535–538
  ├── 建 hyper HTTP/1.1 UDS client          行 540–600
  │   ├── tokio UnixStream 连接 + TokioIo
  │   └── http1::Builder::read_buf_exact_size(256)（真流式关键）
  ├── POST /v1/chat/completions over UDS    行 602–630
  ├── 检查 HTTP status                      行 632–640
  ├── 流式 → body.frame() 逐帧解析 + 立即输出  行 642–690
  │   ├── process_sse_chunk() 循环
  │   ├── 文本每帧即 write_out（无 1KB 攒缓冲）
  │   └── 图像写入文件 + 路径输出
  └── 非流式 → collect_body + 完整 JSON 解析  行 700–715
```

---

## 🔁 完整调用链

### 管道提问（流式）

```
echo 'hi' | llm -m jyj.cx/lite:or -v
  → main()
    → load_dotenv(~/.env)
    → Args::parse()
    → 读 stdin → "hi\n"
    → 构建 text-only Message
    → ChatRequest{model:"jyj.cx/lite:or", messages:[...], stream:true}
    → hyper HTTP/1.1 client (UDS=/run/llm-gateway.sock, read_buf_exact_size=256)
    → POST http://localhost/v1/chat/completions (UDS)
    → for frame in body.frame():
        → process_sse_chunk() → data: {...} → choices[0].delta.content
        → write_out() to stdout（每帧立即输出）
    → write_out("\n")
```

### 图文混合输入

```
echo '描述图片' | llm --image-file photo.png
  → 读图片 → base64 encode
  → MessageContent::Parts([
      Text{"type":"text","text":"描述图片"},
      ImageUrl{"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}
    ])
  → POST (same as above)
  → process_sse_chunk() → choices[0].delta.content + choices[0].delta.images

llm '描述图片' -f photo.png
  → 位置参数文本、-f 图片按 argv 顺序组成 content parts
  → 单条 role=user 消息，content=[text, image_url]
  → POST (same as above)
```

### 非流式

```
echo 'hi' | llm --no-stream
  → ChatRequest{..., stream:false}
  → 不进入 SSE 解析器
  → response.text() → serde_json::from_str<ChatResponse>
  → write_out(choices[0].message.content)
```

---

## 🧪 冒烟测试

```bash
# 基本提问
echo 'hi' | llm -m jyj.cx/lite:or
# → 应输出英文问候

# 系统消息
echo '苹果' | llm -m jyj.cx/lite:or -S '只输出一个词。'
# → 应输出"苹果"或"水果"等单次应答

# 从文件读 prompt
echo '请描述机器学习' > /tmp/test_prompt.txt
llm -m jyj.cx/lite:or -f /tmp/test_prompt.txt

# 图文输入（验证 base64 编码正确）
echo '这是什么颜色' | llm -m jyj.cx/lite:or --image-file /tmp/llm_test/test.png
# → 应输出"红色"

# 图像生成
echo '一只猫' | llm -m jyj.cx/gemini-flash-image --output-image /tmp/cat.png
# → 应输出文字+路径，/tmp/cat.png 应是有效 PNG

# SIGPIPE
echo '写一篇500字的文章' | llm -m jyj.cx/lite:or 2>/dev/null | head -c 50
# → exit 0，输出前50字符后静默退出

# 错误场景
echo '' | llm 2>&1 | grep -q 'user prompt 为空' && echo 'empty prompt handled'
llm --socket /tmp/nonexist 2>&1 | grep -q 'Unix socket 不存在' && echo 'missing socket handled'

# 非流式
echo 'hi' | llm -m jyj.cx/lite:or --no-stream
```

---

## 🔧 常见修改模式

### 新增 CLI 参数

1. 在 `Args` 结构体（行 14）中加字段 + clap attribute
2. 在 `main()` 对应位置使用该字段（拼请求体 / 控制行为）
3. 运行 `cargo build --release`，验证 `llm --help` 出现新参数

### 修改 SSE 解析逻辑

编辑 `process_sse_chunk()`（行 285）。当前已处理：
- `data: [DONE]` → 结束
- `choices[].delta.content` → 文本输出
- `choices[].delta.images[].image_url.url` → 图片保存

如需新增字段提取（如 token 用量、finish_reason），加对应 serde 结构体。

### 修改请求体格式

编辑 `ChatRequest` / `MessageContent` / `ContentPart` / `ExtraBody` 等 serde 结构体（行 106–213）。
注意 `#[serde(untagged)]` enum 和 `#[serde(flatten)]` 的序列化行为。

### 修改输出格式

编辑 `write_out()`（行 269）。当前约定：
- stdout = 仅模型 content
- stderr = 错误 + verbose 日志

### 切到 TCP 模式（不推荐）

如需要直连公网而非 UDS，把 `UnixStream::connect(socket)` 换成 `tokio::net::TcpStream::connect(addr)`，`TokioIo::new` 包装即可。注意需保持 `http1::Builder::read_buf_exact_size(256)` 以保留流式；HTTPS 需另加 TLS 依赖。
