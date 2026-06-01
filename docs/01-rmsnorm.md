# RMSNorm —— 现代 LLM 的归一化基石

## 一句话

RMSNorm 把每个 token 的向量"压"到相同量级，防止数值过大或过小。它是 LayerNorm 的简化版——去掉均值归零，只做方差归一化。

## 为什么需要归一化？

Transformer 里数据经过多层线性变换和激活函数后，向量的数值范围会漂移：

- 一些 token 的向量值变得很大 → softmax 趋于 one-hot → 梯度消失
- 另一些 token 的向量值变得很小 → 信息被淹没

归一化就是给每层的输出"调个头"，让数值回到稳定范围。

## RMSNorm vs LayerNorm

```
LayerNorm:   y = (x - μ) / √(σ² + ε) * w
RMSNorm:     y = x / √(mean(x²) + ε) * w
```

- LayerNorm：先减均值（中心化），再除标准差
- RMSNorm：**不**减均值，直接除 RMS（均方根）

去掉减均值后少算一次 mean + broadcast，约提速 5-10%。实验证明 RMS 归一化已经够用。

## 代码逐行拆解

```python
class RMSNorm(nn.Module):
    def __init__(self, dim, eps=1e-6):
        super().__init__()
        self.weight = nn.Parameter(torch.ones(dim))   # 可学习的缩放参数，初始全 1
        self.eps = eps                                  # 防除零的小常数

    def forward(self, x):
        rms = x.pow(2).mean(-1, keepdim=True).sqrt() + self.eps
        return x / rms * self.weight
```

### 形状追踪

假设输入 `x.shape = (B, T, dim)`，比如 `(2, 32, 768)`：

| 步骤 | 形状变化 | 语义 |
|------|---------|------|
| `x.pow(2)` | `(B,T,dim)` → `(B,T,dim)` | 每个元素平方 |
| `.mean(-1)` | `(B,T,dim)` → `(B,T,1)` | 沿最后一维(dim)求均值 |
| `keepdim=True` | — | 保持维度数不变，方便广播相除 |
| `.sqrt()` + ε | `(B,T,1)` → `(B,T,1)` | 开方得 RMS |
| `x / rms` | `(B,T,dim)` / `(B,T,1)` → `(B,T,dim)` | **关键**：广播相除 |
| `* self.weight` | `(B,T,dim)` * `(dim,)` → `(B,T,dim)` | 缩放每个通道 |

### 广播（broadcast）的理解

`(B,T,dim) / (B,T,1)` 为什么能算？

PyTorch 会自动把 `(B,T,1)` 沿最后一维**复制 dim 份**，变成 `(B,T,dim)`。语义上就是"每个 token 向量的所有元素除以同一个 RMS 值"。

### 为什么能提升训练稳定性？

假设某层输出是 `[100, -50, 30]`，RMS = 63.2。归一化后变成 `[1.58, -0.79, 0.47]`。数值范围从百量级回到了 1 左右，后续计算的梯度不会爆炸。

## 你该记住的

- RMSNorm = 只做归一化，不去均值
- 输入形状 `(B,T,dim)` 不变，输出形状还是 `(B,T,dim)`
- `weight` 是可学的，但初始化为 1（不影响训练早期）
- 现代 LLM 几乎全部用 RMSNorm，不再用 LayerNorm

## 如果你想验证

```python
x = torch.randn(2, 32, 768)
rms = RMSNorm(768)
y = rms(x)
print(y.std())  # 应该接近 1.0
```
