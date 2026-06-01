# RoPE —— 旋转位置编码

## 一句话

RoPE 通过旋转向量来表示 token 在序列中的位置——位置越远，旋转角度越大，Attention 自然能感知到"谁在前谁在后"。

## 为什么需要位置编码？

Self-Attention 本身是**位置无关**的：

```
"我 打 你"  → Attention 看到的是 {我, 打, 你} 的集合
"你 打 我"  → 同上！词换了位置但集合一样，Attention 分不出来
```

所以必须把"位置信息"注入到每个 token 的向量里。

## RoPE 的核心思想

不把位置编码**加到**向量上，而是**旋转**向量：

- 把每个 token 的向量看作一条"指针"
- 位置 p 的指针旋转 p·θ 度
- 两个 token 的注意力分数 = 它们指针的夹角

夹角越小 → 注意力越大；转角随距离线性增加。

### 直观类比

```
位置 0： →  (指向右)
位置 1： ↗  (顺时针转 45°)
位置 2： ↑  (再转 45°)
位置 3： ↖  (再转 45°)
   ...

→ 和 ↗ 夹角 45°  → 注意力中等
→ 和 ↖ 夹角 135° → 注意力小
```

位置越近，夹角越小，注意力自然越高。**不需要学，结构决定的。**

## 代码逐行拆解

```python
class RoPE(nn.Module):
    def __init__(self, head_dim, max_seq_len=4096, base=10000.0):
        super().__init__()
        inv_freq = 1.0 / (base ** (torch.arange(0, head_dim, 2).float() / head_dim))
        self.register_buffer("inv_freq", inv_freq)

    def forward(self, x, offset=0):
        B, H, T, D = x.shape
        t = torch.arange(T, device=x.device).float() + offset       # 位置索引 [0,1,2,...,T-1]
        freqs = t.unsqueeze(-1) @ self.inv_freq.unsqueeze(0)        # (T, D/2)
        cos = freqs.cos().repeat_interleave(2, dim=-1).unsqueeze(0).unsqueeze(0)
        sin = freqs.sin().repeat_interleave(2, dim=-1).unsqueeze(0).unsqueeze(0)
        x_rot = torch.stack([-x[..., 1::2], x[..., ::2]], dim=-1).flatten(-2)
        return x * cos + x_rot * sin
```

### 第一行：构建频率

```
inv_freq = 1.0 / (base ** (torch.arange(0, D, 2).float() / D))
```

`base=10000.0` 是超参数（和原始 Transformer 中的位置编码一致）。

`torch.arange(0, D, 2)` = `[0, 2, 4, 6, ..., D-2]`，即 0 到 dim 的偶数索引。

`inv_freq` 是一个长度为 `D/2` 的向量：
- 前半部分频率高（转得快）：编码**短距离**位置关系
- 后半部分频率低（转得慢）：编码**长距离**位置关系

```
D=4 时：
  inv_freq[0] = 1 / 10000^(0/4) = 1.0       (高频)
  inv_freq[1] = 1 / 10000^(2/4) = 1/100 = 0.01 (低频)
```

### 第二行：计算每个位置的角度

```
t = [0, 1, 2, ..., T-1]           # 位置 0,1,2,...,T-1
freqs = t @ inv_freq              # 每个位置在每对维度上的旋转角度
```

形状：`(T,)` @ `(D/2,)` → `(T, D/2)`

对于位置 p，freqs[p] 是一个 `D/2` 维的向量，表示该位置在每对维度上的旋转角度。

### 第三四行：cos 和 sin

```
cos = freqs.cos()    # 每个位置每对维度的 cos 值
sin = freqs.sin()    # 每个位置每对维度的 sin 值
```

`repeat_interleave(2)` 把 `(T, D/2)` 变为 `(T, D)`——每对维度重复两次，对应原始的 `(dim_0, dim_1)` 对。

`unsqueeze(0).unsqueeze(0)` 加 batch 和 head 维度 → `(1, 1, T, D)`。

### 第五行：旋转公式

```python
x_rot = torch.stack([-x[..., 1::2], x[..., ::2]], dim=-1).flatten(-2)
```

这就是二维旋转公式 `(x, y) → (-y, x)` 在高维上的推广：
- `x[..., 1::2]`：取所有奇数维 → 作为 `-y`
- `x[..., ::2]`：取所有偶数维 → 作为 `x`
- `stack + flatten` 恢复原形状

最后：
```python
return x * cos + x_rot * sin
```

即 **旋转变换**：`RoPE(x) = x·cos(θ) + rotate(x)·sin(θ)`

这正是 2D 旋转矩阵 `[[cosθ, -sinθ], [sinθ, cosθ]]` 的高维分块对角形式。

## 为什么 RoPE 比绝对位置编码好？

| 位置编码 | 缺点 |
|---------|------|
| 绝对位置（learned） | 训练时没见过超过 max_seq_len 的位置 → 外推差 |
| 绝对位置（sinusoidal） | 能外推，但没有相对位置信息 |
| RoPE | **天然编码相对位置**：Q·K^T 的点积只依赖于 |i-j| |

**关键性质**：RoPE 下相邻两个 token 的注意力分数只与它们的**距离**有关，与绝对位置无关。这叫**相对位置偏差**，对语言建模至关重要。

## 你该记住的

- RoPE = 旋转变换，不是加法
- 输入 `(B,H,T,D)`，输出 `(B,H,T,D)`，形状不变
- 无需学习参数（`inv_freq` 是 register_buffer，不参与梯度更新）
- 天然支持长序列外推（测试时 T > 训练时的 max_seq_len 也能工作）
