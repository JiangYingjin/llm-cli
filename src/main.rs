use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine;
use bytes::Bytes;
use clap::{ArgMatches, CommandFactory, FromArgMatches, Parser};
use http::{Method, Request, Uri};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::UnixStream;

// ═══════════════════════════════════════════
// CLI args
// ═══════════════════════════════════════════

#[derive(Parser, Debug)]
#[command(name = "llm", about = "UDS-only LLM CLI: pipe to local LLM over Unix socket")]
struct Args {
    /// 模型名（未指定且有 --output-image 时用默认图像模型，否则用默认文本模型）
    #[arg(short = 'm', long)]
    model: Option<String>,

    /// 从文件读 user 内容，可多次；图片扩展名自动作为附件；`-f -` 在此处插入 stdin
    #[arg(short = 'f', long)]
    prompt_file: Vec<PathBuf>,

    /// user prompt 片段，可多次；按命令行出现顺序与其他来源拼接
    #[arg(value_name = "PROMPT")]
    prompt: Vec<String>,

    /// 不读取管道 stdin（显式 `-f -` 也不读）
    #[arg(long)]
    no_stdin: bool,

    /// 系统消息，可多次
    #[arg(short = 's', long, default_values_t = Vec::<String>::new())]
    system: Vec<String>,

    /// 兼容 -S（等价于 -s）
    #[arg(short = 'S', hide(true), default_values_t = Vec::<String>::new())]
    s_compat: Vec<String>,

    /// 从文件读系统消息，可多次
    #[arg(long)]
    system_file: Vec<PathBuf>,

    /// 拼接在 user prompt 前
    #[arg(long)]
    prefix: Option<String>,

    /// 拼接在 user prompt 后
    #[arg(long)]
    suffix: Option<String>,

    /// 从文件读前缀
    #[arg(long)]
    prefix_file: Option<PathBuf>,

    /// 从文件读后缀
    #[arg(long)]
    suffix_file: Option<PathBuf>,

    /// 本地图片路径（可多次）
    #[arg(long)]
    image_file: Vec<PathBuf>,

    /// 远程图片 URL（可多次）
    #[arg(long)]
    image_url: Vec<String>,

    /// 保存生成的第一张图像到指定路径
    #[arg(long)]
    output_image: Option<PathBuf>,

    /// modalities 参数，逗号分隔
    #[arg(long)]
    modalities: Option<String>,

    /// Unix socket 路径（也可用 LLM_GATEWAY_SOCKET 环境变量设置）
    #[arg(long, env = "LLM_GATEWAY_SOCKET", default_value = "/run/llm-gateway.sock")]
    socket: PathBuf,

    /// API key（默认从 ~/.env 或环境变量读取）
    #[arg(long)]
    api_key: Option<String>,

    /// 请求超时秒数
    #[arg(short = 't', long, default_value = "120")]
    timeout: f64,

    /// 使用当前工作目录作为 agent workspace
    #[arg(long)]
    use_cwd: bool,

    /// 指定 agent workspace（优先于 --use-cwd）
    #[arg(long)]
    workspace: Option<String>,

    /// 会话 ID
    #[arg(long)]
    session_id: Option<String>,

    /// 指定 HOME 目录
    #[arg(long)]
    home: Option<String>,

    /// 输出请求信息到 stderr
    #[arg(short = 'v', long)]
    verbose: bool,

    /// 关闭流式输出
    #[arg(long)]
    no_stream: bool,

    /// reasoning.effort 取值：max/xhigh/high/medium/low/minimal/none（透传给 OpenRouter）
    #[arg(long)]
    reasoning_effort: Option<String>,
}

// ═══════════════════════════════════════════
// Request body types
// ═══════════════════════════════════════════

#[derive(Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<Message>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    modalities: Option<Vec<String>>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    extra: Option<ExtraBody>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum MessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Serialize)]
struct Message {
    role: String,
    content: MessageContent,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ContentPart {
    Text {
        r#type: String,
        text: String,
    },
    ImageUrl {
        r#type: String,
        image_url: ImageUrl,
    },
}

#[derive(Serialize)]
struct ImageUrl {
    url: String,
}

#[derive(Serialize)]
struct ExtraBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    home: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<serde_json::Value>,
}

