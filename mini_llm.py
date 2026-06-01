import torch
import torch.nn as nn
import torch.nn.functional as F
import math

# ─── RMSNorm（几乎所有现代 LLM 都用它，比 LayerNorm 少去均值） ───
class RMSNorm(nn.Module):
    def __init__(self, dim, eps=1e-6):
        super().__init__()
        self.weight = nn.Parameter(torch.ones(dim))
        self.eps = eps

    def forward(self, x):
        rms = x.pow(2).mean(-1, keepdim=True).sqrt() + self.eps
        return x / rms * self.weight

# ─── RoPE（Rotary Position Embedding） ───
class RoPE(nn.Module):
    def __init__(self, head_dim, max_seq_len=4096, base=10000.0):
        super().__init__()
        inv_freq = 1.0 / (base ** (torch.arange(0, head_dim, 2).float() / head_dim))
        self.register_buffer("inv_freq", inv_freq)
        self.max_seq_len = max_seq_len

    def forward(self, x, offset=0):
        B, H, T, D = x.shape
        t = torch.arange(T, device=x.device).float() + offset
        freqs = t.unsqueeze(-1) @ self.inv_freq.unsqueeze(0)           # (T, D/2)
        cos = freqs.cos().repeat_interleave(2, dim=-1).unsqueeze(0).unsqueeze(0)  # (1,1,T,D)
        sin = freqs.sin().repeat_interleave(2, dim=-1).unsqueeze(0).unsqueeze(0)
        x_rot = torch.stack([-x[..., 1::2], x[..., ::2]], dim=-1).flatten(-2)
        return x * cos + x_rot * sin

# ─── Causal Multi-Head Attention ───
class CausalAttention(nn.Module):
    def __init__(self, dim, n_heads):
        super().__init__()
        self.n_heads = n_heads
        self.head_dim = dim // n_heads
        self.qkv = nn.Linear(dim, dim * 3, bias=False)
        self.o = nn.Linear(dim, dim, bias=False)
        self.rope = RoPE(self.head_dim)

    def forward(self, x):
        B, T, D = x.shape
        qkv = self.qkv(x).reshape(B, T, 3, self.n_heads, self.head_dim).permute(2, 0, 3, 1, 4)
        q, k, v = qkv[0], qkv[1], qkv[2]  # each: (B, H, T, head_dim)

        q = self.rope(q)
        k = self.rope(k)

        attn = (q @ k.transpose(-2, -1)) / math.sqrt(self.head_dim)
        mask = torch.triu(torch.full((T, T), float('-inf'), device=x.device), diagonal=1)
        attn = attn + mask
        attn = F.softmax(attn, dim=-1)

        out = (attn @ v).transpose(1, 2).reshape(B, T, D)
        return self.o(out)

# ─── SwiGLU FFN（当前主流，非 ReLU） ───
class SwiGLU(nn.Module):
    def __init__(self, dim, hidden_mult=8/3):
        super().__init__()
        hidden = int(dim * hidden_mult)
        self.w1 = nn.Linear(dim, hidden, bias=False)
        self.w2 = nn.Linear(hidden, dim, bias=False)
        self.w3 = nn.Linear(dim, hidden, bias=False)

    def forward(self, x):
        return self.w2(F.silu(self.w1(x)) * self.w3(x))

# ─── Transformer Decoder Block ───
class DecoderBlock(nn.Module):
    def __init__(self, dim, n_heads):
        super().__init__()
        self.attn_norm = RMSNorm(dim)
        self.attn = CausalAttention(dim, n_heads)
        self.ffn_norm = RMSNorm(dim)
        self.ffn = SwiGLU(dim)

    def forward(self, x):
        x = x + self.attn(self.attn_norm(x))
        x = x + self.ffn(self.ffn_norm(x))
        return x

# ─── Mini LLM ───
class MiniLLM(nn.Module):
    def __init__(self, vocab_size=129280, dim=768, n_layers=8, n_heads=12, max_seq_len=4096):
        super().__init__()
        self.token_embed = nn.Embedding(vocab_size, dim)
        self.blocks = nn.ModuleList([DecoderBlock(dim, n_heads) for _ in range(n_layers)])
        self.norm = RMSNorm(dim)
        self.lm_head = nn.Linear(dim, vocab_size, bias=False)
        # 权重共享：embed → head 参数绑定，节省显存
        self.token_embed.weight = self.lm_head.weight

    def forward(self, input_ids):
        B, T = input_ids.shape
        x = self.token_embed(input_ids)  # (B, T, dim)
        for block in self.blocks:
            x = block(x)
        x = self.norm(x)
        logits = self.lm_head(x)  # (B, T, vocab_size)
        return logits

    @torch.no_grad()
    def generate(self, input_ids, max_new_tokens=100, temperature=0.7, top_k=50):
        self.eval()
        for _ in range(max_new_tokens):
            logits = self.forward(input_ids[:, -4096:])  # 超出 max_seq_len 时截断
            logits = logits[:, -1, :]                     # 只取最后一个位置

            # Top-K 采样
            if top_k > 0:
                vals, _ = torch.topk(logits, top_k, dim=-1)
                logits[logits < vals[:, -1:]] = float('-inf')

            probs = F.softmax(logits / temperature, dim=-1)
            next_token = torch.multinomial(probs, num_samples=1)
            input_ids = torch.cat([input_ids, next_token], dim=-1)
        return input_ids


if __name__ == "__main__":
    # 一个极小实例用于验证前向和生成
    model = MiniLLM(vocab_size=4096, dim=256, n_layers=4, n_heads=4)
    total_params = sum(p.numel() for p in model.parameters())
    print(f"参数量: {total_params/1e6:.2f}M")

    # 测试前向
    x = torch.randint(0, 4096, (2, 32))
    logits = model(x)
    print(f"输入: (2, 32) → logits: {logits.shape}")  # (2, 32, 4096)

    # 测试生成
    prompt = torch.randint(0, 4096, (1, 8))
    out = model.generate(prompt, max_new_tokens=16, temperature=0.8)
    print(f"生成: {prompt.shape} → {out.shape}")
