# Causal Multi-Head Attention —— Transformer 的核心

## 一句话

每个 token 看一遍它自己和它前面的所有 token，决定从**谁**那里收多少信息，然后加权求和。

## 直观类比

你读句子 "今天天气很好"：
- 读到"好"时，你想知道"什么好？" → 回头看"天气"→ 给"天气"高权重
- 但你**不能**看后面的词（比如后面的句子还没写出来）

Causal Attention = 只回头看，不往前看。

## 三步走

### 1. QKV 投影

```python
qkv = self.qkv(x).reshape(B, T, 3, H, head_dim).permute(2, 0, 3, 1, 4)
```

每个 token 的向量通过一个线性层生成三个角色：

| 角色 | 含义 | 类比 |
|------|------|------|
| **Q** (Query) | "我在找什么" | 你的问题 |
| **K** (Key) | "我有什么" | 别人的标签 |
| **V** (Value) | "我的内容" | 别人的回答 |

**形状追踪**：

```
输入 x: (B, T, dim) = (2, 32, 768)

self.qkv(x): (2, 32, 768*3) → (2, 32, 2304)
reshape:     (2, 32, 3, 12, 64)   ← 3 表示 Q/K/V, 12 是 head 数, 64 是 head_dim
permute:     (3, 2, 12, 32, 64)   ← 把 3(QKV) 提到最前
拆分:        q=(2,12,32,64), k=(2,12,32,64), v=(2,12,32,64)
```

关键理解：**Q、K、V 来自同一个输入**，只是经过了不同权重。

### 2. 注意力分数计算

```python
attn = (q @ k.transpose(-2, -1)) / math.sqrt(self.head_dim)
```

```
q: (B, H, T, head_dim) = (2, 12, 32, 64)
k: (B, H, T, head_dim) = (2, 12, 32, 64)

q @ k^T: (2, 12, 32, 64) @ (2, 12, 64, 32) → (2, 12, 32, 32)
```

`attn[i, h, t1, t2]` = 在第 h 个头上，第 t1 个 token 对第 t2 个 token 的"关注度"。

除以 `√head_dim`（64 的平方根 = 8）：

- dim 越大，点积的方差越大 → 数值大 → softmax 趋于 one-hot → 梯度消失
- 除 `√d` 把方差压回 1 附近，保持梯度流畅

### 3. Causal Mask

```python
mask = torch.triu(torch.full((T, T), float('-inf'), device=x.device), diagonal=1)
attn = attn + mask
attn = F.softmax(attn, dim=-1)
```

mask 矩阵（T=5 为例）：

```
位置    0     1     2     3     4
0  [  0.0, -inf, -inf, -inf, -inf ]    ← token0 只能看自己
1  [  0.0,  0.0, -inf, -inf, -inf ]    ← token1 可以看 0,1
2  [  0.0,  0.0,  0.0, -inf, -inf ]    ← token2 可以看 0,1,2
3  [  0.0,  0.0,  0.0,  0.0, -inf ]    ← token3 可以看 0,1,2,3
4  [  0.0,  0.0,  0.0,  0.0,  0.0 ]    ← token4 可以看 0,1,2,3,4
```

加 `-inf` → softmax 后变成 0（不看它）。**保证模型不会看到未来的 token。**

Softmax 后每行和为 1（概率分布）：

```
attn[i, h, t, :]  =  第 t 个 token 对其余 token 的注意力权重
                     [0.1, 0.3, 0.2, 0.1, 0.3]  ← 和为 1
```

### 4. 加权求和

```python
out = (attn @ v).transpose(1, 2).reshape(B, T, D)
```

```
attn: (2, 12, 32, 32)
v:    (2, 12, 32, 64)

attn @ v: (2, 12, 32, 64)    ← 每个位置的输出是 V 的加权和

transpose(1,2): (2, 32, 12, 64)
reshape:        (2, 32, 768)  ← 拼回原形状
```

### 5. 输出投影

```python
return self.o(out)  # Linear(768, 768)
```

多头输出拼回原维度后，再做一次线性变换，让不同头的信息混合。

## 完整流程图

```
输入 x (B,T,dim)
  │
  ├───► Q (B,H,T,head_dim)  ──┐
  ├───► K (B,H,T,head_dim)  ──┤
  └───► V (B,H,T,head_dim)  ──┤
                               │
                Q @ K^T / √d ──┤
                + causal mask  │
                softmax        │
                attention @ V ─┤
                               │
                reshape ───────┤
                linear_out ────┤
                               │
                out (B,T,dim) ◄┘
```

## Multi-Head 为什么有效？

12 个头允许模型同时关注**不同方面**：

- 头 1：关注语法依赖（比如动词和它的主语）
- 头 2：关注语义关系（比如代词指代谁）
- 头 3：关注位置关系（比如相邻词）

每个头独立做 attention，最后拼接。这比单头 768 维的 attention 更强，因为每个头可以专攻不同的模式。

## 你该记住的

- Q、K 算**谁关注谁**，V 是**被关注后传递的内容**
- 形状：`(B,T,dim)` → QKV 拆分 → `(B,H,T,head_dim)` → attention → `(B,T,dim)`
- Causal mask 保证**看不到未来**
- `√d` 缩放防止 softmax 过于尖锐
- 多个头并行计算，各自学不同的关注模式
