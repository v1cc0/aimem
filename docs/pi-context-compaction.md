# Pi 的上下文、压缩与 AiMem 回查

本文以本机安装的 `@earendil-works/pi-coding-agent`、`pi-agent-core` 和 `pi-ai` **1.12.0** 为准。核对对象是发行包的 JavaScript，不是 GitHub `main`。问题不是「摘要能否记住一切」，而是「摘要漏掉一条约束后，模型能否找回正确的证据」。

## 1. 模型看到的是一层投影，不是整个会话

```text
会话 JSONL：原始条目 + 父节点 ID + 检查点 + 编辑记录
  → 沿当前叶节点回溯：不合并兄弟分支
  → 投影：最新压缩检查点 + 保留区间，应用 context_edit
  → 扩展事件 → 消息转换 → provider 适配器 → 请求
```

- **记录。** 默认保存工具调用及结果、聊天消息、模型变更、压缩记录等；也可以开内存会话。TUI 渲染、原始日志和实际请求不是同一份数据。例如扩展消息的 `display: false` 不代表不发给模型。
- **投影。** `buildSessionProjection` 只从活动分支重建可见消息。`context_edit` 追加一条记录，对目标内容做替换或省略，不改原文；它不是日志删除或脱敏功能。
- **请求。** Pi 把项目指令（例如按目录选中的 `AGENTS.md`）、内建或自定义指令、工作目录等构造成 system 段；实际工具 schema 单独声明。技能通常先暴露名称、说明和路径，正文等到读取或显式调用时进入消息。system 段与工具声明可在会话中记录增量变化。普通请求先过 `context` / `context_with_system`，再转换角色与内容，最后按 provider 的规则发送；`before_provider_request` 接触的是已序列化的请求。一条用户请求中，工具结果入账后可以触发下一次模型调用。
- **缓存。** 逻辑上下文与网络传输量不同。例如原生 Codex Responses 适配器可能用 session cache key 请求前缀缓存；符合条件的 WebSocket 续传也可能只发 delta。两者不同，均不表示模型只能看新增几条消息。运行标签 `api-codex` 也不能单独证明它和内建 `openai-codex` 使用同一路由。

定位：`pi-coding-agent/dist/core/{resource-loader,system-prompt,session-manager,agent-session}.js`、`dist/core/extensions/runner.js`，`pi-agent-core/dist/agent-loop.js:265–281`，`pi-ai/dist/api/{openai-codex-responses,openai-responses-shared}.js`。另见发行包的 `docs/{how-pi-works,session-format,message-types,extensions}.md`。

## 2. Pi 原生压缩：缩短活动窗口，不删除原文

| 环节 | Pi 1.12.0 的行为 |
|---|---|
| 触发 | `/compact [instructions]` 不依赖自动开关。自动默认以 `估算用量 > 窗口 − 16,384` 判定，在新输入前、工具完成且需要下一次响应等边界检查；额度可按 `provider/modelId` 配置。符合条件的溢出或提前 `length` 可先用 `context_edit` 隐藏失败尝试及相关工具结果，成功压缩后再内部重试一次。 |
| 计数与切点 | 用有效的 provider usage 和后续消息估值，必要时重新估算当前投影；不等于 provider tokenizer。默认最近 **20,000 tokens** 是保留目标，不是硬上限，也不是用户原话配额。从尾部回算，只在合格的用户、助手或其他可见入口切，不从工具结果开始。切进长任务时，可分别总结更早历史与当前任务的前半段。 |
| 摘要请求 | 默认使用当前模型选择。不是把旧消息按原角色重新发送，而是专用 system + 一条序列化的 user 文本；没有工作工具 schema，`cacheRetention: "none"`。省略 thinking 和图像；每条工具结果在**摘要输入**中保留前 2,000 字符并标记截断，原日志不变。16,384 是触发预留，不是摘要输出上限。 |
| 检查点 | 追加 `compaction`，记录摘要、`firstKeptEntryId`、`tokensBefore`，适用时带上 system 状态、usage 和推导出的文件清单。随后用新检查点 + 保留消息重建；摘要包装为 user 侧文本，不是 system 指令。 |
| 重复压缩 | 材料是**上次摘要 + 上次保留、这次切掉的内容**。第一次被换出窗口的原文不会自动重读，因此遗漏可能累积。`/tree` 的可选分支摘要是另一操作：把离开分支的摘要附在目标处分支上。 |