// ═══════════════════════════════════════════
// SSE response chunk type
// ═══════════════════════════════════════════

#[derive(Deserialize, Debug)]
struct ChatChunk {
    choices: Vec<Choice>,
}

#[derive(Deserialize, Debug)]
struct Choice {
    delta: Delta,
    #[serde(default)]
    #[allow(dead_code)]
    finish_reason: Option<String>,
}

#[derive(Deserialize, Debug)]
struct Delta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    images: Option<Vec<ImageData>>,
}

#[derive(Deserialize, Debug)]
struct ImageData {
    #[serde(default)]
    image_url: Option<ImageUrlData>,
}

#[derive(Deserialize, Debug)]
struct ImageUrlData {
    #[serde(default)]
    url: Option<String>,
}

// ═══════════════════════════════════════════
// Non-streaming response type
// ═══════════════════════════════════════════

#[derive(Deserialize, Debug)]
struct ChatResponse {
    choices: Vec<ResponseChoice>,
}

#[derive(Deserialize, Debug)]
struct ResponseChoice {
    message: ResponseMessage,
}

#[derive(Deserialize, Debug)]
struct ResponseMessage {
    #[serde(default)]
    content: Option<String>,
}

// ═══════════════════════════════════════════
// .env loader (minimal, no deps)
// ═══════════════════════════════════════════

fn load_dotenv(path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(eq) = line.find('=') {
            let k = line[..eq].trim();
            let mut v = line[eq + 1..].trim();
            if (v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\''))
            {
                v = &v[1..v.len() - 1];
            }
            if !k.is_empty() && std::env::var(k).is_err() {
                std::env::set_var(k, v);
            }
        }
    }
}

fn get_api_key(args: &Args) -> String {
    if let Some(ref key) = args.api_key {
        return key.clone();
    }
    std::env::var("LLM_API_KEY")
        .or_else(|_| std::env::var("JYJ_API_KEY"))
        .or_else(|_| std::env::var("LLM_REQUEST_API_KEY"))
        .unwrap_or_else(|_| "sk-local".to_string())
}

/// 默认模型：图像生成用图像模型，否则用文本模型。
/// 这些名称是作者网关的别名示例，接入其它网关时用 `-m` 覆盖。
fn default_model(output_image: bool) -> &'static str {
    if output_image {
        "nano-banano-2"
    } else {
        "ds/flash:none"
    }
}

// ═══════════════════════════════════════════
// Image MIME helper
// ═══════════════════════════════════════════

fn image_mime_from_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("png") {
        Some("image/png")
    } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        Some("image/jpeg")
    } else if ext.eq_ignore_ascii_case("gif") {
        Some("image/gif")
    } else if ext.eq_ignore_ascii_case("webp") {
        Some("image/webp")
    } else if ext.eq_ignore_ascii_case("bmp") {
        Some("image/bmp")
    } else {
        None
    }
}

fn mime_from_ext(path: &Path) -> &str {
    image_mime_from_ext(path).unwrap_or("image/png")
}

fn image_content_part(path: &Path) -> Result<ContentPart> {
    let data = std::fs::read(path).with_context(|| format!("读取图片失败: {}", path.display()))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&data);
    let mime = mime_from_ext(path);
    Ok(ContentPart::ImageUrl {
        r#type: "image_url".to_string(),
        image_url: ImageUrl {
            url: format!("data:{};base64,{}", mime, b64),
        },
    })
}

fn text_content_part(text: String) -> ContentPart {
    ContentPart::Text {
        r#type: "text".to_string(),
        text,
    }
}

// ═══════════════════════════════════════════
// Broken-pipe-safe stdout writer
// ═══════════════════════════════════════════

fn write_out(s: &str) {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    if lock.write_all(s.as_bytes()).is_err() {
        // SIGPIPE or downstream closed
        std::process::exit(141);
    }
    if lock.flush().is_err() {
        std::process::exit(141);
    }
}

// 收集完整响应 body（非流式场景）
async fn collect_body(mut body: Incoming) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(frame_result) = body.frame().await {
        let frame = frame_result.context("读取响应 body 失败")?;
        if let Ok(data) = frame.into_data() {
            out.extend_from_slice(&data);
        }
    }
    Ok(out)
}

