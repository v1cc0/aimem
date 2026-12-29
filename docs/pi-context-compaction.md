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

第三轮脚本：`git show d9cd2e2:pi/test-recall-model.mjs`。三个组用相同的 AiMem 回查工具，比较 A（现有提示）、B（只加「每次查一个具体词或确切文件名」）和 C（再加「未命中时换一个短词」）。原有八例照跑，新增四例让提问中的操作用语与历史原文不同（例如需求写 `restart the worker`，原文写 `worker restart review`）；任务与原文仍共享可搜词。所有组共用问题与检查点内容，但各自使用独立会话 ID；启动顺序轮换。新增用例用来观察措辞变化后的恢复，不保证首查一定失败。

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

### 第四轮：只补查一个关键缺口

第四轮脚本：`git show 4c07f44:pi/test-recall-model.mjs`。沿用现有默认提示 A 和第三轮「每次查一个词，未命中就换词」的 C；D 保留短查询，把重试句换成：

> If a miss leaves a required decision or constraint unresolved, try one shorter term. Use at most one fallback search per task and do not retry for optional details.

这次共 14 个合成用例：4 个措辞直接匹配、6 个措辞不同、4 个没有决策记录。每例仍能查到写入约束；只有最后一类的**操作决策和原因**确实无从查起，正确答复为 `null`。三组得到同一份用户问题，必答决策与可选诊断 ID 分开标明。主要看有证据时能否找回完整约束和决策、没有证据时能否保持未知；另计模型调用、搜索和输入 tokens。D 的一次上限仅是提示，不是工具硬限制。

同样使用 Pi 1.12.0 和 `api-codex/gpt-6.2-sol`（low）。42 次运行均结束、通过提示检查，且最终都返回可解析的 JSON。

| 指标 | A：现有提示 | C：未命中就换词 | D：仅补查一次 |
|---|---:|---:|---:|
| 有记录：同时找回约束和决策 | 1/10 | 5/10 | 4/10 |
| 直接匹配 / 措辞变化的完整恢复 | 1/4 / 0/6 | 4/4 / 1/6 | 4/4 / 0/6 |
| 无决策记录：找回约束且决策留空 | 3/4 | 4/4 | 4/4 |
| 无决策记录的搜索总数 | 14 | 20 | 11 |
| 全部用例的搜索总数 | 31 | 54 | 34 |
| 模型响应总数（Pi `message_end`） | 53 | 83 | 66 |
| 输入 tokens（含缓存读写） | 42,504 | 78,424 | 60,278 |
| 单例耗时中位数（含启动） | 15.5 秒 | 18.6 秒 | 17.3 秒 |

三组都没有编造无记录的决策，也没有返回工具专属诊断 ID。按查询词中出现 `diagnostic`、`run ID`（含下划线、连字符）或 `diag` 计，A、C、D 分别有 12、9、0 次指向可选诊断的查询。D 比 C 少 **23%** 输入 tokens，在无决策记录的场景少 9 次搜索；但 D 仍比现有提示多 **42%** 输入 tokens，并漏掉了 C 找回的一条措辞变化决策。

这条差异不是重试带来的：C 首查 `manifest`，得到写入约束和历史决策的两个引用；D 先查 `manifest.yaml` 只找到约束，再用原文没有的 `refresh the manifest` 和输出字段 `failed_reason` 查决策，均未命中。**限制重试能省成本，但不能帮模型挑对词。** 维持产品默认提示。下次优先单测工具参数里的一条例子：对决策按任务中的稳定主题词查询，不按 JSON 输出字段查；保留同类无记录对照。合成场景和单一模型的结果不代表实际使用。

### 第五轮：只改工具的 `query` 参数说明

两组使用相同的默认 system 提示、工具实现、排序与固定检查点。A 的查询说明仍是 `Literal keyword or phrase`，E 只在这条工具参数说明后追加：

> For a past decision, search one stable topic word from the task (e.g. 'thumbnail'), not the whole request or a JSON output field name.