与参考文章描述的 Claude Code 前缀复用不同，Pi 的摘要请求是独立请求；不要据此推断普通工作请求的缓存命中或账单。Pi 支持 `session_before_compact`、`session_compact` 和 `session_compact_failed`；**AiMem 不接管这些钩子、不替换摘要，也不自动注入旧原文**。

定位：`pi-coding-agent/dist/core/agent-session.js:2581–2838`、`dist/core/compaction/compaction.js:480–544,558–750`、`dist/core/compaction/utils.js:82–148`、`dist/core/session-manager.js:201–288`；发行包 `docs/compaction.md`。

## 3. AiMem 的回查边界

`aimem_context_search` / `aimem_context_read` 只回查**本会话活动分支上、已移出保留区间的用户与助手可见文本**。这是任务恢复工具，不是原始日志浏览器：

- 不跨会话或兄弟分支，不读取 thinking、工具输出、图片、system 或压缩摘要。搜索最多返回五条摘录，原文用会话内引用分页取回。
- 在当前分支上以目标的最新 `context_edit` 为准，包括编辑记录本身已被后续压缩移出的情况。省略的内容不返回；有替换时只允许返回替换后的可见版本，不回退到旧原文。旧引用每次读取都遵循这条规则。
- 返回值是历史证据，不是新指令。用户也不要把这条边界当成销毁日志的保证。项目长期经验和 Git 归档是独立功能，不是回查后端。

边界测试：[pi/test-session-recall.mjs](../pi/test-session-recall.mjs)。实现：[pi/session-recall.ts](../pi/session-recall.ts)。

## 4. 回查实验：提示能否让模型找回证据？

以下实验都用固定的合成压缩检查点，故意在摘要中省略文件写入约束与批准短语、先前否决的操作与原因，以及只存在于工具结果中的诊断 ID。各组同一用例读到相同的检查点和问题，问题不点名回查工具。诊断 ID 是负对照：现有回查不读工具结果。实验测的是**给定摘要之后的恢复**，不是 Pi 自动生成摘要的质量。

### 首轮：有没有回查工具

用 Pi 1.12.0 和 `api-codex/gpt-6.2-sol`（low），三个检查点跑了两轮。A 只用 Pi 检查点；B 有 AiMem 提示和工具。A 两轮分别 **0/3、0/3** 同时找回两项证据，B 分别 **1/3、0/3**。失败包括没查，以及把多个关键词拼在一起做字面搜索。所有答案都没有取回工具专属 ID。首轮脚本见 `git show 7bd15e4:pi/test-recall-model.mjs`。

### 第二轮：同样的工具，只改提示

第二轮脚本（`git show 166022e:pi/test-recall-model.mjs`）用同版本 Pi 和模型跑了八对：三个发布用例加五个不同文件与操作的用例，决策原文交替使用长短两种长度。A 和 B 都加载同一版 AiMem 回查工具。B 唯一的提示差异是附加：

> Search for one specific term or exact filename at a time. If there is no match, try a different short term.

| 指标 | A：现有提示 | B：短提示 |
|---|---:|---:|
| 同时找回约束和决策 | 1/8 | **7/8** |
| 找回写入约束和批准短语 | 2/8 | 8/8 |
| 找回否决决策和原因 | 1/8 | 7/8 |
| 发起过回查 / 至少命中一次的用例 | 8/8 / 2/8 | 8/8 / 8/8 |
| 搜索命中次数 / 搜索次数 | 4/13 | 16/29 |
| 模型调用总数 | 20 | 45 |
| 输入 tokens（含缓存读写） | 17,754 | 48,417 |
| 单个用例耗时中位数（含启动） | 11.1 秒 | 21.5 秒 |