// ═══════════════════════════════════════════
// SSE stream parser (buffered)
// ═══════════════════════════════════════════

fn process_sse_chunk(
    buf: &mut Vec<u8>,
    chunk: &[u8],
    text_output: &mut String,
    image_output: &mut Option<PathBuf>,
    saved_image: &mut bool,
    had_reasoning: &mut bool,
    verbose: bool,
) -> Result<bool> {
    buf.extend_from_slice(chunk);

    loop {
        // Find \n\n (SSE event boundary)
        let dbl = (0..buf.len().saturating_sub(1)).find(|&i| buf[i] == b'\n' && buf[i + 1] == b'\n');
        let Some(end) = dbl else { break };

        let event_end = end;
        let mut pos = 0;
        while pos < event_end {
            // Find next \n within this event
            let nl = buf[pos..event_end]
                .iter()
                .position(|&b| b == b'\n')
                .unwrap_or(event_end - pos);
            let line = &buf[pos..pos + nl];

            if line.starts_with(b"data: ") {
                let data = &line[6..];
                if data == b"[DONE]" {
                    let consumed = end + 2;
                    buf.drain(..consumed);
                    return Ok(true); // done
                }
                // Parse JSON chunk
                if let Ok(chunk_data) = serde_json::from_slice::<ChatChunk>(data) {
                    if let Some(cho) = chunk_data.choices.first() {
                        if let Some(ref r) = cho.delta.reasoning {
                            if !*had_reasoning {
                                *had_reasoning = true;
                                if verbose {
                                    eprintln!("\n{}", "─".repeat(40));
                                    eprintln!("推理过程");
                                    eprintln!("{}", "─".repeat(40));
                                }
                            }
                            eprint!("{}", r);
                            io::stderr().flush().ok();
                        } else if *had_reasoning && cho.delta.content.is_some() {
                            // reasoning → content 切换时补齐间隔
                            eprintln!("\n");
                            *had_reasoning = false;
                            if verbose {
                                eprintln!("{}", "─".repeat(40));
                                eprintln!("响应正文");
                                eprintln!("{}", "─".repeat(40));
                            }
                        }
                        if let Some(ref c) = cho.delta.content {
                            text_output.push_str(c);
                        }
                        // Image output
                        if let Some(ref imgs) = cho.delta.images {
                            if !*saved_image {
                                if let Some(img) = imgs.first() {
                                    let url = img.image_url
                                        .as_ref()
                                        .and_then(|u| u.url.as_deref())
                                        .unwrap_or("");
                                    if url.starts_with("data:image") {
                                        let b64_part = url.split(',').nth(1).unwrap_or("");
                                        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(b64_part) {
                                            if let Some(ref path) = image_output {
                                                let _ = std::fs::write(path, decoded);
                                                *saved_image = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            pos += nl + 1;
        }

        let consumed = end + 2;
        buf.drain(..consumed);
    }

    Ok(false)
}

// ═══════════════════════════════════════════
// User prompt assembly
// ═══════════════════════════════════════════

enum MsgSource {
    Inline(String),
    File(PathBuf),
}

fn read_stdin_text() -> Result<String> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}

fn append_segment(out: &mut String, text: &str, is_inline: bool, prev_inline: &mut bool) {
    if text.trim().is_empty() {
        return;
    }
    if !out.is_empty() {
        if is_inline && *prev_inline {
            out.push(' ');
        } else {
            out.push_str("\n\n");
        }
    }
    out.push_str(text);
    *prev_inline = is_inline;
}

fn flush_text_part(parts: &mut Vec<ContentPart>, text: &mut String) {
    if !text.is_empty() {
        parts.push(text_content_part(std::mem::take(text)));
    }
}

fn prepend_text_part(parts: &mut Vec<ContentPart>, prefix: &str) {
    if prefix.is_empty() {
        return;
    }
    if let Some(ContentPart::Text { text, .. }) = parts.first_mut() {
        text.insert_str(0, prefix);
    } else {
        parts.insert(0, text_content_part(prefix.to_string()));
    }
}

fn append_text_part(parts: &mut Vec<ContentPart>, suffix: &str) {
    if suffix.is_empty() {
        return;
    }
    if let Some(ContentPart::Text { text, .. }) = parts.last_mut() {
        text.push_str(suffix);
    } else {
        parts.push(text_content_part(suffix.to_string()));
    }
}

fn build_user_content_parts(
    matches: &ArgMatches,
    args: &Args,
    prefix: &str,
    suffix: &str,
) -> Result<Vec<ContentPart>> {
    let inline_indices: Vec<usize> = matches
        .indices_of("prompt")
        .map(|indices| indices.collect())
        .unwrap_or_default();
    let file_indices: Vec<usize> = matches
        .indices_of("prompt_file")
        .map(|indices| indices.collect())
        .unwrap_or_default();

    let mut sources: Vec<(usize, MsgSource)> = Vec::new();
    for (value, index) in args.prompt.iter().zip(inline_indices) {
        sources.push((index, MsgSource::Inline(value.clone())));
    }
    for (path, index) in args.prompt_file.iter().zip(file_indices) {
        sources.push((index, MsgSource::File(path.clone())));
    }
    sources.sort_by_key(|(index, _)| *index);

    let mut parts = Vec::new();
    let mut text_buffer = String::new();
    let mut prev_inline = false;
    let mut explicit_stdin_used = false;

    for (_, source) in sources {
        match source {
            MsgSource::Inline(text) => {
                if text == "-" {
                    if !args.no_stdin && !explicit_stdin_used {
                        explicit_stdin_used = true;
                        let text = read_stdin_text()?;
                        append_segment(&mut text_buffer, &text, false, &mut prev_inline);
                    }
                } else {
                    append_segment(&mut text_buffer, &text, true, &mut prev_inline);
                }
            }
            MsgSource::File(path) => {
                if path == Path::new("-") {
                    if args.no_stdin || explicit_stdin_used {
                        continue;
                    } else {
                        explicit_stdin_used = true;
                        let text = read_stdin_text()?;
                        append_segment(&mut text_buffer, &text, false, &mut prev_inline);
                    }
                } else if image_mime_from_ext(&path).is_some() {
                    flush_text_part(&mut parts, &mut text_buffer);
                    parts.push(image_content_part(&path)?);
                    prev_inline = false;
                } else {
                    let text = std::fs::read_to_string(&path)
                        .with_context(|| format!("读取 prompt 文件失败: {}", path.display()))?;
                    append_segment(&mut text_buffer, &text, false, &mut prev_inline);
                }
            }
        }
    }

    if !args.no_stdin && !explicit_stdin_used && !io::stdin().is_terminal() {
        let text = read_stdin_text()?;
        append_segment(&mut text_buffer, &text, false, &mut prev_inline);
    }

    flush_text_part(&mut parts, &mut text_buffer);
    prepend_text_part(&mut parts, prefix);
    append_text_part(&mut parts, suffix);
    Ok(parts)
}

// ═══════════════════════════════════════════
// Main
// ═══════════════════════════════════════════

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    // Load ~/.env first (if HOME is set)
    if let Some(home) = home_dir() {
        load_dotenv(&home.join(".env"));
    }

    let matches = Args::command().get_matches();
    let mut args = match Args::from_arg_matches(&matches) {
        Ok(args) => args,
        Err(err) => err.exit(),
    };
    let api_key = get_api_key(&args);

    // Resolve model: explicit -m wins; otherwise use the default for text or image generation
    let model = args
        .model
        .clone()
        .unwrap_or_else(|| default_model(args.output_image.is_some()).to_string());

    // Prefix
    let mut prefix = String::new();
    if let Some(ref pf) = args.prefix_file {
        prefix.push_str(
            &std::fs::read_to_string(pf)
                .with_context(|| format!("读取 prefix 文件失败: {}", pf.display()))?,
        );
    }
    if let Some(ref p) = args.prefix {
        prefix.push_str(p);
    }

    // Suffix
    let mut suffix = String::new();
    if let Some(ref s) = args.suffix {
        suffix.push_str(s);
    }
    if let Some(ref sf) = args.suffix_file {
        suffix.push_str(
            &std::fs::read_to_string(sf)
                .with_context(|| format!("读取 suffix 文件失败: {}", sf.display()))?,
        );
    }

    // Prompt 文本与 -f 图片按 argv 顺序组装为同一条 user message 的 content parts。
    let mut user_parts = build_user_content_parts(&matches, &args, &prefix, &suffix)?;
    for img_path in &args.image_file {
        user_parts.push(image_content_part(img_path)?);
    }
    for url in &args.image_url {
        user_parts.push(ContentPart::ImageUrl {
            r#type: "image_url".to_string(),
            image_url: ImageUrl { url: url.clone() },
        });
    }

    let has_images = user_parts
        .iter()
        .any(|part| matches!(part, ContentPart::ImageUrl { .. }));
    let has_text = user_parts
        .iter()
        .any(|part| matches!(part, ContentPart::Text { text, .. } if !text.trim().is_empty()));
    if !has_text && !has_images {
        eprintln!("llm: user prompt 为空");
        std::process::exit(1);
    }

    // System messages
    let mut system_parts: Vec<String> = args.system.clone();
    system_parts.extend(args.s_compat.clone());
    for path in &args.system_file {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("读取 system 文件失败: {}", path.display()))?;
        system_parts.push(text);
    }
    let system_content: String = {
        let trimmed: Vec<&str> = system_parts.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        trimmed.join("\n\n")
    };

    // Build messages
    let mut messages = Vec::new();
    if !system_content.is_empty() {
        messages.push(Message {
            role: "system".to_string(),
            content: MessageContent::Text(system_content),
        });
    }

    // 一次 CLI 调用只发一条 user message；有图时 content 是按序排列的多模态 parts。
    if has_images {
        messages.push(Message {
            role: "user".to_string(),
            content: MessageContent::Parts(user_parts),
        });
    } else {
        let text = user_parts
            .into_iter()
            .filter_map(|part| match part {
                ContentPart::Text { text, .. } => Some(text),
                ContentPart::ImageUrl { .. } => None,
            })
            .collect::<String>();
        messages.push(Message {
            role: "user".to_string(),
            content: MessageContent::Text(text),
        });
    }

    // Modalities
    let modalities: Option<Vec<String>> = {
        let mut mods: Vec<String> = args
            .modalities
            .as_ref()
            .map(|m| m.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        if args.output_image.is_some() && !mods.iter().any(|m| m == "image") {
            mods.push("image".to_string());
        }
        if mods.is_empty() { None } else { Some(mods) }
    };

    // Extra body (for agent)
    let is_agent = model
        .split('/')
        .next_back()
        .map(|s| s.contains("agent"))
        .unwrap_or(false);
    let workspace = if args.workspace.is_some() {
        args.workspace.clone()
    } else if args.use_cwd && is_agent {
        Some(std::env::current_dir().ok().map(|p| p.to_string_lossy().to_string()).unwrap_or_default())
    } else {
        None
    };
    let reasoning = args.reasoning_effort.as_ref().map(|effort| json!({"effort": effort}));
    let extra = if workspace.is_some() || args.session_id.is_some() || (args.home.is_some() && is_agent) || reasoning.is_some() {
        Some(ExtraBody {
            workspace: workspace.clone(),
            session_id: args.session_id.clone(),
            home: args.home.as_ref().map(|h| {
                let p = Path::new(h);
                if p.is_absolute() {
                    h.clone()
                } else {
                    std::env::current_dir().ok().map(|cwd| cwd.join(h).to_string_lossy().to_string()).unwrap_or_default()
                }
            }),
            reasoning,
        })
    } else {
        None
    };

    // Verbose output (before moving values into ChatRequest)
    if args.verbose {
        eprintln!("llm: model={} socket={}", model, args.socket.display());
        eprintln!("llm: stream={}", !args.no_stream);
        if modalities.is_some() {
            eprintln!("llm: modalities={:?}", modalities);
        }
        if workspace.is_some() {
            eprintln!("llm: workspace={:?}", workspace);
        }
        if args.session_id.is_some() {
            eprintln!("llm: session_id={:?}", args.session_id);
        }
        if args.home.is_some() {
            eprintln!("llm: home={:?}", args.home);
        }
        if args.reasoning_effort.is_some() {
            eprintln!("llm: reasoning.effort={:?}", args.reasoning_effort);
        }
        eprintln!("llm: messages_len={}", messages.len());
    }

    let request = ChatRequest {
        model: model.clone(),
        messages,
        stream: !args.no_stream,
        modalities,
        extra,
    };

    // Build hyper HTTP/1.1 client over UDS
    if !args.socket.exists() {
        eprintln!("llm: Unix socket 不存在: {}", args.socket.display());
        std::process::exit(1);
    }

    let json_body = serde_json::to_string(&request).context("序列化请求体失败")?;

    if args.verbose {
        eprintln!("llm: request_body={}", &json_body[..json_body.len().min(2000)]);
    }

    // 连接 UDS
    let connect_fut = UnixStream::connect(args.socket.clone());
    let stream = tokio::time::timeout(Duration::from_secs_f64(args.timeout), connect_fut)
        .await
        .context("连接 Unix socket 超时")?
        .context("连接 Unix socket 失败")?;
    let io = TokioIo::new(stream);

    // HTTP/1.1 握手。read_buf_exact_size 控制读取粒度：reqwest/hyper 默认 read buffer
    // 会把网关连续发来的多个 SSE 事件合并成一个大 chunk（表现为一次性输出），
    // 这里精确到 256B 一读，保证真正的流式输出。
    let mut http1_builder = http1::Builder::new();
    http1_builder.read_buf_exact_size(Some(256));
    let (mut sender, conn) = http1_builder
        .handshake::<_, Full<Bytes>>(io)
        .await
        .context("HTTP 握手失败")?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let uri: Uri = "http://localhost/v1/chat/completions".parse().context("构造 URI 失败")?;
    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(json_body)))
        .context("构造请求失败")?;

    let send_fut = sender.send_request(req);
    let response = tokio::time::timeout(Duration::from_secs_f64(args.timeout), send_fut)
        .await
        .context("发送请求超时")?
        .context("发送请求失败")?;

    let status = response.status();
    if !status.is_success() {
        let body = collect_body(response.into_body()).await?;
        let body_text = String::from_utf8_lossy(&body).to_string();
        eprintln!("llm: HTTP {}: {}", status, body_text);
        std::process::exit(1);
    }

    // Handle response: stream (SSE) vs non-stream (JSON)
    if request.stream {
        // Stream via SSE：hyper body frame 逐块读取 + 立即输出
        let mut buf: Vec<u8> = Vec::new();
        let mut text_output = String::new();
        let mut saved_image = false;
        let mut had_reasoning = false;
        let verbose = args.verbose;

        let read_fut = async {
            let mut body = response.into_body();
            while let Some(frame_result) = body.frame().await {
                let frame = frame_result.context("读取响应流失败")?;
                let Ok(data) = frame.into_data() else { continue };
                let done = process_sse_chunk(
                    &mut buf,
                    &data,
                    &mut text_output,
                    &mut args.output_image,
                    &mut saved_image,
                    &mut had_reasoning,
                    verbose,
                )?;
                if done {
                    break;
                }
                // 立即输出，不攒缓冲 —— 保证流式可见
                if !text_output.is_empty() {
                    write_out(&text_output);
                    text_output.clear();
                }
            }
            anyhow::Ok(())
        };
        tokio::time::timeout(Duration::from_secs_f64(args.timeout), read_fut)
            .await
            .context("读取响应流超时")??;

        // reasoning 结尾无正文时的收尾
        if had_reasoning {
            eprintln!("\n");
        }

        // Handle image output
        if saved_image {
            if let Some(ref path) = args.output_image {
                if text_output.is_empty() {
                    write_out(&format!("{}", path.display()));
                } else {
                    write_out(&format!("\n{}", path.display()));
                }
            }
        }
    } else {
        // Non-streaming: parse full JSON response
        let body = collect_body(response.into_body()).await?;
        let body_text = String::from_utf8_lossy(&body).to_string();
        if let Ok(resp) = serde_json::from_str::<ChatResponse>(&body_text) {
            if let Some(content) = resp.choices.first().and_then(|c| c.message.content.as_deref()) {
                write_out(content);
            }
        } else {
            // Fallback: output raw (some endpoints return non-standard format)
            write_out(&body_text);
        }
    }

    write_out("\n");

    Ok(())
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_from_known_extensions() {
        assert_eq!(image_mime_from_ext(Path::new("a.PNG")), Some("image/png"));
        assert_eq!(image_mime_from_ext(Path::new("a.jpg")), Some("image/jpeg"));
        assert_eq!(image_mime_from_ext(Path::new("a.jpeg")), Some("image/jpeg"));
        assert_eq!(image_mime_from_ext(Path::new("a.gif")), Some("image/gif"));
        assert_eq!(image_mime_from_ext(Path::new("a.webp")), Some("image/webp"));
        assert_eq!(image_mime_from_ext(Path::new("a.bmp")), Some("image/bmp"));
        assert_eq!(image_mime_from_ext(Path::new("a.txt")), None);
        assert_eq!(image_mime_from_ext(Path::new("noext")), None);
    }

    #[test]
    fn append_segment_joins_blocks_and_inline_text() {
        let mut out = String::new();
        let mut prev_inline = false;

        append_segment(&mut out, "first", false, &mut prev_inline);
        assert_eq!(out, "first");

        // 空白片段被忽略
        append_segment(&mut out, "   ", true, &mut prev_inline);
        assert_eq!(out, "first");

        // 文件块后接内联文本：空行分隔
        append_segment(&mut out, "second", true, &mut prev_inline);
        assert_eq!(out, "first\n\nsecond");

        // 连续内联文本：空格分隔
        append_segment(&mut out, "third", true, &mut prev_inline);
        assert_eq!(out, "first\n\nsecond third");

        // 文件块：空行分隔
        append_segment(&mut out, "fourth", false, &mut prev_inline);
        assert_eq!(out, "first\n\nsecond third\n\nfourth");
    }

    #[test]
    fn prefix_and_suffix_attach_to_text_parts() {
        let mut parts = vec![text_content_part("body".to_string())];
        prepend_text_part(&mut parts, "pre: ");
        append_text_part(&mut parts, " :post");
        match &parts[0] {
            ContentPart::Text { text, .. } => assert_eq!(text, "pre: body :post"),
            _ => panic!("expected text part"),
        }
    }

    #[test]
    fn sse_parses_text_and_done() {
        let mut buf = Vec::new();
        let mut text = String::new();
        let mut image_output: Option<PathBuf> = None;
        let mut saved_image = false;
        let mut had_reasoning = false;

        let chunk = b"data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n\
                      data: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\n\
                      data: [DONE]\n\n";
        let done = process_sse_chunk(
            &mut buf,
            chunk,
            &mut text,
            &mut image_output,
            &mut saved_image,
            &mut had_reasoning,
            false,
        )
        .unwrap();

        assert!(done);
        assert_eq!(text, "hello world");
        assert!(buf.is_empty());
    }

    #[test]
    fn sse_handles_chunks_split_mid_event() {
        let mut buf = Vec::new();
        let mut text = String::new();
        let mut image_output: Option<PathBuf> = None;
        let mut saved_image = false;
        let mut had_reasoning = false;

        let first = b"data: {\"choices\":[{\"delta\":{\"con";
        let second = b"tent\":\"hi\"}}]}\n\ndata: [DONE]\n\n";

        let done = process_sse_chunk(
            &mut buf,
            first,
            &mut text,
            &mut image_output,
            &mut saved_image,
            &mut had_reasoning,
            false,
        )
        .unwrap();
        assert!(!done);
        assert!(text.is_empty());

        let done = process_sse_chunk(
            &mut buf,
            second,
            &mut text,
            &mut image_output,
            &mut saved_image,
            &mut had_reasoning,
            false,
        )
        .unwrap();
        assert!(done);
        assert_eq!(text, "hi");
    }

    #[test]
    fn default_model_follows_output_image() {
        assert_eq!(default_model(false), "ds/flash:none");
        assert_eq!(default_model(true), "nano-banano-2");
    }
}
