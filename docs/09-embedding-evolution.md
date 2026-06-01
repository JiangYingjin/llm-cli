# Token Embedding 的演进与前沿

## 注意分清两个"Embedding"

这个领域有两个同名但不同的东西，很多人搞混：

| 名称 | 位置 | 用途 | 训练方式 |
|------|------|------|---------|
| **Token Embedding** 表 | LLM 第一层 `nn.Embedding(vocab, dim)` | 把 token ID 变成向量 | **随 LLM 一起端到端训练** |
| **Text Embedding 模型** | 独立模型（如 text-embedding-3-large） | 把一段文本变成向量，用于检索/RAG | 独立训练，在 MTEB 上评测 |

---

## 一、Token Embedding 的学术起源

Token Embedding 表本身并不基于某个单独的论文——它就是 `nn.Embedding` 查表，梯度通过反向传播更新。但它的核心思想来自三篇奠基性论文：

### Word2Vec (Mikolov et al., 2013)

```
CBOW:  上下文词 → 预测中心词
Skip-gram: 中心词 → 预测上下文词
```

首次证明了**用神经网络从大量文本中学习高质量词向量**是可行的，且向量空间具有代数性质：

```
vector("king") - vector("man") + vector("woman") ≈ vector("queen")
```

### GloVe (Pennington, Socher, Manning, 2014)

```
损失 = 最小化 (词i与词j的共现次数对数 - 两个向量内积)²
```

Word2Vec 只看局部窗口，GloVe 利用整个语料的**全局共现矩阵**，生成的向量更稳定。

### FastText (Bojanowski et al., 2017)

```
每个词 = 它的字符 n-gram 向量的平均
```

解决了 OOV（词表外词）问题——没见过的词也能拼出向量。更重要的贡献：引入了**子词信息**。

### 现代 LLM 的做法

这些论文之后，LLM 的 Token Embedding 训练方式变成了更简单的方案：

**不再单独训 embedding，整个模型一起端到端训**：

```
input_ids → Embedding 表查向量 → N×Decoder → LM Head → logits
                                          ↑
                            整个过程的梯度回传到 Embedding 表
```

Embedding 表只是整个反向传播中的一层参数，和 Attention、FFN 的权重同时更新。你不需要为"训练 embedding"单独做什么——前向传播的最后一层 LM Head（同样是这张表）算交叉熵损失，梯度自然会更新它。

---

## 二、"Text Embedding"（独立的 embedding 模型）

你搜索时更常看到的"最先进的 embedding"其实是指这个——把文本变成向量的独立模型，用于检索、RAG、相似度计算。

### MTEB 2026 年 5 月排行榜

| 排名 | 模型 | 分数 | 类型 | 维度 | 特点 |
|------|------|------|------|------|------|
| 1 | Qwen3-Embedding-8B | 70.6 | 开源 (Apache 2.0) | 4096 | 通用最强，可自托管 |
| 2 | Gemini Embedding 002 | 68.3 | API (Google) | 3072 | 多模态，检索最强 |
| 3 | NV-Embed-v2 | 67.5 | 开源 (NVIDIA) | 4096 | 基于 Llama-3.1-8B |
| 4 | Voyage-4-large | 66.8 | API (Voyage) | 2048 | MoE 架构，共享向量空间 |
| 5 | Cohere Embed v4 | 65.2 | API | 1536 | 原生多模态（文本+图片） |
| 6 | text-embedding-3-large | 64.6 | API (OpenAI) | 3072 | 生态最成熟，但两年未更新 |

### 选型建议

| 场景 | 推荐 |
|------|------|
| 自托管、最好的效果 | Qwen3-Embedding-8B |
| 调用 API、性价比最高 | Gemini Embedding |
| 多语言 | BGE-M3 或 Cohere v4 |
| 混合文本+图片检索 | Cohere Embed v4 |
| 代码搜索 | Voyage-code-3 |

### Matryoshka 维度截断

几乎所有前沿模型都支持 Matryoshka 表示学习——高维向量的前 N 维包含最重要的语义信息，可以截断到更小维度：

```
Qwen3: 4096 → 可截断到 32 维（损失可控）
截断到 512 维，效果损失不到 2%，存储省 8 倍
```