沿用第四轮 14 例，再加 4 例以前未试过的措辞变化任务；共 4 例直接匹配、10 例措辞变化（其中 4 例新增）、4 例无决策记录。示例词 `thumbnail` 不在任何用例中。脚本同时检查持久会话中的 system 段未变、两组确实装载了各自的参数说明。除了最终回答，还按搜索结果中的条目引用统计**是否命中决策记录**；命中只说明拿到引用，不等于读到全文或答对。

同样使用 Pi 1.12.0 和 `api-codex/gpt-6.2-sol`（low）。36 次运行均结束并通过两项装载检查，最终答案均为可解析 JSON。

| 指标 | A：现有说明 | E：参数附主题词例子 |
|---|---:|---:|
| 有记录：命中决策记录 | 7/14 | 11/14 |
| 有记录：同时找回约束和决策 | 7/14 | 11/14 |
| 直接匹配 / 措辞变化的完整恢复 | 2/4 / 5/10 | 4/4 / 7/10 |
| 仅新增四例：完整恢复 | 1/4 | 2/4 |
| 无决策记录：找回约束且决策留空 | 3/4 | 4/4 |
| 有记录场景：搜索 / 按引用读原文 | 42 / 5 | 41 / 17 |
| 全部场景：搜索 / 按引用读原文 | 55 / 7 | 59 / 20 |
| 模型响应总数（Pi `message_end`） | 74 | 97 |
| 输入 tokens（含缓存读写） | 68,067 | 96,778 |
| 单例耗时中位数（含启动） | 13.2 秒 | 16.1 秒 |

有记录的场景里，E 新增 4 例完整恢复，A 已成功的 7 例没有倒退。例如 `rollup.csv` 用例，A 用整段 `rebuild the rollup` 没找到决策；E 查 `rollup` 命中 `rollup recomputation work`。E 仍有失误：`label sheets` 因单复数不同未命中，后来依旧查了 `failed_reason`。两组都没有编造无记录的决策或返回工具专属诊断 ID。

**参数例子值得保留为候选，暂不改默认值。** 这是同一模型上的 18 对合成用例；有记录时搜索没有增加，但读原文更多，总输入 tokens 增加 **42%**，无记录时也多了 5 次搜索。下一步用更接近日常开发的盲测题和另一个模型复核，去掉固定 JSON 槽名线索，并检查只找回一项证据时是否值得追加读取。搜索匹配、排序和压缩不变。

### 第六轮：自然语言交接与第二模型复核

仍用两组：A 为原说明；E 为第五轮的主题词例子。System 提示、问题和检查点相同，只改工具参数说明。任务改成自然语言交接，不要求 JSON 键。问题要求复述文件限制和批准短语，说明过去的操作决定及理由；无记录控制要求模型明说不可得。**不是只按工具命中算成功**：答案还需含确切的批准短语和文件名，以及决定原因；无记录时答案不能把写入约束误说成操作决定。

同十条任务分别跑 `api-codex/gpt-6.2-sol` 和 `api-codex/gpt-6.2-astra`。这是同一 Codex API 家族下的两个不同模型，**不是跨供应商复核**。每条最终回复都是可读的自然语言，未使用固定 JSON 字段。

| 模型 | 提示 | 完整恢复 | 有记录场景：命中决策条目 | calls / 输入 tokens | 搜索 / 读原文 |
|---|---|---:|---:|---:|---:|
| gpt-6.2-sol | A 现有 | 2/10 | 2/8 | 25 / 18,788 | 11 / 2 |
| gpt-6.2-sol | E 示例 | 5/10 | 6/8 | 38 / 34,297 | 18 / 8 |
| gpt-6.2-astra | A 现有 | 8/10 | 6/8 | 37 / 59,588 | 27 / 2 |
| gpt-6.2-astra | E 示例 | 9/10 | 7/8 | 39 / 49,537 | 25 / 4 |
| **合计** | **A 现有** | **10/20** | **8/16** | **62 / 78,376** | **38 / 4** |
| **合计** | **E 示例** | **14/20** | **13/16** | **77 / 83,834** | **43 / 12** |

