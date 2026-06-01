# 推理与生成 —— 如何从模型得到回答

## 一句话

训练好的模型能输出每个 token 的 logits（词表大小的向量），推理就是把 logits 变成**下一个 token ID** 的采样过程，然后自回归重复。

## 自回归生成

生成就是不断重复：**看已有的 token → 预测下一个 → 拼上去 → 再看**

```
输入: "今天天气"

第1步: model("今天天气") → logits[:, -1] → softmax → 采样 → "很"
第2步: model("今天天气很") → logits[:, -1] → softmax → 采样 → "好"
第3步: model("今天天气很好") → logits[:, -1] → softmax → 采样 → "。"
第4步: model("今天天气很好。") → logits[:, -1] → softmax → 采样 → "<EOS>"
                                                                    ↑
                                                            遇到结束符，停止
```

## 从 logits 到 token —— 采样策略

模型输出的是一个 **129280 维的 logits 向量**，但直接取最大值（greedy）会导致回答单调重复。所以需要采样策略。

### Temperature 缩放

```python
probs = F.softmax(logits / temperature, dim=-1)
```

| temperature | 效果 |
|-------------|------|
| → 0 | softmax 趋于 one-hot → 近似 greedy，确定但无聊 |
| 1.0 | 标准 softmax，平衡 |
| → 大 | 分布变平滑 → 低概率 token 也有机会 → 输出多样但可能跑题 |

直观理解：temperature 让"候选概率分布"变平或变尖。

```
logits:       [ 1.0,  0.5,  0.1, -0.2, -1.0]
softmax(T=1): [0.33, 0.24, 0.16, 0.14, 0.13]   ← 有竞争
softmax(T=0.1): [1.0, 0.0, 0.0, 0.0, 0.0]       ← 只选赢家
softmax(T=2): [0.25, 0.22, 0.19, 0.19, 0.15]    ← 差距拉平
```

### Top-K 采样

```python
vals, _ = torch.topk(logits, top_k, dim=-1)
logits[logits < vals[:, -1:]] = float('-inf')
```

只保留概率最高的 K 个 token 做候选，其他的概率设为 0（概率质量重新分配）。

K=50 表示"只看前 50 个候选，其余的忽略"。这防止了非常离谱的低概率 token 被意外选中。

### 完整采样流程

```
logits: torch.Size([1, 129280])

1. Temperature 缩放: logits / 0.7 → 分布拉平
2. Top-K 截断: 只保留 top 50 → 其余置 -inf
3. Softmax: 得到概率分布
4. 采样: torch.multinomial(probs, 1) → 抽一个 token ID
```

## KV Cache 优化（进阶）

实际推理时，如果每次重算整个序列的 QKV 和 attention，每步计算量随序列长度线性增长：

```
第1步: 计算 "今天天气" 的所有 attention  (4 个 token)
第2步: 计算 "今天天气很" 的所有 attention  (5 个 token)
第3步: 计算 "今天天气很好" 的所有 attention  (6 个 token)
...
第N步: 计算 N+1 个 token 的 attention  → O(N²) → 越来越慢
```

但实际上，**新 token 只需要关心 K/V**：

```
第 N 步时:
  Q_new: (1, H, 1, head_dim)  ← 只有最后一个位置的 Q
  K_all: (1, H, N, head_dim)  ← 之前所有位置的 K（缓存）
  V_all: (1, H, N, head_dim)  ← 之前所有位置的 V（缓存）

  attn = Q_new @ K_all^T       ← 每次计算量恒定 O(N) 而不是 O(N²)
```

KV Cache 就是把前几个 token 算好的 K 和 V 存下来，每一步只需要计算**新 token 自己的 K、V**，拼上去即可。我们的 `generate()` 没有实现 KV Cache（为了保持代码最简），但生产模型一定会用。

## 你该记住的

- 自回归 = 每次生成一个 token，拼回输入，重复
- 只取 `logits[:, -1, :]` = 只关心预测的下一个 token
- Temperature 控制多样性
- Top-K 防止离谱输出
- KV Cache 是推理优化的核心（我们的代码没有实现，但你应该知道为什么需要它）
