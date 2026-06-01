# Decoder Block —— 把 Attention 和 FFN 拼成一层

## 一句话

Decoder Block = **Attention（token 间通信）+ FFN（token 内部处理）**，每层前后都有归一化和残差连接。

## 代码回顾

```python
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
```

## 结构图

```
输入 x (B,T,dim)
  │
  ├──► RMSNorm ──► CausalAttention ──┐
  │                                   │
  └─────── 残差连接 (x + attn_out) ◄──┘
  │
  ├──► RMSNorm ──► SwiGLU FFN ───────┐
  │                                   │
  └─────── 残差连接 (x + ffn_out) ◄───┘
  │
  输出 (B,T,dim)
```

## 残差连接 —— 为什么是 `x + f(x)`？

如果没有残差连接，N 层堆叠后梯度要从最后一层传回第一层，路径太长导致梯度消失。

残差连接给梯度开了一条"高速公路"：

```
输入 → 处理 → + 输入 → 处理 → + 输入 → ...
         ↑                    ↑
     这条短路让梯度直接流回来
```

直观理解：每层只需要学习**输入和输出之间的差值（残差）**，而不是完整的映射。如果这层没有学到什么有用的变换，`f(x) ≈ 0`，信息照常传递。

## Pre-Norm 架构

原始 Transformer 是 Post-Norm（先 attention 再 norm），现代 LLM 全部用 **Pre-Norm**（先 norm 再 attention/ffn）：

```
# Post-Norm (原始)
out = LayerNorm(x + Attention(x))

# Pre-Norm (现代)
out = x + Attention(RMSNorm(x))
```

Pre-Norm 的梯度流更好，因为残差连接上的 `x` 没有被归一化过，梯度可以直接通过。

## 为什么多个 Block 堆叠？

一层 block 只能做一次 attention + 一次 ffn。堆 N 层意味着：
- 第 1 层：token 看相邻的几个词
- 第 2 层：token 可以看到相隔更远的词（因为第 1 层的输出已经带上了邻居的信息）
- 第 N 层：每个 token 理论上能看到**整个序列**的信息，经过多次 ffn 深度处理

堆叠层数 = 处理深度。DeepSeek V3 堆了 61 层，min 代码里给了 8 层（可配置）。

## 你该记住的

- Block = Norm → Attention → 残差 → Norm → FFN → 残差
- 输入输出形状不变：`(B, T, dim)` → `(B, T, dim)`
- N 个 block 一模一样地串起来
- Pre-Norm + 残差连接 = 梯度通畅，堆再深也不怕