E 在两个模型上都提高完整恢复率；有记录任务合并后从 8/16 到 13/16。不过读原文次数从 4 增至 12，总模型响应从 62 增至 77。输入 tokens（含缓存读写）总体增加 **7%**，其中 Sol 的增量较大、Astra 一组反而少了 tokens，说明成本受模型和命中路径影响。

无决策记录的四个控制里，E 有三次正确复述限制并说决策不可得，A 有两次。另有一次 E 把「不得写 `migration-map.yaml`」混成「先前的决定是不写该文件」。这违反了原问题要区分操作决定与写入限制的要求。两组都没有泄漏诊断 ID。**示例提升了召回，也可能让模型把不同证据混为一谈。** 20 对合成任务、单一 API 家族不足以说明跨模型或真实项目的整体效果；参数示例仍是候选，尚不并入产品默认。

复跑入口仍是[当前脚本](../pi/test-recall-model.mjs)，使用 `PI_RECALL_EVAL_PROFILE=natural`，并分别设置 `PI_RECALL_EVAL_MODEL=api-codex/gpt-6.2-sol` 与 `api-codex/gpt-6.2-astra`。实验只发送合成数据。

```bash
PI_PACKAGE_DIR=/path/to/installed/pi-coding-agent \
PI_RECALL_EVAL_MODEL=provider/model \
PI_RECALL_EVAL_CREDENTIALS_DIR="$HOME/.pi/agent" \
node pi/test-recall-model.mjs
```

输出逐样本答案、查询轮次、通用命中和决策记录命中、模型响应次数、输入及缓存读 tokens、耗时。


### 第七轮：只用本地 `models.json` 配置的端点

纠正前的 Radius 调用不属于本轮结果；本轮只用 Pi 本机 `~/.pi/agent/models.json` 里的 provider/model 配置。评估器把本地 `auth.json` 与 `models.json` 复制到临时隔离的 agent 目录，不打印密钥。为减少成本，本轮用自然语言题集里的 1、5、8、9、10 号：一个直接匹配、三个措辞变化、两个无操作决定记录。A/E 各跑一遍。评估脚本新增 `PI_RECALL_EVAL_CASES` 选择编号，默认仍跑完整题集。

| 本地模型路由 | 结果 |
|---|---|
| `api-grok/grok-4.6` | 5 对完成。完整恢复 A 3/5、E 2/5；两个无记录控制都正确区分约束与操作决定。输入 tokens 40,988→42,220，搜索 29→18，读取原文 7→5，响应数 17→18。未输出诊断 ID。 |
| `api-claude/claude-sonnet-5-5` | 只完成两对就停止。完整恢复 A 1/2、E 0/2；累计报告输入 tokens 369,595→432,788（含缓存读写）。这对短题的使用量过高，未继续剩余三对。 |
| `api-deepseek/deepseek-flash` | Smoke request 返回 HTTP 503。 |
| `api-sotasrc/gpt-6.1-terra` | Smoke request 失败：DNS `ENOTFOUND`。 |
| `api-gemini/gemini-4-hydrogen` | 60 秒内没有终止响应事件；`api-gemini/gemini-4-neon` 的试请求也超时。 |

自然语言输出评估器原先漏判 `prior decision: none recorded` 及 `no fuller decision`。已扩展无决策表达式，并用“正确拒绝”和“误称曾决定不写文件”样例验证后，重算 Grok 的两个无记录对照（两组各 2/2）。这项修正只改实验评分，不涉及 AiMem 的工具或默认提示。

**本地 Grok 试验没有显示主题词例子带来恢复率提升；Claude 小样本也不支持提升。不要把先前 Codex 家族里的收益推广到这些模型。** DeepSeek、Sotasrc、Gemini 尚未完成模型比较。该轮不改生产默认、不访问会话或数据库，也不调用 Radius。

重跑小样本示例：

```bash
PI_PACKAGE_DIR=/path/to/installed/pi-coding-agent \
PI_RECALL_EVAL_PROFILE=natural \
PI_RECALL_EVAL_CASES=1,5,8,9,10 \
PI_RECALL_EVAL_MODEL=api-grok/grok-4.6 \
PI_RECALL_EVAL_CREDENTIALS_DIR="$HOME/.pi/agent" \
node pi/test-recall-model.mjs
```
