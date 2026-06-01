# SwiGLU FFN —— 现代 LLM 的前馈网络

## 一句话

Attention 负责让 token **互相通信**，FFN 负责**处理每个 token 自己的信息**：对它做一次非线性变换，提取更高层的特征。

## FFN 的演变

| 阶段 | 公式 | 模型代表 |
|------|------|---------|
| ReLU FFN (原始) | `ReLU(xW₁)W₂` | Transformer (2017) |
| GeLU FFN | `GeLU(xW₁)W₂` | BERT, GPT-2/3 |
| **SwiGLU** (当前) | `SiLU(xW₁) ⊙ (xW₃) W₂` | **几乎所有现代 LLM** |

## SwiGLU 公式

```python
def forward(self, x):
    return self.w2(F.silu(self.w1(x)) * self.w3(x))
```

三个线性层，不再是一个：

```
   ┌───► w1 ──► SiLU ──┐
   │                    │
 x ┤               (*) ──► w2 ──► out
   │                    │
   └───► w3 ────────────┘
```

- `w1` 和 `w3`：把 dim 投影到更大的 hidden_dim（通常是 8/3 × dim）
- `SiLU(w1(x)) × w3(x)`：逐元素相乘，是"门控机制"——选择哪些信息通过
- `w2`：投影回 dim

### SwiLU 激活函数

```
SiLU(x) = x × sigmoid(x)
```

比 ReLU 平滑（没有"拐点"），比 GeLU 计算快（没有 erf 函数）。

## 为什么需要 FFN？

Attention 做的事情是 **加权求和**——把其他 token 的信息混合过来。这是线性操作。

但如果只有 Attention，多层堆叠后仍然是线性的，表达能力有限。FFN 在 Attention 之后加入**非线性变换**：
- 把向量投影到更高维空间（扩大容量）
- 用门控选择哪些信号保留
- 再投影回原维度

这给模型提供了"思考"的能力。

## 你该记住的

- FFN 是**每个 token 独立做的**，token 之间不通信
- SwiGLU = 三个线性层 + 门控 + SiLU
- hidden_dim 通常比 dim 大（约 2.7 倍，即 8/3 倍）
- 输入输出形状都是 `(B, T, dim)`
