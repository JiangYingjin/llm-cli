# MiniLLM —— 从 Embedding 到 Logits 的整体流程

## 一句话

MiniLLM = Embedding → N × DecoderBlock → Norm → LM Head，把 token ID 序列映射成下一个 token 的概率分布。

## 代码回顾

```python
class MiniLLM(nn.Module):
    def __init__(self, vocab_size=129280, dim=768, n_layers=8, n_heads=12, max_seq_len=4096):
        super().__init__()
        self.token_embed = nn.Embedding(vocab_size, dim)
        self.blocks = nn.ModuleList([DecoderBlock(dim, n_heads) for _ in range(n_layers)])
        self.norm = RMSNorm(dim)
        self.lm_head = nn.Linear(dim, vocab_size, bias=False)
        self.token_embed.weight = self.lm_head.weight  # 权重绑定

    def forward(self, input_ids):
        x = self.token_embed(input_ids)
        for block in self.blocks:
            x = block(x)
        x = self.norm(x)
        logits = self.lm_head(x)
        return logits
```

## 完整前向流程

```
input_ids: [125, 89, 33, 720, 41]    ← 5 个 token ID（整数）

     │
     ▼  nn.Embedding(vocab_size=129280, dim=768)
     │  查表：每个 ID 取一行，形状从 (B,T) → (B,T,768)
     │
隐藏状态:  (B=1, T=5, dim=768)     ← 每个 token 变成一个 768 维向量
     │
     │  for block in blocks:
     │    block 1: RMSNorm → Attention → 残差 → RMSNorm → FFN → 残差
     │    block 2: RMSNorm → Attention → 残差 → RMSNorm → FFN → 残差
     │    ...
     │    block 8: 同上
     │
隐藏状态:  (B=1, T=5, dim=768)     ← 形状不变，值已经被 8 层处理过
     │
     ▼  RMSNorm(dim)
     │
     │
     ▼  nn.Linear(768, 129280)    ← LM Head
     │
logits:     (B=1, T=5, vocab_size=129280)
     │
     │  只取最后一个位置: logits[:, -1, :] → (1, 129280)
     │  做 softmax → 概率分布
     │ 采样 → 下一个 token ID
     │
next_id: [42]
     │
     ▼  拼到输入后面，重复
new_input: [125, 89, 33, 720, 41, 42]
```

## 权重绑定

```python
self.token_embed.weight = self.lm_head.weight
```

Embedding 层和 LM Head 层共享同一个权重矩阵。原因是：Embedding 把 token ID 变成向量，LM Head 把向量变成 token ID 的分数——两者是**逆操作**，共享权重可以减半这个巨大矩阵的参数量。

对 `vocab_size=129280, dim=768`，这省了：

```
129280 × 768 × 2 = 198M 参数 → 129280 × 768 = 99M 参数
节省了 99M 个参数（约 200MB）
```

## 为什么只需要因果语言模型的损失？

这个架构只有 Decoder 没有 Encoder，因为它是一个**自回归语言模型**：用前 t-1 个 token 预测第 t 个 token。每个位置的输出只看到它和它前面的 token（causal mask），所以自然的训练目标就是"下一个 token 预测"。

训练时对 `logits[:, :-1]` 和 `input_ids[:, 1:]` 算交叉熵——预测的恰好是"下一个 ID 是什么"。

## 你该记住的

- 整体形状流：`(B,T)` → Embed → `(B,T,dim)` → N×Block → `(B,T,dim)` → LM Head → `(B,T,vocab_size)`
- 只有 Decoder（没有 Encoder），自回归生成
- Embedding 和 LM Head 共享权重
- N×Block 堆叠 = 深度处理