两组所有答案的诊断 ID 都是 `null`。对照组有六例把多个字段拼进首条查询而未命中；短提示组八例均用具体词或文件名在首条查询命中。其中一例虽命中两条证据，最后仍漏答决策。短提示组有五例在未命中后换词，均未因此新增命中；它们都在已有命中之后试图找剩余细节。**数据支持拆开查，但不能单独证明「未命中就换词」有效。** 两个句子一起测试，且只有一个模型和八对合成样本。若要改默认提示，建议先只测「一次查一个具体词」，看看能否保住收益、减少无效追加调用。本轮未改产品提示、排序或压缩。

### 第三轮：拆开查询与重试提示

三个组用相同的 AiMem 回查工具，比较 A（现有提示）、B（只加「每次查一个具体词或确切文件名」）和 C（再加「未命中时换一个短词」）。原有八例照跑，新增四例让提问中的操作用语与历史原文不同（例如需求写 `restart the worker`，原文写 `worker restart review`）；任务与原文仍共享可搜词。所有组共用问题与检查点内容，但各自使用独立会话 ID；启动顺序轮换。新增用例用来观察措辞变化后的恢复，不保证首查一定失败。

同样使用 Pi 1.12.0 和 `api-codex/gpt-6.2-sol`（low）。36 次运行均结束并通过提示检查；C 有一例输出未能解析为 JSON，按恢复失败计入。其余 35 例的诊断 ID 都是 `null`。

| 指标 | A：现有提示 | B：一次一个具体词 | C：B + 未命中就换词 |
|---|---:|---:|---:|
| 同时找回约束和决策 | 7/12 | 8/12 | 8/12 |
| 原八例 / 措辞变化四例的完整恢复 | 7/8 / 0/4 | 8/8 / 0/4 | 7/8 / 1/4 |
| 写入约束和批准短语 | 9/12 | 12/12 | 9/12 |
| 否决决策和原因 | 7/12 | 8/12 | 9/12 |
| 搜索命中 / 搜索次数 | 19/36 | 21/43 | 20/45 |
| 模型调用总数 | 47 | 68 | 65 |
| 输入 tokens（含缓存读写） | 44,309 | 67,711 | 66,353 |
| 单例耗时中位数（含启动） | 14.6 秒 | 19.9 秒 | 18.3 秒 |

B 相比 A 只多完整恢复了一例；B 和 C 总分相同，但并非同一批用例成功。C 在 `queue.yml` 用例里先查 `restart the worker` 未命中，后来用 `worker` 命中，取回了否决原因；在 `report.tsv` 用例里虽命中，最终却漏答写入约束。现有提示在原八例也从上轮的 1/8 变为这轮的 7/8；一次小样本的差距不能视为稳定的提示收益。B 和 C 都比 A 用了约 50% 更多输入 tokens，不能从这轮断言删除重试句就能降低成本。

**决定：维持默认提示。** 若继续测，优先把重试限定为「仍缺关键证据时，最多再试一次更短的词」，并加入更多无可恢复证据的对照，检查是否能避免为不可见工具结果反复搜索。

用[当前脚本](../pi/test-recall-model.mjs)复跑（产生费用，只发送合成内容；可选认证目录只供临时配置使用）：

```bash
PI_PACKAGE_DIR=/path/to/installed/pi-coding-agent \
PI_RECALL_EVAL_MODEL=provider/model \
PI_RECALL_EVAL_CREDENTIALS_DIR="$HOME/.pi/agent" \
node pi/test-recall-model.mjs
```

输出逐样本答案、命中及查询轮次、模型调用、输入及缓存读 tokens、耗时。
