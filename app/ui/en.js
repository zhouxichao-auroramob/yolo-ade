// 英文字典：键是代码里的中文原文（和代码里写法一样的转义），值是英文。空字符串表示英文里不需要这个词。
Object.assign(EN, {
  [`多设备`]: `Devices`,
  [`发给模型、没走缓存的`]: `Sent to the model, not from cache`,
  [`缓存`]: `Cache`,
  [`读`]: `read`,
  [`写`]: `write`,
  [`不算缓存`]: `Excluding cache`,
  [`不算缓存（右边刻度）`]: `Excluding cache (right axis)`,
  [`不算缓存最高`]: `Peak excluding cache`,
  [`要你处理`]: `Needs you`,
  [`在干活`]: `Working`,
  [`后台在跑`]: `Background running`,
  [`等子任务`]: `Waiting on sub-tasks`,
  [`等你回复`]: `Waiting for you`,
  [`没在跑`]: `Not running`,
  [`交回了`]: `Handed back`,
  [`在问主任务`]: `Asking the lead`,
  [`停下了`]: `Stopped`,
  [`<span class="cu-run"><i class="spin"></i>正在检查 / 升级</span>`]: `<span class="cu-run"><i class="spin"></i>Checking / updating</span>`,
  [`<span class="cu-run" data-tip="升级时会换掉 Codex 的文件，正在跑的 Codex 会报错">等本机 Codex 任务闲下来再升</span>`]: `<span class="cu-run" data-tip="Updating replaces Codex's files, so running Codex tasks would fail">Will update once local Codex tasks are idle</span>`,
  [`从`]: `Updated from`,
  [`升到了`]: `to`,
  [`<span class="cu-ok">已是最新</span>`]: `<span class="cu-ok">Up to date</span>`,
  [`">升级失败`]: `">Update failed`,
  [`<span class="cu-none">还没检查过</span>`]: `<span class="cu-none">Not checked yet</span>`,
  [`>检查更新`]: `>Check for updates`,
  [`CLI 版本`]: `CLI versions`,
  [`>自动更新（每 6 小时）`]: `>Auto-update (every 6 hours)`,
  [`>全部检查更新`]: `>Check all`,
  [`做完了`]: `Done`,
  [`知道了`]: `Got it`,
  [`先不做`]: `Skip for now`,
  [`是`]: `Yes`,
  [`不是`]: `No`,
  [`不确定`]: `Not sure`,
  [`选了`]: `Selected`,
  [`项`]: `items`,
  [`点选后发送，也可以直接在下面写`]: `Pick, then send — or just type below`,
  [`>发送`]: `>Send`,
  [`第`]: `Item`,
  [`条：`]: `:`,
  [`条「`]: `"`,
  [`选`]: `Option`,
  [`<em>推荐</em>`]: `<em>Recommended</em>`,
  [`要你选`]: `Pick one`,
  [`要你做的`]: `To do for you`,
  [`点一个就发出去，也可以直接在下面写`]: `Click one to send it, or just type below`,
  [`" data-tip="收起">×`]: `" data-tip="Hide">×`,
  [`<div class="slashtip">↑↓ 选　回车 / Tab 填进去　Esc 关</div>`]: `<div class="slashtip">↑↓ choose　Enter / Tab to fill　Esc to close</div>`,
  [`" data-ctx-menu data-tip="上下文用了`]: `" data-ctx-menu data-tip="Context used:`,
  [`用到`]: `Compacts at`,
  [`% 自动压缩`]: `% `,
  [`快满了才自动压缩`]: `Compacts when nearly full`,
  [`，压缩后之前的细节它只记得摘要。点了改"><i style="width:`]: `. After compaction it only remembers a summary of earlier details. Click to change"><i style="width:`,
  [`上下文`]: `Context`,
  [`各家默认（快满了才压）`]: `Vendor default (compact when nearly full)`,
  [`用到 50% 就压`]: `Compact at 50%`,
  [`用到 60% 就压`]: `Compact at 60%`,
  [`用到 70% 就压`]: `Compact at 70%`,
  [`用到 80% 就压`]: `Compact at 80%`,
  [`用到 90% 就压`]: `Compact at 90%`,
  [`什么时候自动压缩（所有任务）`]: `When to compact (all tasks)`,
  [`现在就压缩这个任务`]: `Compact this task now`,
  [`它在干活，等这一轮停下来再压`]: `It's working — compact once this turn ends`,
  [`上下文用到`]: `Context compacts at`,
  [`% 就压缩：Claude 新开的终端自己压；已经开着的、Codex、Gemini 由 ADE 在它闲下来时替它压`]: `%: new Claude terminals compact on their own; for running ones, Codex and Gemini, ADE compacts when they're idle`,
  [`改回各家默认：快满了才压`]: `Back to vendor default: compact when nearly full`,
  [`没动静`]: `No progress`,
  [`出错了`]: `Error`,
  [`出错了：`]: `Error: `,
  [`条命令`]: `commands`,
  [`已跑`]: `Running for`,
  [`看终端`]: `View terminal`,
  [`子任务`]: `Sub-task`,
  [`要你处理：`]: `Needs you: `,
  [`">去处理`]: `">Handle it`,
  [`刚刚`]: `just now`,
  [`分钟前`]: `min ago`,
  [`昨天`]: `yesterday`,
  [`读取任务失败：`]: `Failed to load tasks: `,
  [`远程`]: `remote`,
  [`<span class="fs">飞书</span>`]: `<span class="fs">Feishu</span>`,
  [`" data-tip="更多">`]: `" data-tip="More">`,
  [`展开侧栏`]: `Expand sidebar`,
  [`收起侧栏`]: `Collapse sidebar`,
  [`项目`]: `Projects`,
  [`添加项目`]: `Add project`,
  [`深色`]: `Dark`,
  [`浅色`]: `Light`,
  [`跟随系统`]: `Follow system`,
  [`模型`]: `Models`,
  [`能用`]: `Usable:`,
  [`个`]: ``,
  [`还没导入`]: `Not imported`,
  [`角色`]: `Roles`,
  [`技能`]: `Skills`,
  [`用量`]: `Usage`,
  [`今天`]: `Today`,
  [`外观`]: `Appearance`,
  [`交给别的机器接着做`]: `Hand off to another machine`,
  [`交出去之前，Claude 会先写一份交接说明（做到哪了、下一步做什么），跟代码一起推到任务分支上。那台机器拉下来接着做，每做完一轮自动提交一次。你随时可以收回来。`]: `Before handing off, Claude writes a handover note (where it got to, what's next) and pushes it with the code to the task branch. The other machine pulls it and carries on, committing after every round. You can take it back any time.`,
  [`交出去 →`]: `Hand off →`,
  [`还没查过模型`]: `Models not checked yet`,
  [`点了之后，Claude 会在终端里开始写交接说明，你可以看着它写。`]: `After you click, Claude starts writing the handover note in the terminal — you can watch.`,
  [`这个任务已经停了，会先把它重新打开，再让它交接。`]: `This task has stopped; it will be reopened first, then handed off.`,
  [`需要线上权限、本机账号才能做的事，它会留给你来做。`]: `Anything that needs production access or local accounts is left for you.`,
  [`中文`]: `中文`,
  [`<span class="sum">已选</span>`]: `<span class="sum">Selected</span>`,
  [`语言 · Language`]: `语言 · Language`,
  [`本机`]: `This Mac`,
  [`远程机器`]: `Remote machine`,
  [`名字，比如 Mac mini`]: `Name, e.g. Mac mini`,
  [`"><input id="htarget" placeholder="用户名@IP，比如 me@192.168.1.20" value="`]: `"><input id="htarget" placeholder="user@IP, e.g. me@192.168.1.20" value="`,
  [`"><input id="hport" placeholder="端口" value="`]: `"><input id="hport" placeholder="Port" value="`,
  [`正在连接…`]: `Connecting…`,
  [`再试一次`]: `Try again`,
  [`连接`]: `Connect`,
  [`<div class="sub pad">用你配好的 SSH 免密登录，ADE 不保存密码。那台机器上的模型和代理，都按它自己的设置来。</div>`]: `<div class="sub pad">Uses your existing passwordless SSH login; ADE never stores passwords. Models and proxies on that machine follow its own settings.</div>`,
  [`<span class="trying"><i class="spin"></i>正在试</span>`]: `<span class="trying"><i class="spin"></i>Testing</span>`,
  [`<span class="ok">● 能用</span>`]: `<span class="ok">● Works</span>`,
  [`<span class="no" data-tip="还没真试过，点「重新检测」">—</span>`]: `<span class="no" data-tip="Not tested for real yet — click “Re-check”">—</span>`,
  [`启动：`]: `Launch: `,
  [`代理：`]: `Proxy: `,
  [`，来自`]: `, from`,
  [`不走代理`]: `No proxy`,
  [`启动前先跑：`]: `Runs first: `,
  [`测试地址：`]: `Test endpoint: `,
  [`试了一句，正常回复`]: `Sent a test message, got a normal reply`,
  [`（实际模型`]: ` (actual model`,
  [`直连`]: `Direct`,
  [`这台电脑`]: `This Mac`,
  [`还有`]: ``,
  [`个在试`]: `still testing`,
  [`正在查装了哪些…`]: `Checking what's installed…`,
  [`个能用`]: `usable`,
  [`个模型`]: `models`,
  [`检测中…`]: `Checking…`,
  [`重新检测`]: `Re-check`,
  [`一键导入`]: `Import`,
  [`">移除`]: `">Remove`,
  [`正在给每个模型发一句话试，要十几秒到一分钟…`]: `Sending each model a test message — takes 10 seconds to a minute…`,
  [`这台机器上的模型现在都用不了`]: `No model on this machine is usable right now`,
  [`这台机器上没找到模型`]: `No models found on this machine`,
  [`还没导入。点「一键导入」，会给本机装的每个模型发一句话试，能回上来的才列出来。`]: `Not imported yet. Click “Import”: ADE sends each installed model a test message and lists the ones that reply.`,
  [`另有`]: `Another`,
  [`个装了但用不了，没列出来：`]: `installed but not usable, not listed: `,
  [`没回复`]: `no reply`,
  [`每次检测都会给每个模型发一句「只回复 ok」，回得上来才算能用。`]: `Each check sends every model “reply only ok”; only models that reply count as usable.`,
  [`这些是旧的检测结果，点「重新检测」真试一遍。`]: `These are old results — click “Re-check” to test again.`,
  [`启动方式跟你在终端里敲命令一样，.zshrc 里的代理照样管用。`]: `Models launch exactly as they would from your terminal, so proxies in .zshrc still apply.`,
  [`跟主 agent 一样`]: `Same as the lead agent`,
  [`新建角色`]: `New role`,
  [`每个角色按顺序用模型，第一个用不了就换下一个。`]: `Each role tries its models in order; if the first is unavailable it moves to the next.`,
  [`<span class="tag">改过</span>`]: `<span class="tag">Edited</span>`,
  [`<span class="tag">自建</span>`]: `<span class="tag">Custom</span>`,
  [`有`]: ``,
  [`个只装在 Claude Code 或 Codex 一边`]: `only installed for one of Claude Code or Codex`,
  [`补齐，两边都能用`]: `Add to both`,
  [`个，Claude Code 和 Codex 都能用；点一个看它怎么用`]: `— usable in both Claude Code and Codex; click one to see how it's used`,
  [`只有 Codex 有`]: `Codex only`,
  [`只有 Claude Code 有`]: `Claude Code only`,
  [`<div class="sub">读取中…</div>`]: `<div class="sub">Loading…</div>`,
  [`关闭`]: `Close`,
  [`轮`]: `round`,
  [`带`]: `with`,
  [`个帮手`]: `helpers`,
  [`共 <time data-tick="`]: `Total <time data-tick="`,
  [`共`]: `Total`,
  [`看 `]: `View `,
  [`在`]: `on`,
  [`上`]: ``,
  [`飞书后台`]: `Feishu background`,
  [`次`]: `times`,
  [`后台`]: `Background`,
  [`<div class="tt"><h2>任务</h2></div>`]: `<div class="tt"><h2>Tasks</h2></div>`,
  [`<div class="empty">先在左边建个项目</div>`]: `<div class="empty">Create a project on the left first</div>`,
  [`项目目录 `]: `Project folder `,
  [`个关联目录`]: `linked folders`,
  [`新任务`]: `New task`,
  [`收起早做完的`]: `Hide older finished`,
  [`个早做完的`]: `more finished`,
  [`已归档`]: `Archived`,
  [`还没有任务`]: `No tasks yet`,
  [`任务`]: `Task`,
  [`交叉评审`]: `Cross-review`,
  [`换一个模型独立审「`]: `Another model independently reviews “`,
  [`」的产出（它用的是`]: `”'s output (it used`,
  [`）。审的人会自己看文件和改动，按「必须改 / 建议改」列问题，审完交回给主 agent。`]: `). The reviewer reads the files and changes itself, lists issues as “must fix / should fix”, then hands back to the lead.`,
  [`用哪个模型审`]: `Reviewer model`,
  [`">开始评审`]: `">Start review`,
  [`交叉评审派出去了，审完会交回给主 agent`]: `Review dispatched; it will hand back to the lead`,
  [`">＋ 标签`]: `">＋ Tag`,
  [`" data-tip="换一个模型审它的产出">交叉评审`]: `" data-tip="Have another model review its output">Cross-review`,
  [`回到主任务`]: `Back to lead task`,
  [`" data-tip="关闭">`]: `" data-tip="Close">`,
  [`" data-drawer data-tip="终端" data-tip-sub="⌘J">`]: `" data-drawer data-tip="Terminal" data-tip-sub="⌘J">`,
  [`退出专注`]: `Exit focus`,
  [`专注模式`]: `Focus mode`,
  [`<div class="welcome">加载中…</div>`]: `<div class="welcome">Loading…</div>`,
  [`飞书后台处理　最近`]: `Feishu background runs　latest`,
  [`次（共`]: ` times (total`,
  [`次）`]: `)`,
  [`没有回复内容`]: `No reply content`,
  [`接着跟它说…（回车发送，Shift+回车换行）`]: `Reply… (Enter to send, Shift+Enter for a new line)`,
  [`" data-tip="发送" data-tip-sub="回车">`]: `" data-tip="Send" data-tip-sub="Enter">`,
  [`这个任务在`]: `This task runs on`,
  [`上跑，在下面的终端里跟它说（⌘J）。`]: `; talk to it in the terminal below (⌘J).`,
  [`上，已经结束。`]: `; it has ended.`,
  [`正在检查这个项目…`]: `Checking this project…`,
  [`没装 mini-handoff`]: `mini-handoff not installed`,
  [`这个项目不是 git 仓库，交接要靠 git 同步代码，交不了`]: `This project isn't a git repository; handoff syncs code via git, so it can't be handed off`,
  [`这个仓库没配远端（origin），代码推不上去，交不了`]: `This repository has no remote (origin), so the code can't be pushed for handoff`,
  [`目前只有 Claude 的任务能交接（交接说明得由它来写）`]: `Only Claude tasks can be handed off for now (it writes the handover note)`,
  [`交给`]: `Hand off to`,
  [`其他机器`]: `another machine`,
  [`正在`]: `Continuing on`,
  [`上接着做`]: ``,
  [`还没做完`]: `Not finished`,
  [`暂停了`]: `Paused`,
  [`卡住了`]: `Stuck`,
  [`">收回本机`]: `">Take back`,
  [`">跑完这轮再收`]: `">Take back after this round`,
  [`">暂停`]: `">Pause`,
  [`">看日志`]: `">View log`,
  [`本轮 <time data-tick="`]: `This round <time data-tick="`,
  [` 的帮手`]: `'s helpers`,
  [`手上这件`]: `Current task`,
  [`同时在做`]: `Also working on`,
  [`交回过`]: `Handed back`,
  [`件`]: ``,
  [`它的帮手`]: `Helpers`,
  [`→ 主 agent`]: `→ lead`,
  [`你 →`]: `You →`,
  [`主 agent →`]: `Lead →`,
  [`说`]: `said`,
  [`派活`]: `assigned`,
  [`让它改`]: `asked to revise`,
  [`<div class="sub">还没有来往</div>`]: `<div class="sub">No exchanges yet</div>`,
  [`协作`]: `Team`,
  [`飞书分身：`]: `Feishu avatar: `,
  [`不思考`]: `No thinking`,
  [`低`]: `Low`,
  [`中`]: `Medium`,
  [`高`]: `High`,
  [`很高`]: `Very high`,
  [`最高`]: `Max`,
  [`全力`]: `Full`,
  [`自动`]: `Auto`,
  [`安全的直接做，有风险的才问你`]: `Safe actions run directly; risky ones ask you`,
  [`先问我`]: `Ask first`,
  [`改文件、跑命令前都先问`]: `Asks before editing files or running commands`,
  [`自动改文件`]: `Auto-edit`,
  [`改文件不问，跑命令还是先问`]: `Edits files without asking; still asks before commands`,
  [`只出方案`]: `Plan only`,
  [`只看不改，先给方案`]: `Read-only; proposes a plan first`,
  [`全放开`]: `Full access`,
  [`什么都不问，直接做（小心）`]: `Never asks, just does it (careful)`,
  [`" data-tip="权限模式">`]: `" data-tip="Permission mode">`,
  [`<div class="mnote">正在跑的任务：下次接着跑时生效；现在就要换，在终端里按 Shift+Tab</div>`]: `<div class="mnote">For a running task this applies next time it resumes; to switch now, press Shift+Tab in its terminal</div>`,
  [`" data-tip="点一下打开：改动较大时自动交给另一个模型审，小改动不审">`]: `" data-tip="Click to turn on: large changes are reviewed by another model, small ones are not">`,
  [`交叉评审：关`]: `Cross-review: off`,
  [`" data-tip="每个大模块做完，主 agent 会让这个模型交叉评审">`]: `" data-tip="After each major piece of work, the lead has this model cross-review it">`,
  [`交叉评审：另一个模型`]: `Cross-review: another model`,
  [`" data-tip="交叉评审一律用这个">`]: `" data-tip="Always review with this model">`,
  [`交叉评审：`]: `Cross-review: `,
  [`" data-tip="改回默认：用和被审的不一样的模型">`]: `" data-tip="Back to default: a model different from the one being reviewed">`,
  [`" data-tip="派出去的人用什么模型">`]: `" data-tip="Model for delegated workers">`,
  [`子任务：跟主 agent`]: `Sub-tasks: same as lead`,
  [`" data-tip="派出去的人一律用这个">`]: `" data-tip="Delegated workers always use this">`,
  [`子任务：`]: `Sub-tasks: `,
  [`" data-tip="改回跟主 agent">`]: `" data-tip="Back to: same as lead">`,
  [`">不交叉评审`]: `">No cross-review`,
  [`改动较大时也不再自动审`]: `Large changes won't be reviewed automatically either`,
  [`默认`]: `Default`,
  [`恢复默认`]: `Reset to default`,
  [`这个模型不分档位`]: `This model has no effort levels`,
  [`" placeholder="填完整型号，比如 claude-fable-5-2" autocomplete="off" spellcheck="false">`]: `" placeholder="Full model ID, e.g. claude-fable-5-2" autocomplete="off" spellcheck="false">`,
  [`">其他型号…`]: `">Other model…`,
  [`选模型`]: `Choose model`,
  [`<div class="pk-none">这台机器上没有能用的模型</div>`]: `<div class="pk-none">No usable models on this machine</div>`,
  [`型号只能是一个词，比如 claude-fable-5-2`]: `A model ID must be a single word, e.g. claude-fable-5-2`,
  [`换成`]: `Switch to`,
  [`接着做？`]: `and continue?`,
  [`各家的对话记录接不上，所以是`]: `Conversation histories can't move between vendors, so this is a`,
  [`交接`]: `handover`,
  [`ADE 把最初的要求、最近的对话、派出去的人、代码现状写成交接说明`]: `ADE writes a handover note: the original request, recent conversation, delegated workers and current code state`,
  [`用`]: `Use`,
  [`开一个新任务读交接、接着做（之前的细节它只知道交接里写的）`]: `to start a new task that reads the note and carries on (it only knows earlier details from the note)`,
  [`派出去的人转到新任务下；这个任务停下、归档，对话都还在，随时能回来看`]: `Delegated workers move to the new task; this one stops and is archived — the conversation stays, you can come back any time`,
  [`先不换`]: `Not now`,
  [`">换`]: `">Switch`,
  [`各账号用量`]: `Account usage`,
  [`已重置`]: `Reset`,
  [`分钟后重置`]: `min until reset`,
  [`小时后重置`]: `h until reset`,
  [`周`]: ``,
  [`日一二三四五六`]: `SMTWTFS`,
  [`重置`]: `Reset`,
  [`YOLO ADE 里用掉的 token`]: `Tokens used in YOLO ADE`,
  [`近 14 天`]: `Last 14 days`,
  [`全部`]: `All`,
  [`输入`]: `Input`,
  [`输出`]: `Output`,
  [`写缓存`]: `Cache write`,
  [`读缓存`]: `Cache read`,
  [`用量统计`]: `Usage stats`,
  [`在算…`]: `Calculating…`,
  [`合计`]: `Total`,
  [`个任务用过`]: `tasks used`,
  [`新算的`]: `New`,
  [`· 输出`]: `· output`,
  [`· 写缓存`]: `· cache write`,
  [`占`]: `is`,
  [`%，便宜得多`]: `% — much cheaper`,
  [`模型写出来的`]: `written by the model`,
  [`点`]: ``,
  [`（新算的`]: ` (new`,
  [`，读缓存`]: `, cache read`,
  [`今天每小时`]: `Today by hour`,
  [`最近 14 天（每天）`]: `Last 14 days, by day`,
  [`最近 30 天（每天）`]: `Last 30 days, by day`,
  [`<div class="empty sm">没有</div>`]: `<div class="empty sm">None</div>`,
  [`按工具`]: `By tool`,
  [`今天没用：`]: `Not used today: `,
  [`（看近 14 天有）`]: ` (see last 14 days)`,
  [`按模型`]: `By model`,
  [`<div class="empty sm">这段时间没有</div>`]: `<div class="empty sm">None in this period</div>`,
  [`按项目、任务`]: `By project and task`,
  [`主任务的数字包含它派出去的人；点任务可以打开`]: `A lead task's numbers include its delegated workers; click a task to open it`,
  [`项目 / 任务`]: `Project / task`,
  [`（没有项目）`]: `(no project)`,
  [`个任务`]: `tasks`,
  [`，派出去`]: `, delegated`,
  [`人`]: ``,
  [`派出去`]: `delegated`,
  [`人，自己`]: `, itself`,
  [`<div class="empty sm">这段时间没有任务用过</div>`]: `<div class="empty sm">No tasks used tokens in this period</div>`,
  [`只算在 YOLO ADE 里开的本机 Claude Code、Codex、Gemini 任务，数字来自它们自己的对话记录；「今天」按这台电脑的时区算。读缓存是每一步把上下文重新读一遍，量大但一般按输入价的十分之一算。`]: `Counts only local Claude Code, Codex and Gemini tasks opened in YOLO ADE, from their own conversation logs; “today” uses this Mac's time zone. Cache reads re-read the context on every step — large volumes, usually billed at a tenth of the input price.`,
  [`个任务没算进来（远程机器上的、还没开始就关掉的，或 Kimi、Cursor 这类还读不到记录的）。`]: `tasks not counted (on remote machines, closed before starting, or Kimi/Cursor whose logs can't be read yet).`,
  [`的数据`]: `data`,
  [`<div class="empty">还没有模型</div>`]: `<div class="empty">No models yet</div>`,
  [`免费重置：读不到（`]: `Free reset: unavailable (`,
  [`免费重置：没有`]: `Free reset: none`,
  [`免费重置 ·`]: `Free reset ·`,
  [`前有效`]: `valid until`,
  [`">重置`]: `">Reset`,
  [`用掉这次免费重置？`]: `Use this free reset?`,
  [`Codex 的周额度会清零重来`]: `Codex's weekly quota starts over`,
  [`（现在用了`]: ` (used now`,
  [`%，原本`]: `%, originally`,
  [`。这次机会只有一次，用了就没了。`]: `. You only get this once — after it's used it's gone.`,
  [`先不用`]: `Not now`,
  [`在重置…`]: `Resetting…`,
  [`Codex 周额度已重置`]: `Codex weekly quota reset`,
  [`现在没用掉额度，不用重置（次数没扣）`]: `No quota used right now, no need to reset (not consumed)`,
  [`这次重置已经没了`]: `This reset is no longer available`,
  [`这次重置之前已经用过了`]: `This reset was already used`,
  [`结果：`]: `Result: `,
  [`重置没成功：`]: `Reset failed: `,
  [`看一下这个项目的结构，讲给我听`]: `Look at this project's structure and explain it to me`,
  [`排查一个问题：`]: `Investigate an issue: `,
  [`整理一下最近的改动，写个说明`]: `Summarize the recent changes in a short write-up`,
  [`想让它做什么？（回车开始，Shift+回车换行）`]: `What should it do? (Enter to start, Shift+Enter for a new line)`,
  [`开始`]: `Start`,
  [`回车`]: `Enter`,
  [`自动试了一遍`]: `Tested automatically`,
  [`的模型`]: `models`,
  [`试完了`]: `done`,
  [`个用不了，已隐藏`]: `unusable, hidden`,
  [`检测失败：`]: `Check failed: `,
  [`这台机器还没给你开免密登录`]: `Passwordless login to this machine isn't set up yet`,
  [`点「在终端里配置」，会打开系统终端运行`]: `Click “Set up in Terminal” to open Terminal and run`,
  [`，输一次那台机器的登录密码就行。弄好了回来点「再试一次」。`]: `; enter that machine's login password once. Then come back and click “Try again”.`,
  [`在终端里配置`]: `Set up in Terminal`,
  [`第一次连这台机器，要先确认它的指纹`]: `First connection to this machine — confirm its fingerprint`,
  [`点「在终端里确认」，看到 “Are you sure you want to continue connecting” 时输入 yes 回车。弄好了回来点「再试一次」。`]: `Click “Confirm in Terminal”, type yes and press Enter at “Are you sure you want to continue connecting”. Then come back and click “Try again”.`,
  [`在终端里确认`]: `Confirm in Terminal`,
  [`这台机器的指纹变了`]: `This machine's fingerprint changed`,
  [`可能重装过系统或换了机器。确认是你自己的机器后，点下面按钮清掉旧记录、重新确认一次。`]: `It may have been reinstalled or replaced. Once you're sure it's yours, use the button below to clear the old record and confirm again.`,
  [`在终端里处理`]: `Fix in Terminal`,
  [`连不到这个地址`]: `Can't reach this address`,
  [`看看：地址写对了没有；那台机器开着没有；Tailscale 这类组网工具连上没有；那台机器的「系统设置 → 通用 → 共享 → 远程登录」打开没有。`]: `Check: the address is right; the machine is on; Tailscale or similar is connected; “System Settings → General → Sharing → Remote Login” is on.`,
  [`地址格式不对`]: `Invalid address format`,
  [`写成 用户名@IP，比如 me@192.168.1.20。`]: `Write it as user@IP, e.g. me@192.168.1.20.`,
  [`连上了，但那台机器的环境不对`]: `Connected, but the machine's environment is wrong`,
  [`那台机器的登录 shell 得是 zsh（macOS 默认就是）。`]: `Its login shell must be zsh (the macOS default).`,
  [`连接失败`]: `Connection failed`,
  [`看下面 ssh 报的原始错误。`]: `See the raw ssh error below.`,
  [`填一下 用户名@IP`]: `Enter user@IP`,
  [`连上了，那台机器上的模型也查好了`]: `Connected, and the models on that machine are checked`,
  [`终端已经打开了，弄好了回来点「再试一次」`]: `Terminal is open — come back and click “Try again” when done`,
  [`移除「`]: `Remove “`,
  [`只是 ADE 不再连它，那台机器上的东西都不动。以后想用，再加回来就行。`]: `ADE just stops connecting to it; nothing on that machine is touched. Add it back any time.`,
  [`取消`]: `Cancel`,
  [`编辑「`]: `Edit “`,
  [`名字<input id="rname" value="`]: `Name<input id="rname" value="`,
  [`" placeholder="比如：数据分析">`]: `" placeholder="e.g. Data analysis">`,
  [`一句话职责<input id="rduty" value="`]: `One-line duty<input id="rduty" value="`,
  [`" placeholder="比如：拉数、出报表、找异常">`]: `" placeholder="e.g. pull data, build reports, spot anomalies">`,
  [`用哪些模型`]: `Models to use`,
  [`从上往下用，第一个用不了就换下一个`]: `Tried top to bottom; if one is unavailable the next is used`,
  [`data-tip="上移">↑`]: `data-tip="Move up">↑`,
  [`data-tip="下移">↓`]: `data-tip="Move down">↓`,
  [`" data-tip="去掉">✕`]: `" data-tip="Remove">✕`,
  [`<div class="sub">没选：跟这个任务的主 agent 用一样的模型（工具、型号、档位都一样）</div>`]: `<div class="sub">None selected: uses the same model as the task's lead agent (same tool, model and effort)</div>`,
  [`再加一个`]: `Add another`,
  [`详细说明`]: `Details`,
  [`开任务时会加在你的问题前面，比如：先看 README 和 docs/，改代码前先讲方案`]: `Added before your request when a task starts, e.g. read README and docs/ first; explain the plan before changing code`,
  [`<button class="link danger" data-role-del>恢复默认</button>`]: `<button class="link danger" data-role-del>Reset to default</button>`,
  [`<button class="link danger" data-role-del>删除角色</button>`]: `<button class="link danger" data-role-del>Delete role</button>`,
  [`保存`]: `Save`,
  [`给角色起个名字`]: `Give the role a name`,
  [`已保存`]: `Saved`,
  [`保存失败：`]: `Save failed: `,
  [`已恢复默认`]: `Reset to default`,
  [`已删除`]: `Deleted`,
  [`已放进回收站，7 天内能拿回来`]: `Moved to trash; you can restore it within 7 days`,
  [`回收站`]: `Trash`,
  [`恢复`]: `Restore`,
  [`彻底删除`]: `Delete forever`,
  [`（运行 handoff.sh 时加环境变量 HANDOFF_MINI=`]: ` (when running handoff.sh, set HANDOFF_MINI=`,
  [`用 mini-handoff 把这个任务交给`]: `Use mini-handoff to hand this task to`,
  [`：按 SKILL 的模板写好 .handoff/HANDOFF.md，再 handoff.sh send，最后告诉我提交号和那边开始了没有。`]: `: write .handoff/HANDOFF.md from the SKILL template, run handoff.sh send, then tell me the commit and whether the other side has started.`,
  [`已经让 Claude 去交接给`]: `Asked Claude to hand off to`,
  [`了`]: ``,
  [`用 mini-handoff 把`]: `Use mini-handoff to take the work on`,
  [`上的活收回本机`]: `back to this Mac`,
  [`，等它跑完当前这轮再收（take -w）`]: `, after it finishes the current round (take -w)`,
  [`：按 SKILL 的「收回来」核实它做的改动，然后跟我汇报做了什么、有没有卡住、接下来本机做什么。`]: `: verify its changes per the SKILL's “take back” section, then report what was done, whether it got stuck, and what this Mac does next.`,
  [`已经让 Claude 去收回了`]: `Asked Claude to take it back`,
  [`正在暂停`]: `Pausing`,
  [`已暂停`]: `Paused`,
  [`的交接日志`]: `handoff log`,
  [`还没有日志`]: `No log yet`,
  [`分支 `]: `Branch `,
  [`先建一个项目`]: `Create a project first`,
  [`远程项目暂时开不了终端`]: `Remote projects can't open a terminal yet`,
  [`终端 ·`]: `Terminal ·`,
  [`就是`]: `is`,
  [`自己的窗口，在这里打字和在终端里用它一样`]: `'s own window — typing here is the same as using it in a terminal`,
  [`打不开终端：`]: `Can't open terminal: `,
  [`项目名`]: `Project name`,
  [`比如：风控看板、新的小游戏`]: `e.g. risk dashboard, a new mini game`,
  [`代码在哪`]: `Where's the code`,
  [`（可选）`]: ` (optional)`,
  [`<button class="ghost" data-close-modal>取消</button>`]: `<button class="ghost" data-close-modal>Cancel</button>`,
  [`创建项目`]: `Create project`,
  [`<span class="dmain">主目录</span>`]: `<span class="dmain">Main folder</span>`,
  [`">设为主目录`]: `">Make main`,
  [`">去掉`]: `">Remove`,
  [`-add data-tip="按住 ⌘ 可以一次选好几个">`]: `-add data-tip="Hold ⌘ to pick several at once">`,
  [`再选`]: `Add more`,
  [`选文件夹`]: `Choose folder`,
  [`不选就在`]: `Leave empty to create one in`,
  [`新建一个。前端、后端分开放的，一次把几个文件夹都选上（按住 ⌘），任务里都能改。`]: `. Frontend and backend in separate folders? Select them all at once (hold ⌘) — tasks can edit all of them.`,
  [`项目「`]: `Project “`,
  [`」也用这个文件夹。可以再建一个，两个项目的任务各管各的，改的是同一份代码。`]: `” also uses this folder. You can create another one — the two projects' tasks are separate but edit the same code.`,
  [`这个文件夹在项目「`]: `This folder is inside project “`,
  [`」里面。可以建，两个项目的任务各管各的，但改的是同一份代码。`]: `”. You can create it — the two projects' tasks are separate but edit the same code.`,
  [`」在这个文件夹里面。可以建，两个项目的任务各管各的，但改的是同一份代码。`]: `” is inside this folder. You can create it — the two projects' tasks are separate but edit the same code.`,
  [`任务在主目录里开，其他几个目录也都能改。ADE 只显示你在这里新开的任务，以前的会话不会混进来。`]: `Tasks start in the main folder and can edit the other folders too. ADE only shows tasks you start here; older sessions won't mix in.`,
  [`ADE 只显示你在这里新开的任务，以前的会话不会混进来。`]: `ADE only shows tasks you start here; older sessions won't mix in.`,
  [`新建项目`]: `New project`,
  [`先给项目起个名字`]: `Give the project a name first`,
  [`创建中…`]: `Creating…`,
  [`创建失败：`]: `Create failed: `,
  [`先建个项目`]: `Create a project first`,
  [`起个名字就行，目录可以不选。建好之后说说要做什么，ADE 会叫模型来做。`]: `Just give it a name; the folder is optional. Then say what you want done and ADE gets a model on it.`,
  [`\r\n\x1b[90m—— shell 已退出，点右上角 ↻ 重开 ——\x1b[0m\r\n`]: `\r\n\x1b[90m—— shell exited, click ↻ at top right to reopen ——\x1b[0m\r\n`,
  [`\r\n\x1b[90m—— 已退出 ——\x1b[0m\r\n`]: `\r\n\x1b[90m—— exited ——\x1b[0m\r\n`,
  [`启动失败：`]: `Failed to start: `,
  [`正在准备`]: `Preparing code on`,
  [`上的代码…`]: `…`,
  [`上这个仓库正在交接跑，先「收回本机」或「暂停」再开`]: `: this repository is being run via handoff — “Take back” or “Pause” first`,
  [`拉不下这个仓库，看看那台机器有没有这个 git 地址的权限`]: `Can't clone this repository; check that machine has access to this git URL`,
  [`的 ~/handoff/`]: `'s ~/handoff/`,
  [`里有没提交的改动，没切分支，接着用那边现在的代码（`]: ` has uncommitted changes; didn't switch branch, using the code there as is (`,
  [`分支还没推到 origin，`]: ` branch isn't pushed to origin yet, `,
  [`上用的是`]: ` is using`,
  [`上的`]: `'s`,
  [`和 origin 分叉了，没动它，用的是那边现在的代码（`]: ` diverged from origin; left untouched, using the code there as is (`,
  [`本机还有`]: `This Mac still has`,
  [`个文件没提交`]: `uncommitted files`,
  [`个提交没推送`]: `unpushed commits`,
  [`上看不到`]: `can't see`,
  [`准备不了：`]: `Can't prepare: `,
  [`回到最新`]: `Back to latest`,
  [`的对话记录还读不了，在下面的终端里看（⌘J）`]: `'s conversation log can't be read yet — see the terminal below (⌘J)`,
  [`还没有消息`]: `No messages yet`,
  [`用了技能「`]: `Used skill “`,
  [`看说明`]: `View details`,
  [`看了`]: `Viewed`,
  [`阶段进展`]: `Progress`,
  [`" data-tip="点一下在右边看「`]: `" data-tip="Click to see “`,
  [`」和主 agent 的来往">`]: `”'s exchanges with the lead on the right">`,
  [`重启打断`]: `interrupted by restart`,
  [`出错`]: `error`,
  [`说完没交回`]: `stopped without handing back`,
  [`原因不明`]: `unknown reason`,
  [`展开`]: `Expand`,
  [`ADE 转给主 agent 的子任务进展`]: `Sub-task updates ADE forwarded to the lead`,
  [`主任务派的活　<time data-at="`]: `Assigned by the lead　<time data-at="`,
  [`你`]: `You`,
  [`" data-tip="还有`]: `" data-tip="`,
  [`个角色">+`]: ` more roles">+`,
  [`件">+`]: ` tasks">+`,
  [`件活`]: `tasks`,
  [`件在干活`]: `working`,
  [`件交回了`]: `handed back`,
  [`最近`]: `Latest`,
  [`最近：`]: `Latest: `,
  [`以前主 agent 每件活开一个子任务；以后同一个角色只有一个人，活都交给它。点一件看它和主 agent 的来往。`]: `The lead used to open a sub-task per job; now each role has one worker who gets all its work. Click one to see its exchanges with the lead.`,
  [`6 小时前就做完的`]: `finished over 6 hours ago`,
  [`个在干活`]: `working`,
  [`发来`]: `sent`,
  [`交回`]: `handed back`,
  [`提问`]: `asked`,
  [`它回复`]: `It replied`,
  [`它说`]: `It said`,
  [`你派的`]: `You assigned`,
  [`你说`]: `You said`,
  [`主 agent 派活`]: `Lead assigned`,
  [`主 agent 让它改`]: `Lead asked to revise`,
  [`在返工`]: `Reworking`,
  [`在问`]: `Asking`,
  [`条`]: ``,
  [`正在：`]: `Now: `,
  [`在想…`]: `Thinking…`,
  [`<div class="sub">还没有来往记录</div>`]: `<div class="sub">No exchanges yet</div>`,
  [`正在干活`]: `Working`,
  [`">这一轮`]: `">This round`,
  [`它找的帮手`]: `Helpers it brought in`,
  [`轮　从派出去到现在`]: `rounds　since dispatch`,
  [`和主 agent 的来往`]: `Exchanges with the lead`,
  [`">看 HTML 汇报`]: `">View HTML report`,
  [`">交叉评审`]: `">Cross-review`,
  [`">进到它的对话`]: `">Open its conversation`,
  [`步`]: `steps`,
  [`打断`]: `Interrupt`,
  [`已经跑了 <b data-tick="`]: `Running for <b data-tick="`,
  [`" data-tip="停下手上这一步，对话还在，接着跟它说怎么改">`]: `" data-tip="Stop the current step; the conversation stays, then tell it what to change">`,
  [`它说要接着做，但这一轮已经停了，现在没人在做`]: `It said it would carry on, but this turn has ended — nobody is working on it`,
  [`让它接着做`]: `Make it continue`,
  [`让它继续`]: `Tell it to continue`,
  [`继续（你刚才停住了，接着做没做完的）`]: `Continue (you stalled; carry on with what is unfinished)`,
  [`这一轮做完了`]: `This turn is done`,
  [`用了`]: `Took`,
  [`这一轮说完了，后台命令还在跑`]: `Turn finished; background commands still running`,
  [`在等你说话`]: `Waiting for you`,
  [`发送中…`]: `Sending…`,
  [`" data-tip="点一下就发出去">`]: `" data-tip="Click to send">`,
  [`选一个，或者直接写你的回答（回车发送）`]: `Pick one, or type your answer (Enter to send)`,
  [`">它在问：`]: `">It's asking: `,
  [`要你选一下`]: `Please choose`,
  [`">确认（回车）`]: `">Confirm (Enter)`,
  [`">取消（Esc）`]: `">Cancel (Esc)`,
  [`它在问你`]: `It's asking you`,
  [`个问题`]: `questions`,
  [`已选`]: `Selected`,
  [`点一个就发出去，`]: `Click one to send it, `,
  [`也可以直接在下面写`]: `or just type below`,
  [`>提交`]: `>Submit`,
  [`" data-tip="去掉">`]: `" data-tip="Remove">`,
  [`\n\n附件（请打开看）：\n`]: `\n\nAttachments (please open them):\n`,
  [`粘贴的图片-`]: `pasted-image-`,
  [`打不开：`]: `Can't open: `,
  [`（文件不在了，或者不在家目录 / 临时目录下）`]: ` (the file is gone, or it's outside your home / temp folders)`,
  [`刷新`]: `Refresh`,
  [`">在浏览器打开`]: `">Open in browser`,
  [`还没生成`]: `Not generated yet`,
  [`它写好了这里会自动打开，不用关掉`]: `It opens here automatically once written — no need to close`,
  [`找不到这个子任务了`]: `This sub-task no longer exists`,
  [`秒`]: `s`,
  [`分`]: `m`,
  [`小时`]: `h`,
  [`打断它手上这一步`]: `Interrupt the current step`,
  [`发送`]: `Send`,
  [`多个标签用空格隔开，比如：排查 杂事`]: `Separate tags with spaces, e.g. debugging chores`,
  [`已复制`]: `Copied`,
  [`">关联目录…`]: `">Linked folders…`,
  [`">重命名`]: `">Rename`,
  [`">在下面加分割线`]: `">Add divider below`,
  [`">从 ADE 移出`]: `">Remove from ADE`,
  [`" placeholder="分割线上的字（可以不写）" maxlength="20">`]: `" placeholder="Divider label (optional)" maxlength="20">`,
  [`">改分割线上的字`]: `">Edit divider label`,
  [`">删掉分割线`]: `">Delete divider`,
  [`」的关联目录`]: `” linked folders`,
  [`项目目录是`]: `The project folder is`,
  [`。加在这里的目录，以后新开的任务都能改。`]: `. Folders added here can be edited by any new task.`,
  [`重命名项目`]: `Rename project`,
  [`">保存`]: `">Save`,
  [`从 ADE 移出「`]: `Remove “`,
  [`只是在 ADE 里不显示了，任务列表也会一起清掉。文件和模型自己的会话记录都不会删。`]: `It just stops showing in ADE, along with its task list. Files and the models' own session logs aren't deleted.`,
  [`">移出`]: `">Remove`,
  [`补齐了`]: `Added`,
  [`个，两边都能用了`]: `— usable in both now`,
  [`两边已经都有了`]: `Already in both`,
  [`技能「`]: `Skill “`,
  [`这个任务不交叉评审了`]: `This task won't be cross-reviewed`,
  [`交叉评审打开了：改动较大时自动审，小改动不审`]: `Cross-review on: large changes are reviewed automatically, small ones are not`,
  [`保存好了，之后新开的任务都能用这些目录`]: `Saved — new tasks can use these folders`,
  [`接着做你刚才说的这些，一件件做完；全部做完、或者真需要我定的时候再停下来回我`]: `Carry on with what you just said, one by one; only stop and reply when it's all done or you really need my decision`,
  [`在交接…`]: `Handing over…`,
  [`交接好了，新任务在读交接说明，接着做`]: `Handed over — the new task is reading the note and continuing`,
  [`">打开`]: `">Open`,
  [`复制链接`]: `Copy link`,
  [`复制路径`]: `Copy path`,
  [`" data-tip="像在终端里按 Esc：停下手上这一步，对话还在，接着跟它说怎么改">打断`]: `" data-tip="Like pressing Esc in a terminal: stops the current step; the conversation stays, then tell it what to change">Interrupt`,
  [`取消归档`]: `Unarchive`,
  [`归档`]: `Archive`,
  [`">从 ADE 删除`]: `">Delete from ADE`,
  [`重命名任务`]: `Rename task`,
  [`" data-ok>保存`]: `" data-ok>Save`,
  [`从 ADE 删除「`]: `Delete “`,
  [`它派出去的子任务也一起删。先放进回收站，7 天内能拿回来，之后自动删掉。代码和模型自己的对话记录都不动。`]: `Its delegated sub-tasks go too. It goes to the trash first and can be restored for 7 days, then it is deleted automatically. Your code and the model's own conversation history are not touched.`,
  [`" data-ok>删除`]: `" data-ok>Delete`,
  [`已归档，在列表最下面「已归档」里`]: `Archived — see “Archived” at the bottom of the list`,
  [`已放回列表`]: `Back in the list`,
  [`打断了，接着跟它说怎么改`]: `Interrupted — tell it what to change`,
  [`改好了`]: `Done`,
  [`读取角色和技能失败：`]: `Failed to load roles and skills: `,
  [`拖动调宽度，双击恢复`]: `Drag to resize, double-click to reset`,
  [`自动更新开了：每 6 小时检查一次`]: `Auto-update on: checks every 6 hours`,
  [`自动更新关了，要升级就点「检查更新」`]: `Auto-update off — click “Check for updates” to update`,
});

// 后端写好的中文句子（状态、步骤、出错说明）：按样子换成英文。_tb(s) 用
const EN_RE = [
  [/^没起来：终端一开就关了$/, `Didn't start: the terminal closed right away`],
  [/^没起来：/, `Didn't start: `],
  [/^出错了：/, 'Error: '], [/^出错：/, 'Error: '],
  [/^连接被拦下了，可能是代理没开或防火墙拦截/, 'Connection blocked — the proxy may be off, or a firewall is in the way'], [/^代理连不上/, `Can't reach the proxy`], [/^回复到一半断了/, 'The reply was cut off'], [/^模型那边太忙/, 'The model is overloaded'],
  [/^请求太多，被限流了/, 'Rate limited'], [/^网络不通/, 'No network'], [/^模型服务出错/, 'Model service error'], [/，正在自动重试/, ' — retrying automatically'], [/（第 (\d+)\/(\d+) 次）/, ' ($1 of $2)'], [/（第 (\d+) 次）/, ' (try $1)'],
  [/^被 Claude 的安全检查拦下了，没有执行$/, `Blocked by Claude's safety check; not run`], [/^自动权限检查没给出结果，没有执行$/, 'The automatic permission check gave no result; not run'],
  [/^自动权限检查要它重新提交一次，没有执行$/, 'The automatic permission check asked for it to be resubmitted; not run'], [/^会话中途断了，这一步做没做完不清楚$/, 'The session was cut off; unclear whether this step finished'],
  [/（登录或额度的问题，ADE 不会自动重试，要你处理）/, ' (login or quota problem — ADE won\'t retry, needs you)'],
  [/（停下来了，ADE 过一会儿会自动让它接着做）/, ' (stopped — ADE will make it continue shortly)'],
  [/（停下来后 ADE 会自动重试）/, ' (ADE will retry once it stops)'],
  [/^命令「(.+)」跑了 (\d+) 分钟还没完，可能卡住了$/, 'Command “$1” has run for $2 min without finishing — may be stuck'],
  [/^已经想了 (\d+) 分钟还没有新步骤，可能卡住了$/, 'Thinking for $1 min with no new step — may be stuck'],
  [/^已经 (\d+) 分钟没动静了/, 'No progress for $1 min'], [/，屏幕停在「(.*)」$/, '; screen stuck at “$1”'],
  [/^自动压缩了一次上下文(（压缩前 (\d+)k）)?：之前的细节它只记得摘要$/, (m, a, k) => `Context was compacted automatically${k ? ` (was ${k}k)` : ''}: earlier details are only kept as a summary`],
  [/^按 \/compact 压缩了一次(（压缩前 (\d+)k）)?：之前的细节它只记得摘要$/, (m, a, k) => `Compacted with /compact${k ? ` (was ${k}k)` : ''}: earlier details are only kept as a summary`],
  [/^压缩了一次上下文(（压缩前 (\d+)k）)?：之前的细节它只记得摘要$/, (m, a, k) => `Context was compacted${k ? ` (was ${k}k)` : ''}: earlier details are only kept as a summary`],
  [/^运行 /, 'Run '], [/^读取 /, 'Read '], [/^读 /, 'Read '], [/^修改 /, 'Edit '], [/^改 /, 'Edit '], [/^写入 /, 'Write '],
  [/^搜索网页 /, 'Web search '], [/^打开网页 /, 'Open page '], [/^搜索 /, 'Search '], [/^派了个帮手：/, 'Started a helper: '],
  [/^在网页里找 /, 'Find in page '], [/^问你：/, 'Asking you: '],
  [/^修改文件$/, 'Edit files'], [/^更新计划$/, 'Update plan'], [/^等结果$/, 'Wait for result'], [/^打开网页$/, 'Open page'], [/^查网页$/, 'Browse'],
  [/^等命令输出$/, 'Wait for command output'], [/^整理查到的资料$/, 'Summarize findings'], [/^看时间$/, 'Check time'], [/^运行脚本$/, 'Run script'],
  [/（贴了一张图）/, '(pasted an image)'], [/（贴了 (\d+) 张图）/, '(pasted $1 images)'],
];
function _tb(s) {
  if (LANG !== 'en' || typeof s !== 'string') return s;
  if (EN[s] != null) return EN[s];
  for (const [re, to] of EN_RE) s = s.replace(re, to);
  return s;
}
Object.assign(EN, {
  [`按你建议的`]: `Go with your suggestion`, [`另一种`]: `The other one`, [`用另一种做法`]: `Use the other approach`,
  [`（推荐）`]: ` (recommended)`, [`选`]: `Pick`, [`展开这`]: `Show these`, [`个问题`]: `questions`,
});
Object.assign(EN, { [`条里的`]: `, question` });
Object.assign(EN, { [`补充一句（可以不填）`]: `Add a note (optional)`, [`在这里回这一条，可以粘贴截图`]: `Reply to this one here; you can paste a screenshot` });
Object.assign(EN, { [`之前用`]: `Earlier, with`, [`聊了`]: `—`, [`轮`]: `rounds`, [`展开看`]: `Show`, [`从这里起换成`]: `From here on:`, [`接着做`]: `takes over` });
Object.assign(EN, { [`点一下跳回这句`]: `Click to jump back to it` });
Object.assign(EN, { [`其他…`]: `Other…`, [`填`]: `Fill in`, [`做完了`]: `Done` });
Object.assign(EN, { [`做了一段`]: `— a short stretch` });
Object.assign(EN, { [`图`]: `img`, [`文件`]: `file` });
Object.assign(EN, { [`帮手`]: `Helper`, [`收起早做完的帮手`]: `Hide finished helpers`, [`个帮手早做完了`]: `more helpers finished earlier` });
Object.assign(EN, { [`在读改动…`]: `Loading changes…`, [`改动太长，后面的没显示`]: `Too long — the rest isn't shown`, [`这个文件被删掉了`]: `This file was deleted`, [`新建的文件`]: `New file`, [`记录里没留下具体改了哪几行`]: `The log doesn't say which lines changed`, [`个文件，在下面的步骤里`]: `more files, in the steps below` });
Object.assign(EN, { [`步没成`]: `failed` });
Object.assign(EN, { [`个帮手`]: `helpers`, [`展开帮手`]: `Show helpers`, [`收起帮手`]: `Hide helpers` });
EN_RE.push(
  [/（登录或授权的问题，ADE 不会自动重试，要你处理）/, ' (login or auth problem — ADE won\'t retry, needs you)'],
  [/（额度或限流，ADE 会隔几分钟再试，越隔越久，一直试到恢复）/, ' (quota or rate limit — ADE keeps retrying, at growing intervals)'],
  [/（停下来了，ADE 过一会儿会自动让它接着做，没好就越隔越久接着试）/, ' (stopped — ADE will make it continue, retrying at growing intervals)'],
  [/（停下来后 ADE 会自动重试，没好就越隔越久接着试）/, ' (ADE will retry once it stops, at growing intervals)'],
);
Object.assign(EN, { [`已选`]: `Picked`, [`2 秒后发出`]: `sending in 2 s`, [`撤销`]: `Undo` });
Object.assign(EN, { [`我睡觉了，按最佳实践来处理问题吧，不要碰线上的代码和配置`]: `I'm going offline. Handle things with best practices and don't touch production code or config.`, [`我先睡了`]: `I'm off`, [`右键改这句话`]: `Right-click to edit the message`, [`点「我先睡了」时发的话：`]: `Message sent by "I'm off":` });
Object.assign(EN, { [`看最近几步`]: `Show recent steps`, [`更早还有`]: `Earlier:` });
Object.assign(EN, { [`没找到`]: `No match`, [`只装在 Codex`]: `Codex only`, [`只装在 Claude Code`]: `Claude Code only`, [`个只装在一边`]: `installed on one side only`, [`两边都装上`]: `Install on both`, [`搜技能`]: `Search skills` });
Object.assign(EN, { [`自己的窗口`]: `own window`, [`再开一个 shell`]: `New shell`, [`在这里打字和在终端里用它一样`]: `Typing here is the same as using it in a terminal`, [`重开这个 shell`]: `Restart this shell` });
Object.assign(EN, { [`这一轮用了`]: `turn took`, [`在等`]: `Waiting for`, [`交回`]: `to hand back` });
Object.assign(EN, { [`放到下面`]: `Dock at bottom`, [`放到右边`]: `Dock on the right`, [`换位置`]: `Move`, [`拖动调大小`]: `Drag to resize` });
Object.assign(EN, { [`复制链接`]: `Copy link` });
Object.assign(EN, { [`复制这条`]: `Copy message` });
Object.assign(EN, Object.fromEntries(Object.entries({ [`收到`]: `From`, [`等`]: `and more,`, [`阶段进展`]: `progress`, [`停下来了`]: `stopped`, [`的终端关了`]: `terminal closed`, [`在等用户确认`]: `waiting for you` }).filter(([k]) => !(k in EN))));
Object.assign(EN, { [`它在问：`]: `It is asking: `, [`看它在做什么`]: `See what it is doing`, [`回给它；下面输入框是跟主 agent 说的`]: `goes to it; the box below talks to the lead` });
Object.assign(EN, { [`你确认过了，接着干`]: `you confirmed, carrying on` });
Object.assign(EN, Object.fromEntries(Object.entries({ [`在问你`]: ` is asking you`, [`在问：`]: ` is asking: ` }).filter(([k]) => !(k in EN))));
Object.assign(EN, { [`免费重置：在读…`]: `Free reset: loading…`, [`在浏览器里登录 Codex，登录完这里会自己刷新`]: `Log in to Codex in your browser; this refreshes when you're done`, [`免费重置：读不到，Codex 的登录过期了`]: `Free reset: can't read it, Codex login has expired`, [`免费重置：这次没读到`]: `Free reset: couldn't read it this time`, [`重新登录 Codex`]: `Log in to Codex again`, [`再读一次`]: `Try again`, [`Codex 重新登录好了`]: `Logged in to Codex again` });
Object.assign(EN, { [`排队中…`]: `Queued…`, [`它手上这一步做完就会收到`]: `It gets this when its current step finishes` });
Object.assign(EN, Object.fromEntries(Object.entries({ [`想让它重点看什么（不写就对照你的要求全面看）`]: `What should it focus on? (leave empty to check everything against your requests)`, [`在看要审的内容…`]: `Loading what will be reviewed…`, [`审的是`]: `Reviewing`, [`改动`]: `Changes`, [`个文件`]: `files`, [`没看到改动`]: `no changes found`, [`个提交`]: `commits`, [`对照你的要求`]: `Checked against your requests`, [`最初的 + 后来说的`]: `original + later`, [`（没有内容）`]: `(nothing)`, [`），按「必须改 / 建议改」列问题，审完交回给主 agent。`]: `), lists must-fix / should-fix issues and hands back to the lead.` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`发给：`]: `To: `, [`主 agent`]: `lead`, [`它来决定怎么做、派给谁`]: `decides what to do and who does it`, [`输入框里的话发给`]: `Send messages to`, [`输入框里的话发给谁：直接发给正在做这件事的人，主 agent 不用再转一遍`]: `Who gets your messages: send straight to whoever is doing the work, no relay through the lead`, [`直接跟「`]: `Talk to `, [`」说…（回车发送）`]: ` directly… (Enter to send)`, [`已发给「`]: `Sent to `, [`子任务`]: `sub-task` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`几个问题都选好了，点「提交」`]: `All questions answered; click Submit`, [`还有`]: `Still`, [`个问题没选，先在上面选好`]: `question(s) unanswered; pick them above first` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`你选的那个人已经没在跑了，话没发出去；看一下发给谁再发`]: `The one you chose is no longer running; message not sent. Pick who to send to.` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`打断了，在等你说话`]: `Interrupted; waiting for you`, [`你处理了它的确认`]: `you handled its prompt` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`还没送到：它的终端起来又关了`]: `Not delivered yet: its terminal started and closed`, [`，ADE 在重试`]: `; ADE is retrying`, [`取回`]: `Take back` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`这一轮停了，有事等你处理`]: `Stopped; something needs you`, [`有事等你处理`]: `Something needs you` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`个任务要你处理`]: `tasks need you`, [`它的终端没开着：在输入框里接着跟它说就行`]: `Its terminal isn’t open; just reply in the input box` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`没交回的`]: `Not handed back` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`发出去了，但 Codex 没说结果；看一下用量变了没有`]: `Sent, but Codex didn’t report the result; check whether usage changed` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`已选，正在交给它…`]: `Picked, passing it on…`, [`选了：`]: `Picked: `, [`选了：确认`]: `Picked: confirm`, [`选了：取消`]: `Picked: cancel`, [`回给「`]: `To “` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [` 问你`]: ` is asking you`, [` 在问：`]: ` asks: `, [`它没停下，接着在做；`]: `It keeps working meanwhile; ` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`打断`]: `Stop`, [`排队发送`]: `Queue`, [`打断它手上这一步，对话还在`]: `Stop the current step; the chat stays`, [`它在干活：这句先排着，手上这步做完就收到`]: `It’s working: this waits until the current step finishes`, [`暂存`]: `Stash`, [`暂存了的话：点开取回`]: `Stashed messages: open to restore`, [`把输入框里的话先存起来，空出来说别的`]: `Put what you typed aside for now`, [`暂存了，点输入框下面的「暂存」取回`]: `Stashed; get it back from “Stash” below the input`, [`暂存输入框里的话`]: `Stash what you typed`, [`点一条放回输入框`]: `Click one to put it back`, [`（输入框里的会先存起来）`]: ` (what’s in the box gets stashed first)`, [`还没有暂存的话`]: `Nothing stashed`, [`删掉`]: `Delete` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`更早还有对话 · 往前看`]: `Earlier messages · load more`, [`在读更早的…`]: `Loading earlier…` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`在这里写`]: `Write here`, [`不用`]: `Skip` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`使用说明`]: `Guide`, [`更新内容`]: `What's new`, [`怎么用`]: `How to`, [`历史版本`]: `Earlier versions`, [`当前版本`]: `Installed`, [`正在打开…`]: `Opening…` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`用不了：`]: `Not usable: `, [`还没检测`]: `Not checked yet`, [`用不了`]: `Not usable`, [`个用不了`]: `not usable` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`用不了的`]: `Not usable:`, [`家`]: `tools` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({
  [`说明里写着已废弃`]: `marked deprecated`, [`是备份`]: `a backup copy`, [`没有说明，CLI 读不出来`]: `no description; CLIs can't load it`,
  [`90 天没用过`]: `unused for 90 days`, [`说明太长`]: `long description`, [`占地方`]: `large`,
  [`正在检查技能…`]: `Checking skills…`, [`正在统计最近 90 天用了几次…`]: `Counting uses over the last 90 days…`,
  [`按最近 90 天的对话统计`]: `Based on the last 90 days`, [`建议清理`]: `Suggested cleanup:`, [`没有要清理的`]: `Nothing to clean up`,
  [`技能说明一共约`]: `Skill descriptions total about`, [`字，每次对话都要带上`]: `characters, sent with every conversation`,
  [`重新统计`]: `Recount`, [`看看`]: `Show`, [`收起`]: `Hide`, [`移到技能垃圾`]: `Move to skill trash`,
  [`能恢复；各家 CLI 都不再加载`]: `Restorable; no CLI loads them meanwhile`, [`说明太长的`]: `Long descriptions:`,
  [`个（超过 400 字，用得上就留着，可以让 agent 精简说明）`]: `(over 400 characters; keep the useful ones, or have an agent trim them)`,
  [`技能垃圾`]: `Skill trash`, [`恢复`]: `Restore`, [`移到技能垃圾了`]: `Moved to skill trash:`, [`个，点「技能垃圾」能恢复`]: `— restore from Skill trash`,
  [`恢复了`]: `Restored`, [`个建议清理`]: `to clean up`,
}).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({
  [`已废弃`]: `deprecated`, [`备份`]: `backup`, [`坏了`]: `broken`, [`90 天没用`]: `unused 90 days`,
  [`删了`]: `Deleted`, [`撤销`]: `Undo`, [`正在统计…`]: `Counting…`, [`按最近 90 天的使用记录`]: `Based on the last 90 days`,
  [`，点这里重新统计`]: ` — click to recount`, [`个用不上`]: `unused`, [`全部删掉`]: `Delete all`, [`挑着删`]: `Pick`,
  [`技能都在用`]: `All skills in use`, [`垃圾桶`]: `Trash`, [`删`]: `Delete`, [`删掉（进垃圾桶，能恢复）`]: `Delete (to trash, restorable)`,
}).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({
  [`两台电脑`]: `Two Macs`, [`没开。选一台：项目、任务、对话记录两边自动同步，各用各的 AI 登录。`]: `Off. Pick a machine: projects, tasks and conversations sync both ways; each Mac keeps its own AI logins.`,
  [`正在同步…`]: `Syncing…`, [`上次同步`]: `Last sync`, [`：拿回`]: `: got`, [`条，推过去`]: `, sent`, [`条`]: ``, [`同步失败：`]: `Sync failed: `, [`还没同步过`]: `Not synced yet`,
  [`个任务两边都接着聊了，对话没合（两边各留一份）：`]: `tasks continued on both sides; conversations not merged (each side keeps its own):`,
  [`立即同步`]: `Sync now`, [`主：`]: `Primary: `, [`这台`]: `this Mac`, [`（两边都改了同一处时听主的）`]: ` (wins when both changed the same thing)`,
  [`每 2 分钟、或任务有改动时同步一次。那边正在跑的任务不往它的对话里写；两边都接着聊了的不合并，各留一份。`]: `Syncs every 2 min or when tasks change. Never writes into a conversation running on the other side; ones continued on both sides aren't merged.`,
  [`还没同步`]: `Not synced`, [`已同步`]: `Synced`, [`同步失败`]: `Sync failed`, [`在`]: `on`, [`跑`]: ``, [`正在`]: `Running on`, [`上跑`]: ``,
  [`那台机器上开着它的终端；在这边接着发，两边的对话会分叉`]: `Its terminal is open on that Mac; replying here would fork it`,
}).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`对这段说点什么，回车发送（Esc 取消）`]: `Say something about this, Enter to send (Esc to cancel)`, [`放到下面的输入框里接着写`]: `Put it in the reply box below`, [`放到输入框`]: `To reply box` }).filter(([k]) => !(k in EN))));
Object.assign(EN, Object.fromEntries(Object.entries({ [`置顶`]: `Pin`, [`取消置顶`]: `Unpin`, [`置顶了`]: `Pinned`, [`取消置顶了`]: `Unpinned` }).filter(([k]) => !(k in EN))));
Object.assign(EN, { [`正在做这一步`]: `Working on this step` });
Object.assign(EN, { [`收起这个窗口，只留 shell`]: `Hide this window, keep the shell`, [`在旁边打开这个任务里`]: `Open, next to the shell, this task's` });
Object.assign(EN, { [`接待替你处理的消息`]: `Messages your reception handled`, [`看全部`]: `See all`, [`收起，有新的再出来`]: `Hide until something new`, [`已回复`]: `Replied` });
Object.assign(EN, { [`同事`]: `Colleague`, [`先回了`]: `First reply`, [`接待回复`]: `Reception replied`, [`交给这个任务处理`]: `Hand to this task`, [`看接待`]: `Open reception`, [`同事发来的消息`]: `Message from a colleague`, [`接待已经回了`]: `The reception already replied`, [`把这条消息和接待的回复放进输入框，你补一句要它做什么再发`]: `Put this message and the reply in the input; add what you want and send`, [`看接待那边的全部消息和设置`]: `See all reception messages and settings` });
Object.assign(EN, { [`处理了消息`]: `handled a message`, [`你亲自回一句（以机器人身份发给对方），⌘↩ 发送`]: `Reply yourself (sent as the bot), ⌘↩ to send`, [`回复`]: `Reply`, [`回过去了`]: `Sent` });
Object.assign(EN, { [`输入框是空的，没东西可发`]: `The input box is empty`, [`它现在没在干活`]: `It isn't working right now`, [`发了`]: `Sent`, [`打断了`]: `Interrupted`, [`清掉了`]: `Cleared`, [`点了`]: `Clicked` });
Object.assign(EN, { [`屏幕上没找到`]: `Not on screen:`, [`放进输入框了，说「发送」就发给`]: `In the box; say “send” to send it to`, [`没找到任务`]: `No task named` });
Object.assign(EN, { [`像是说完了，2 秒后发送 · 接着说或点一下就不发`]: `Sounds finished; sending in 2s · keep talking or click to stop`, [`说完了，发了`]: `Sent` });
Object.assign(EN, { [`说完了？转完一圈就发 · 接着说或点一下就不发`]: `Done? Sends when the ring runs out · keep talking or click to stop` });
Object.assign(EN, { [`在整理…`]: `Tidying up…`, [`没整理成，字留着，你自己看一下再发`]: `Couldn't tidy it; the text is kept, check it and send yourself`, [`接着说，或者按回车发送`]: `Keep talking, or press Enter to send` });
Object.assign(EN, { [`保存地址`]: `Save address`, [`改地址`]: `Change address`, [`地址改好了，模型也重新查了`]: `Address updated, models re-checked`, [`连不上这台机器，下面的结果都是旧的`]: `Can't reach this machine; the results below are old`, [`这台机器检测失败`]: `Checking this machine failed`, [`那台机器关了、没连上内网，或者地址变了（组网工具会重新分 IP）。地址变了就点「改地址」。`]: `It's off, not on the network, or its address changed (mesh VPNs can reassign IPs). If the address changed, click "Change address".` });
Object.assign(EN, { [`还没查过那台电脑上的 AI`]: `Haven't checked the AIs on that computer yet`, [`检测`]: `Check`, [`能用`]: `Works`, [`还没试`]: `Not tried yet`, [`两边同步`]: `Syncing both ways`, [`勾上开始同步`]: `Tick to start syncing`, [`以谁为准`]: `Wins`, [`两边改了同一个设置时用它的`]: `when both change the same setting`, [`下面这些任务两边都接着聊了，对话没法合在一起，两边各留了一份（任务列表里会看到两个）：`]: `These tasks were continued on both computers. Conversations can't be merged, so each side kept its own copy (you'll see two in the task list):` });
Object.assign(EN, { [`编辑`]: `Edit`, [`保存`]: `Save`, [`改好了`]: `Saved`, [`双击编辑名字和地址`]: `Double-click to edit name and address` });
Object.assign(EN, { [`在看你说完没有…`]: `Checking if you're done…`, [`还没说完？接着说；要发就说「发了」或按回车`]: `Not done? Keep talking. To send, say "send it" or press Enter` });
Object.assign(EN, { [`在等消息`]: `Waiting for messages` });
Object.assign(EN, {
  [`你定了`]: `You decided`,
  [`处理这条消息时有一步要你同意才能做`]: `One step for this message needs your approval`,
  [`：`]: `: `,
  [`去批`]: `Review`,
  [`在小窗里点同意或拒绝，第一次要登录。消息里那张卡片也能批，批一处就行。`]: `Approve or reject in the window (sign in the first time). The card in the chat app works too; either one is enough.`,
  [`到消息里那张卡片上点同意或拒绝。`]: `Approve or reject on the card in the chat app.`,
  [`再补一句`]: `Add a reply`,
  [`你没来得及看，已经转到消息里，去那边答。答完这里会跟着收起。`]: `Moved to the chat app because it was waiting; answer there and this will close.`,
  [`定了就直接回给对方。`]: `Your decision is sent straight to them. `,
  [`消息里也有这张卡片，在哪边答都行，另一边会跟着变成已答。`]: `The same card is in the chat app; answer in either place and the other follows.`,
  [`定了会转告主任务。`]: `Your decision is passed to the main task.`,
  [`告诉你一声`]: `For your information`,
  [`等你定`]: `Needs your decision`,
  [`都不合适就自己写一句，⌘↩ 发送`]: `Or write your own answer, ⌘↩ to send`,
  [`写你的决定，⌘↩ 发送`]: `Write your decision, ⌘↩ to send`,
  [`已经回给对方了`]: `Sent to them`, [`选好了，正在回给对方`]: `Got it, sending it to them`, [`正在回给对方`]: `sending it to them`, [`已选`]: `Picked `, [`没发出去，再点一次：`]: ` was not sent, pick again: `,
  [`记下了`]: `Noted`,
  [`好`]: `OK`,
  "展开全文": "Show all",
  "写要说的话，@@ 选人（回车发送，Shift+回车换行）": "Write a message, @@ to pick people (Enter to send, Shift+Enter for a new line)",
  "选人": "Pick people",
  "问这方面的事，它查完替你回：": "about this, and it looks things up and replies for you: ",
  "接待": "Reception",
  "问了你": "asked you",
  "定了": "decided",
  "发给": "To",
  "跟接待说": "to the reception",
  "亲自回复": "replied in person",
  "先回了一句": "sent a first reply",
  "同意了": "approved",
  "没同意": "did not approve",
  "处理完了": "Done",
  "要你批": "Needs your approval",
  "打开审批": "Open approval",
  "会弹出一个小窗，在里面点同意或拒绝，第一次要登录。": "A small window opens; approve or reject there. Sign in the first time.",
  "要你定": "Your call",
  "已经转到消息里了，去那边选，选完这里会收起。": "Moved to your messages. Choose there and this will close.",
  "点了就把决定回给对方。": "Your choice is sent back to them.",
  "消息里也有这张卡片，在哪边选都行。": " The same card is in your messages; choose in either place.",
  "点了会转告主任务。": "Your choice is passed to the main task.",
  "推荐": "Recommended",
  "可多选": "Pick any",
  "自己写": "Write my own",
  "不用管": "Ignore",
  "你的决定": "Your decision",
  "去掉": "Remove",
  "还没选发给谁": "No recipient yet",
  "先选发给谁": "Pick a recipient first",
  "常联系的，也可以输入名字搜": "Frequent contacts, or type a name to search",
  "你同意了": "You approved",
  "你没同意": "You did not approve",
  "这条消息已经回完了，不批也不影响。": "This message has been answered; it is fine to leave this.",
  [`同意`]: `Approve`,
  [`不同意`]: `Decline`,
  [`正在提交…`]: `Submitting…`,
  [`同意了，接着做`]: `Approved, carrying on`,
  [`没同意，这步不做`]: `Declined, this step is skipped`,
  [`已经做了`]: `Done without asking`,
  [`消息里可能有不该外发的内容：`]: `The message may contain something that should not go out: `,
  [`。同意后马上发出`]: `. It goes out as soon as you approve`,
  [`不发`]: `Don't send`,
  [`同意了，正在发出`]: `Approved, sending`,
  [`没同意，这条不发`]: `Declined, it won't be sent`,
  [`等你同意后发出`]: `Goes out once you approve`,
});
// ADE 自己的新版
Object.assign(EN, {
  "有新版": "Update", "没更新成": "failed", "更新": "Update", "正在下载": "Downloading", "正在安装": "Installing", "YOLO ADE 有新版": "YOLO ADE update available:", "，点左下角的「更新」": ". Click Update at the bottom left",
  "已经是最新的": "Up to date", "新版": "Version", "正在安装，即将自动重启": "Installing, reopening in a moment", "个任务正在运行，更新时会暂停，重启后自动继续": "task(s) working: they pause for the update and continue after ADE reopens",
  "更新后会自动重启，任务不受影响": "ADE reopens by itself; your tasks stay", "再试一次": "Try again", "更新并重启": "Update and reopen", "手动下载": "Download from the web", "检查更新": "Check for updates", "查看更新内容并更新": "See what changed and update",
  "没下载下来：网络不通，或者文件不完整": "Download failed: no connection, or the file is incomplete", "安装包打不开": "The package can't be opened", "安装包核对不过，没有装": "The package didn't pass verification and wasn't installed",
  "没有权限换掉「应用程序」里的 ADE，请到官网下载后自己拖进去": "No permission to replace ADE in Applications. Download it from the website and drag it in", "先把 ADE 拖进「应用程序」再更新": "Drag ADE into Applications first, then update", "没连上更新地址，稍后会再试": "Can't reach the update address; ADE will try again later",
});
EN["怎么申请机器人、配权限"] = "How to get a bot and set its permissions";
EN["贴在这里，文字、截图都行（回车发送，Shift+回车换行）"] = "Paste text or a screenshot here (Enter to send, Shift+Enter for a new line)";
EN["点了在下面贴"] = "Opens a box to paste into";
EN["正在查有哪些机器人…"] = "Looking up your bots…";
EN["正在接上…"] ??= "Connecting…";
EN["正在取…"] ??= "Loading…";
EN["开机时"] ??= "At startup";
EN["每分钟"] ??= "Every minute";
EN["每 {0} 分钟"] ??= "Every {0} minutes";
EN["每小时的第 {0} 分"] ??= "Hourly at :{0}";
EN["每小时"] ??= "Hourly";
EN["每 {0} 小时"] ??= "Every {0} hours";
EN["每 {0} 秒"] ??= "Every {0} seconds";
EN["每天 {0}"] ??= "Daily at {0}";
EN["工作日 {0}"] ??= "Weekdays at {0}";
EN["每{0} {1}"] ??= "{0} at {1}";
EN["每月 {0} 号 {1}"] ??= "Monthly on day {0} at {1}";
EN["每年 {0} 月 {1} 日 {2}"] ??= "Yearly on {0}/{1} at {2}";
EN["只跑一次"] ??= "Once";
EN["今天 {0}"] ??= "today {0}";
EN["明天 {0}"] ??= "tomorrow {0}";
EN["定时任务"] ??= "Schedules";
EN["定时："] ??= "Scheduled: ";
EN["这个任务建的定时，点开能停、能删"] ??= "Schedules made by this task. Open to pause or delete";
EN["停着"] ??= "paused";
EN["上次没跑成（退出码 {0}）"] ??= "Last run failed (exit code {0})";
EN["正在取消…"] ??= "Cancelling…";
EN["开关"] ??= "On/off";
EN["点了先停着，随时能再开"] ??= "Pause. You can turn it back on any time";
EN["点了接着按时跑"] ??= "Turn back on";
EN["删掉"] ??= "Delete";
EN["下次"] ??= "Next:";
EN["正在找…"] ??= "Looking…";
EN["正在从对话里找…"] ??= "Looking through your conversations…";
EN["任务里还没建过定时。跟任务说「每天 10 点跑一次…」，建好了会出现在这里。"] ??= "No task has made a schedule yet. Tell a task “run this every day at 10” and it will show up here.";
EN["这台电脑上别的定时"] ??= "Other schedules on this Mac";
EN["这个任务建的"] ??= "Made by this task";
EN["别的任务建的"] ??= "Made by other tasks";
EN["任务建的"] ??= "Made by tasks";
EN["接着按时跑了"] ??= "Running on schedule again";
EN["停了，随时能再开"] ??= "Paused. Turn it back on any time";
EN["删掉了"] ??= "Deleted";
EN["撤销"] ??= "Undo";
EN["已经让它取消了"] ??= "Asked the task to cancel it";
EN["直接在终端里开的对话，不是 ADE 的任务"] ??= "A conversation opened directly in a terminal, not an ADE task";
EN["终端里的"] ??= "Terminal ";
EN["对话"] ??= "conversation";
EN["给你自己看的，显示在任务列表里。不改也行"] ??= "Only for you: shown in the task list. Fine to leave as is";
EN["别人找的就是它。同一个机器人可以接到好几个任务，消息会自动分"] ??= "The one people message. One bot can serve several tasks; messages are sorted automatically";
EN["消息按这句话分到各个任务，写得越具体分得越准。比如：风控规则、拦截记录"] ??= "Messages are routed to tasks by this line. The more specific, the better. For example: risk rules, block records";
EN["还没有能用的机器人，照下面的说明申请一个"] ??= "No bot available yet. Follow the guide below to get one";
EN["别人发给机器人的消息，由你的任务查完替你回。点开看怎么申请机器人、配权限、开接待"] ??= "Your task looks into messages sent to the bot and replies for you. Open to see how to get a bot, set permissions and start";
EN["加一个接待"] ??= "Add a reception";
EN["建任务时开一个接待"] ??= "Start a reception with this task";
EN["名字"] ??= "Name";
EN["机器人"] ??= "Bot";
EN["负责什么（按这个分派消息）"] ??= "What it covers (messages are routed by this)";
EN["开始接待"] ??= "Start";
EN["不开"] ??= "Off";
EN["先选一个机器人"] ??= "Pick a bot first";
EN["开始接待了"] ??= "Reception is on";
EN["没有能用的机器人"] ??= "No bot available";
EN["接待"] ??= "Reception";
EN["接待："] ??= "Reception: ";
EN["收到、分到这个任务的消息，每一批由一个独立的处理进程查代码、查日志后替你回复。它会读这个项目；别人要改东西、往外发，按消息渠道那边的规则找你批。"] ??= "messages routed to this task: each batch is handled by its own process, which checks code and logs, then replies for you. It reads this project. When someone asks for changes or for something to be sent out, you are asked to approve under that channel's rules.";
EN["和下面那条一起处理"] ??= "Handled together with the one below";
EN["先在回别的消息，回完接着办"] ??= "Answering another message first, then back to this";
EN["处理它的进程停了，还没回完"] ??= "The process handling this stopped before replying";
EN["这一步比较久，还在跑，没有卡住"] ??= "This step is slow. Still running, not stuck";
EN["回消息用的模型"] ??= "Model used for replies";
EN["单独选的，点了改"] ??= "Picked for this one. Click to change";
EN["没单独选，点了换"] ??= "Not picked separately. Click to change";
EN["改回跟主任务"] ??= "Use the main task’s model";
EN["下一条消息开始用"] ??= "Applies from the next message";
EN["改回跟主 agent"] ??= "Use the main agent’s model";
EN["改回默认"] ??= "Back to default";
EN["派出去的人跟主 agent 用一样的模型"] ??= "Helpers use the same model as the main agent";
EN["用和被审的不一样的模型"] ??= "A different model from the one being reviewed";
EN["自己跑这条命令"] ??= "Run this command yourself";
EN["先看全文，再确定"] ??= "See the full command first, then confirm";
EN["用 ! 在这个任务的终端里跑，输出它也看得到"] ??= "Runs with ! in this task’s terminal; the agent sees the output too";
EN["执行"] ??= "Run";
EN_RE.push([/^被 Claude 的自动权限检查拦下了，没有执行(?:。原因：)?/, "Blocked by Claude’s automatic permission check, not run. "]);
EN["看完一批出一批，可以先处理下面的"] ??= "Results come in batches; you can start on the ones below";
EN["条建议"] ??= "suggestions";
EN["全接受能省"] ??= "accepting all saves";
EN["，现在一共"] ??= " of";
EN["份"] ??= "files";
EN["每次对话都会带上。让 AI 挑出现在用不着的、过时的、重复的"] ??= "Loaded into every chat. Let AI find what is no longer needed, outdated or repeated";
EN["都看过了"] ??= "All checked";
EN["改过的，能撤销"] ??= "Changes made, can be undone";
EN["全部接受"] ??= "Accept all";
EN["改之前都有备份，能撤销"] ??= "Backed up first, can be undone";
EN["AI 检查"] ??= "Check with AI";
EN["重新检查"] ??= "Check again";
EN["有没检查成的："] ??= "Some checks failed: ";
EN["整份删掉"] ??= "whole file removed";
EN["后来又改过"] ??= "changed since";
EN["还没检查"] ??= "Not checked yet";
EN["不用改"] ??= "No changes needed";
EN["每个项目都带"] ??= "every project";
EN["下面的项目都带"] ??= "projects below";
EN["几个名字共用"] ??= "shared by several names";
EN["建议整份删掉"] ??= "Remove whole file";
EN["条"] ??= "edits";
EN["省"] ??= "saves";
EN["看全文"] ??= "View file";
EN["重新检查这份"] ??= "Check this file again";
EN["只检查这份"] ??= "Check only this file";
EN["删掉这份"] ??= "Remove this file";
EN["这份全部接受"] ??= "Accept all in this file";
EN["整份删掉："] ??= "Remove whole file: ";
EN["忽略"] ??= "Ignore";
EN["以后不再提"] ??= "Won’t be suggested again";
EN["接受"] ??= "Accept";
EN["改短"] ??= "Shorten";
EN["删掉"] ??= "Remove";
EN["还有"] ??= "Show";
EN["行"] ??= "more lines";
EN["改好了"] ??= "Updated";
EN["接受了"] ??= "Accepted";
EN["撤销"] ??= "Undo";
EN["撤销了"] ??= "Undone";
EN["定时到点"] ??= "Scheduled run";
EN["读取中…"] ??= "Loading…";
EN["AI 在看"] ??= "AI is reading";
EN["AI 已经在看了"] ??= "AI is already on it";
EN["上一张"] ??= "Previous";
EN["下一张"] ??= "Next";
EN["复制路径"] ??= "Copy path";
EN["复制内容"] ??= "Copy content";
EN["收起"] ??= "Collapse";
EN["已复制"] ??= "Copied";
EN["打不开："] ??= "Can’t open: ";
EN["（文件不在了，或者不在家目录 / 临时目录下）"] ??= " (missing, or outside the home and temp folders)";
EN["在右边打开"] ??= "Open on the right";
EN["张，点开图按 → 看"] ??= "more; open one and press →";
EN["复制全部输出"] ??= "Copy full output";
EN["复制命令"] ??= "Copy command";
EN["只复制到看得见的这段，全文在记录里没找到"] ??= "Copied only the visible part; the full text was not found in the record";
EN["记录和 git 里都没找到具体改了哪几行"] ??= "Neither the record nor git shows which lines changed";
EN["看现在的文件"] ??= "See the file as it is now";
EN["改动来自"] ??= "Changes from";
EN["接待：别人发给机器人的消息，由这个任务查完替你回复。这台电脑还没接上，点开看怎么接"] ??= "Reception: messages sent to your bot are looked into and answered by this task. Not connected on this Mac yet; click to see how";
EN["还没接上"] ??= "Not connected";
EN["接上了：打开一个任务，点输入框下面的耳机图标开始接待"] ??= "Connected. Open a task and click the headset icon under the input box to start";
EN["运行"] ??= "Run";
EN["接入飞书机器人"] ??= "Connect a Feishu bot";
EN["正在检查这台电脑…"] ??= "Checking this Mac…";
EN["正在打开说明…"] ??= "Opening the guide…";
EN["这台电脑还没有安装接入工具（说明的第 4 步）。点击「运行」即可安装，终端提示粘贴 Key 时，粘贴后按回车，屏幕上不显示内容是正常的。"] ??= "The connector is not installed on this Mac yet (step 4 of the guide). Click Run to install it. When the terminal asks for a key, paste it and press Return; nothing shows while you paste, which is normal.";
EN["接入工具已安装，但没有连上："] ??= "The connector is installed but could not connect: ";
EN["。如果是 Key 的问题，点击「运行」重新登录。"] ??= ". If the key is the problem, click Run to sign in again.";
EN["接入工具已安装并登录，你名下还没有机器人。按下面第 1 至 3 步申请，完成后这里会自动更新。"] ??= "The connector is installed and signed in, but you have no bot yet. Follow steps 1 to 3 below; this updates by itself when you are done.";
EN["这台电脑已接好，可用的机器人："] ??= "This Mac is connected. Available bots: ";
EN["。点击「下一步」开始接待。"] ??= ". Click Next to start.";
EN["下一步"] ??= "Next";
EN["移到其他项目…"] ??= "Move to another project…";
EN["移到哪个项目"] ??= "Move to";
EN["移到「{0}」了，对话都在，还在原来的目录里干活"] ??= "Moved to {0}. The conversation is intact and it keeps working in its original folder";
EN["原稿"] ??= "Original";
EN["改完"] ??= "After";
EN["没改的 {0} 行"] ??= "{0} unchanged lines";
EN["看它怎么处理的"] ??= "See how it was handled";
EN["停下来等你批"] ??= "Waiting for your approval";
EN["正在做"] ??= "Working";
EN["在想下一步"] ??= "Thinking";
EN["刚接手，还没动手"] ??= "Just picked it up";
EN["回复到一半断了"] ??= "The reply was cut off";
EN["电脑睡着，回复断了"] ??= "The computer went to sleep mid-reply";
EN["模型那边太忙"] ??= "The model is overloaded";
EN["上一版问的，你答了还没发"] ??= "Asked earlier; your answer isn't sent yet";
EN["之前问的「"] ??= "Earlier question \"";
EN["定完会一起回给对方"] ??= "Sent with your decision";
EN["问题修复"] ??= "Fixed";
EN["搜不了："] ??= "Can't search: ";
EN["开始于"] ??= "Started";
EN["停掉这条命令"] ??= "Stop this command";
EN["任务不受影响"] ??= "The task keeps going";
EN["后台还有"] ??= "Also in background:";
EN["停掉了"] ??= "Stopped";
EN["取消这个定时"] ??= "Cancel this schedule";
EN["这个任务的定时"] ??= "Schedules in this task";
EN["这个任务没有定时了"] ??= "No schedules left in this task";
EN["看所有任务的定时"] ??= "See schedules from all tasks";
EN["打开这个任务"] ??= "Open this task";
EN["终端里的对话"] ??= "Terminal session";
EN["个任务两边都有新内容，等它停下来就合："] ??= "tasks have new messages on both sides and will merge once they stop:";
EN["每 2 分钟、或任务有改动时同步一次。在哪台聊都算数：一边多就补到另一边，两边都聊了就接成一份；正在干活的等它停下来再合。"] ??= "Syncs every 2 minutes or when tasks change. Chat on either Mac: the shorter copy is filled in, and if both moved on they are joined into one. Tasks that are working merge once they stop.";
EN["下面这些任务两边都有新内容，等它停下来就自动合："] ??= "These tasks have new messages on both Macs and will merge once they stop:";
EN["你最后这句它还没回就停了"] ??= "It stopped before answering your last message";
EN["发给哪一位？"] ??= "Send to whom?";
EN["通讯录里没找到"] ??= "Not found in contacts: ";
EN["猜你下一句想说的；点一下或按 Tab 就发出去"] ??= "A guess at what you'll say next. Click it or press Tab to send";
EN["想连这台电脑"] ??= "wants to connect";
EN["在用，还没确认是你的"] ??= "connected, not confirmed as yours yet";
EN["跟这部手机「设置」里的安全码一样，再点允许"] ??= "Allow only if the phone's Settings show the same code";
EN["可以连 · "] ??= "Allowed · ";
EN["允许这部手机"] ??= "Allow this phone";
EN["以后只有允许过的手机连得上，另一台电脑也认"] ??= "From then on only allowed phones can connect; your other Mac follows";
EN["不是我的，不让连"] ??= "Not mine, block it";
EN["移除这部手机"] ??= "Remove this phone";
EN["马上断开，要再连得重新扫码"] ??= "Disconnects now; it must scan the code again to return";
EN["允许了，以后只有允许过的手机连得上"] ??= "Allowed. Only allowed phones can connect from now on";
EN["这部手机连不上了"] ??= "That phone can no longer connect";
EN["有一部手机在连这台电脑，到「多设备」里确认是不是你的"] ??= "A phone is connecting to this Mac. Check in Devices that it is yours";
EN["在办"] ??= "In progress";
EN["我来写结果"] ??= "Write the result myself";
EN["你自己办完了，写一句直接回给对方"] ??= "Did it yourself? Write a line and it goes straight to them";
EN["不用办了"] ??= "Drop it";
EN["让它停下，也不回对方"] ??= "It stops, and they get no reply";
EN["定了，它去办，办完自动回给对方"] ??= "Decided. It does the work and replies when done";
EN["它开的本地服务，一直开着是正常的"] ??= "A local server it started; staying open is normal";
EN["用完了可以点右边停掉"] ??= "Stop it on the right when no longer needed";
EN["本地服务"] ??= "Local server";
EN["正在跑，跑完把输出发给它"] ??= "Running; the output is sent to it when done";
EN["已选"] ??= "Picked";
EN["两个项目不在同一台电脑上，移不过去"] ??= "These projects are on different computers, so it can't be moved";
EN["在看"] ??= "is reviewing";
EN["在等"] ??= "Waiting for";
EN["看完"] ??= "to finish reviewing";
EN["更早定过的"] ??= "Earlier decisions:";
EN["收起更早的"] ??= "Hide earlier decisions";
EN["件"] ??= "";
EN["我说的转英文"] ??= "Send mine in English";
EN["它说的转"] ??= "Show its replies in ";
EN["转翻译：没开"] ??= "Translation: off";
EN["转翻译："] ??= "Translation: ";
EN["转翻译"] ??= "Translation";
EN["你照常打中文，发给它的是英文"] ??= "Type in your language; it receives English";
EN["点消息上的翻译图标能看原文"] ??= "Click the translate icon on a message to see the original";
EN["用哪个模型翻"] ??= "Translation model";
EN["自动：剩得最多那家的小模型，最快"] ??= "Auto: the small model with the most quota left";
EN["改回自动"] ??= "Back to auto";
EN["用剩得最多那家的小模型，最快"] ??= "Small model with the most quota left, fastest";
EN["正在翻成英文…"] ??= "Translating to English\u2026";
EN["正在翻译"] ??= "Translating";
EN["重新登录"] ??= "Sign in again";
EN["登录失效了，收不到新消息"] ??= "Signed out, no new messages coming in";
EN["把新的凭证贴到输入框上面那张卡片里"] ??= "Paste the new credential into the card above the input";
EN["办完了"] ??= "Done";
EN["没处理完"] ??= "Unfinished";
EN["已翻译"] ??= "Translated";
EN["点开看发给 agent 的译文"] ??= "Show the translation the agent received";
EN["发给 agent 的是这句"] ??= "This is what the agent received";
EN["你和接待"] ??= "You and the reception";
EN["（群）"] ??= " (group)";
EN["群"] ??= "Group";
EN["等你处理"] ??= "Waiting for you";
EN["回"] ??= "Reply to";
EN["，或者让它去办事…（回车发送，Shift+回车换行）"] ??= ", or ask it to do something\u2026 (Enter to send, Shift+Enter for a new line)";
EN["想让它办什么？给人发消息用 @@ 选人（回车发送，Shift+回车换行）"] ??= "What should it do? Use @@ to message someone (Enter to send, Shift+Enter for a new line)";
EN["选人发消息，也可以直接打 @@"] ??= "Pick someone to message, or type @@";
EN["让它去办"] ??= "Ask it to do this";
EN["看进展"] ??= "See progress";
EN["在发…"] ??= "Sending\u2026";
EN["这句是"] ??= "This is";
EN["回给"] ??= "a reply to";
EN["改标签"] ??= "Edit tags";
EN["交叉评审"] ??= "Cross-review";
EN["换一个模型审它的产出"] ??= "Have another model review its work";
EN["关掉语音模式"] ??= "Close voice mode";
EN["双击右 ⌘"] ??= "Double-tap right \u2318";
EN["接着听"] ??= "Listen again";
EN["先不听"] ??= "Stop listening";
EN["没在听，点麦克风接着说，也可以打字"] ??= "Not listening. Click the mic to talk, or type";
EN["正在打开麦克风…"] ??= "Opening the microphone\u2026";
EN["在想…"] ??= "Thinking\u2026";
EN["在做…"] ??= "Doing it\u2026";
EN["在听，直接说；也可以打字"] ??= "Listening. Just talk, or type";
EN["现在就做"] ??= "Do it now";
EN["不要了"] ??= "Never mind";
EN["选"] ??= "Choose";
EN["点"] ??= "Click";
EN["打断"] ??= "Interrupt";
EN["发给"] ??= "Send to";
EN["新任务"] ??= "New task";
EN["麦克风停了，点一下接着听"] ??= "The microphone stopped. Click to listen again";
EN["没听懂，字放进框里了，改一下按回车"] ??= "Didn't catch that. The words are in the box; edit and press Enter";
EN["这句没说完，字放进框里了"] ??= "That sentence was unfinished; the words are in the box";
EN["没看懂要做什么"] ??= "Couldn't tell what to do";
EN["没做"] ??= "Not done";
EN["没找到这个任务"] ??= "Task not found";
EN["收起来了"] ??= "Closed";
EN["打开了"] ??= "Opened ";
EN["没找到项目"] ??= "No project named ";
EN["切到了"] ??= "Switched to ";
EN["没找到这个面板"] ??= "Panel not found";
EN["屏幕上没找到"] ??= "Not on screen: ";
EN["选了"] ??= "Chose ";
EN["点了"] ??= "Clicked ";
EN["没打开任务"] ??= "No task is open";
EN["现在没在干活"] ??= " isn't working right now";
EN["打断了"] ??= "Interrupted ";
EN["已发给 "] ??= "Sent to ";
EN["先选一个项目"] ??= "Pick a project first";
EN["没开成，再说一次"] ??= "Couldn't start it, say it again";
EN["开了新任务"] ??= "Started a task";
EN["没发出去"] ??= "Not sent";
EN["已发给「"] ??= "Sent to \u201c";
EN["语音模式：一直听着，说什么它就在 ADE 里替你做什么"] ??= "Voice mode: keeps listening and does what you say in ADE";
EN["语音模式"] ??= "Voice mode";
EN["右 ⌘ 两下"] ??= "Right ⌘ twice";
EN["语音输入"] ??= "Voice input";
Object.assign(EN, { "只有 {0} 能用": "{0} only", " 等 {0} 个": " and more, {0} in all", "让两家都能用": "Use in both", "在另一家建个链接指过去，不复制文件，原来的不动": "Links to it from the other CLI. Nothing is copied or changed.", "说明文件": "Instructions", "每次对话都会带上的规矩：CLAUDE.md、AGENTS.md。AI 帮你看哪些该删、该改短": "Rules sent with every conversation: CLAUDE.md, AGENTS.md. AI suggests what to cut or shorten.", "AI 体检": "AI check" });
Object.assign(EN, { "移上去先看效果，点了才换": "Hover to preview, click to keep", "浅灰": "Light gray", "雾灰": "Mist", "纸张": "Paper", "护眼绿": "Soft green", "深灰": "Dark gray", "夜蓝": "Night blue", "咖啡": "Coffee", "纯黑": "Black", "德古拉": "Dracula", "白天用你上次选的浅色，晚上用上次选的深色": "Uses the light and dark looks you last picked" });
EN["不会按这个键"] ??= "Can't press that key";
EN["不能填字"] ??= " can't be typed into";
EN["位置不对"] ??= "Bad position";
EN["力度滑杆"] ??= "Effort slider";
EN["每件事都可以拆成多个 agent 一起做，做得更细，也更费额度"] ??= "Lets it split any task across several agents: more thorough, uses more quota";
EN["在终端里跑"] ??= "Run in terminal";
EN["在终端里跑了"] ??= "Ran in terminal";
EN["填了"] ??= " set to";
EN["已经到头了"] ??= "Already at the end";
EN["打开了它自己的窗口"] ??= "Opened its own window";
EN["打开了终端"] ??= "Opened the terminal";
EN["打开了菜单"] ??= "Opened the menu for ";
EN["按了"] ??= "Pressed";
EN["没有这一档"] ??= "No such level: ";
EN["没有这一项"] ??= "No such option: ";
EN["滚动了"] ??= "Scrolled";
EN["现在点不了"] ??= " can't be clicked right now";
EN["画面变了，再说一次"] ??= "The screen changed, please say it again";
EN["画面变了，没找到"] ??= "The screen changed, couldn't find";
EN["终端收起来了"] ??= "Closed the terminal";
EN["终端没开着"] ??= "The terminal isn't open";
EN["试了很多步还没办完，停在这里了"] ??= "Tried many steps and still not done, stopping here";
EN["输入框"] ??= "Text box";
EN["这里不用滚动"] ??= "Nothing to scroll here";
EN["这里没有东西"] ??= "Nothing here";
EN["那里没有东西"] ??= "Nothing at that spot";
EN["，按了回车"] ??= ", pressed Enter";
Object.assign(EN, { [`转交`]: `Hand over`, [`转交给`]: `Hand over to`, [`转交给别的接待`]: `Hand over to another reception`, [`分错了点这里，这边就不再回了`]: `Sent to the wrong place? This one stops replying.`, [`没有别的接待在开着，转不过去`]: `No other reception is running`, [`群聊`]: `Group chat` });
EN["还要你输一下"] ??= " needs one more input";
EN["的命令正在跑"] ??= "'s command is running";
EN["要你输一下密码"] ??= " needs a password from you";
EN["停掉这条命令"] ??= "Stop this command";
EN["不输了，告诉它取消"] ??= "Cancel and let it know";
EN["在这里输，回车就开始"] ??= "Type it here, press Enter to start";
EN["在这里回答"] ??= "Answer here";
EN["交给它"] ??= "Hand it over";
EN["交给它，开始跑"] ??= "Hand it over and run";
EN["只交给这条命令：不保存，不进对话，它也看不到"] ??= "Goes only to this command: not saved, not in the chat, and the agent never sees it";
EN["在这里输，回车交给它"] ??= "Type it here, press Enter to hand it over";
EN["语音模式：双击右 ⌘，或点右上角的声波图标，之后一直听着，切到别的 App 也不停，下次开 ADE 自动接着。它看得见 ADE 的画面，你用鼠标键盘能做的都可以直接说：「打开终端」「把这个任务改名叫…再置顶」「外观换成德古拉」「终端里报了什么错」。人在别的 App 里时，先叫一声「小优小优」再说。你问的、你交代的活做完了、要你拿主意的，它会念出来，说「停」就不念。发话前留 1.5 秒，说「算了」就不做；删除、停止、批准权限、发给同事，要你说「确定」。锁屏、开会时自动停听，之后自己接上。"] ??= "Voice mode: Double-tap right ⌘, or click the sound-wave icon at the top right, and it keeps listening, even when you switch to another app and the next time ADE opens. It sees the ADE window, so anything you can do with mouse and keyboard you can just say: \"open the terminal\", \"rename this task and pin it\", \"switch the theme to Dracula\", \"what error is in the terminal\". From another app, say \"xiaoyou xiaoyou\" first. It reads out answers, finished work and anything that needs your decision; say \"停\" to stop it. There is a 1.5 second pause before sending, and \"算了\" cancels; deleting, stopping, approving permissions and messaging coworkers need you to say \"确定\". It stops listening while the screen is locked or another app is using the microphone, then picks up again.";
EN["链接"] ??= "link";
EN["不用念出来"] ??= "Stop reading aloud";
EN["结果念给我听"] ??= "Read results aloud";
EN["锁屏了，先不听"] ??= "Screen is locked, not listening";
EN["别的 App 在用麦克风，用完我接着听"] ??= "Another app is using the microphone; listening resumes after";
EN["在说，说「停」就停"] ??= "Speaking. Say 停 to stop";
EN["在，说吧"] ??= "I'm here, go ahead";
EN["确定吗？"] ??= "Are you sure?";
EN["做完了"] ??= " is done";
Object.assign(EN, {
  '详情': 'Details', '其他': 'Other', '已发送': 'Sent', '复制': 'Copy',
  '恢复默认值': 'Reset to defaults', '全选': 'Select all', '全不选': 'Clear all', '全部同意': 'Agree to all', '同意': 'Agree', '不同意': 'Disagree',
  '写一句意见（可不写）': 'Add a comment (optional)', '意见': 'Comment', '上移': 'Move up', '下移': 'Move down',
  '在这个任务的终端里运行（会再确认一次）': 'Run in this task’s terminal (asks once more)', '在这个任务的终端里运行': 'Run in this task’s terminal',
  '确认运行': 'Run it', '这条命令会删除或改动系统里的东西': 'This command deletes or changes things on your system',
  '打开这个小页面': 'Open this page', '小页面': 'Page', '不能联网，也不能替你发送内容': 'No network access, and it can’t send anything for you',
  '看数据表': 'Show as table', '占比': 'Share', '数值': 'Value', '图表': 'Chart', '项': 'items',
  '还没选完': 'Not everything is answered yet', '放进输入框': 'Put in the message box', '改一下再发': 'Change and send again', '已经接着往下聊了，这里不用再选': 'The conversation has moved on, no need to answer this', '重新选择': 'Choose anyway',
  '先回答下面卡片里的问题，再发这个': 'Answer the question in the card below first', '点一下排序': 'Click to sort', '筛选': 'Filter',
  '复制表格': 'Copy table', '能直接粘贴到电子表格': 'Pastes straight into a spreadsheet',
});
Object.assign(EN, { '原文：': 'Original: ' });
Object.assign(EN, { '更多': 'More', '去处理': 'Open', '开始体检': 'Start' });
for (const [k, v] of Object.entries({"：": ": ", "（{0}）": " ({0})", "；": "; ", "还没定，先把这几种各做一个能直接看的小样例，放在一个本地网页里让我选，选好再改正式的内容：{0}": "not decided. First make a small sample of each of these on one local web page so I can choose, and only then change the real thing: {0}", "- 其他没提到的，你按最合适的定，开头用一句话告诉我怎么定的。": "- Anything not mentioned, decide what fits best and tell me in one sentence at the start.", "重试": "Retry", "看了才知道": "I need to see it", "每种做一个小样例给我选": "Make a small sample of each to choose from", "都不像，换一批": "None of these fit, show others", "关闭": "Close", "填进输入框": "Put in the message box"})) EN[k] ??= v;
Object.assign(EN, {"展开看完整命令和输出": "Show the full command and output", "最近的输出": "Latest output", "正在读取…": "Reading…", "还没有输出": "No output yet", "这条命令的输出看不到，可以到终端里查看": "This command's output isn't available here. Check the terminal."});
Object.assign(EN, {"{0} 个技能有新版本，你改过，需要你决定": "{0} skills you changed have new versions and need your decision", "去看看": "View", "自动更新已失效": "Auto-update has expired", "技能不会自动更新": "Skills don't update automatically", "太久没用，重新开启即可": "It wasn't used for a long time. Turn it on again", "开启后，从技能库安装的技能会保持最新": "Turn it on to keep skills from the skill library up to date", "正在开启并检查…": "Turning on and checking…", "没改过的自动更新，你改过的由你决定": "Unchanged skills update by themselves; you decide for the ones you changed", "会在 Claude Code、Codex 的配置里加一项自动检查，改之前先备份": "Adds an automatic check to the Claude Code and Codex settings, backing them up first", "开启自动更新": "Turn on auto-update", "你改过": "changed by you", "和线上的版本都对不上：改过，或版本太老": "matches no published version: changed, or too old", "对比后决定": "Compare and decide", "个有新版本，需要你决定": "new versions need your decision", "自动更新已开启": "Auto-update is on", "个没更新成功": "failed to update", "上次检查": "Last checked", "最近更新": "Recent updates", "现在检查": "Check now", "关闭自动更新": "Turn off auto-update", "已安装的技能不受影响": "Installed skills stay as they are", "更新到": "Updated to", "有改动": "changed", "新版新增": "new in this version", "新版删掉了": "removed in this version", "文件太大，不在这里显示": "Too large to show here", "不是文本，不在这里显示": "Not text, so not shown here", "你现在的": "Yours now", "正在对比…": "Comparing…", "更新前会备份你现在的这份": "Your current copy is backed up before updating", "你自己加的文件会保留：": "Files you added are kept: ", "内容一样，更新后只是记上版本号": "The content is the same; updating only records the version", "保留我的": "Keep mine", "这个版本不再提醒，出更新的版本再说": "No more reminders for this version, only for a newer one", "更新到新版": "Update to the new version", "检查完成": "Check finished", "自动更新已关闭": "Auto-update is off", "更新好了，原来的已备份": "Updated. Your old copy is backed up", "保留了你的这份": "Kept your copy", "个有新版本": "with new versions", "点开对比": "Click to compare", "有新版本": "New version"});
Object.assign(EN, {"{0} 的安全检查拦了一下，已自动换成 {1} 接着回答": "{0}'s safety check stepped in, so {1} is answering instead", "换回 {0}": "Switch back to {0}", "等它停下来就换；再次被拦会再换过来": "Switches once it stops. If the check steps in again, it will change again", "你选的是 {0}，现在由 {1} 回答": "You chose {0}; {1} is answering now", "现在用的就是你选的型号": "It is already using the model you chose", "这个任务没开着，先接着聊一句再换": "This task isn't running. Send a message first, then switch"});
Object.assign(EN, {"，这轮结束后自动换回": ". It switches back after this turn", "「{0}」被安全检查换成了 {1}": "A safety check moved \"{0}\" to {1}", "，已连续几次，不再自动换回": ". It has happened several times, so it won't switch back by itself"});
Object.assign(EN, {"点开可以看、可以给它补充要求": "Click to view it or add instructions", "你写给它的 · 等主代理转过去": "You wrote · waiting for the main agent to pass it on", "后来给它的": "Sent later", "交给它的任务": "Its task", "停掉这个子代理": "Stop this subagent", "只停它，主任务照常；由主代理去停": "Only this one stops; the main task carries on. The main agent does it", "给它补充要求…（回车发送，Shift+回车换行）": "Add instructions… (Enter to send, Shift+Enter for a new line)", "由主代理原样转给它": "The main agent passes it on word for word", "找不到它的主任务了": "Its main task can't be found", "主任务正在等你回答，先回答它，再给子代理发": "The main task is waiting for your answer. Answer it first, then message the subagent", "已经让主代理去停了": "The main agent has been asked to stop it"});
Object.assign(EN, {"它开的本地服务，不用了可以点开停掉": "Local services it started. Expand to stop the ones you no longer need"});
EN["停了"] ??= "Stopped";
EN["等你"] ??= "Needs you";
EN["主任务正在做："] ??= "Main task is on: ";
EN["主任务正在干活"] ??= "The main task is working";
EN["主任务在等后台命令跑完"] ??= "The main task is waiting for a background command";
EN["主任务在等子任务做完"] ??= "The main task is waiting for its sub-tasks";
EN["刚交给主任务，等它开始"] ??= "Just handed to the main task, about to start";
EN["主任务停下来了，没说办得怎么样"] ??= "The main task stopped without saying how it went";
EN["，"] ??= ", ";
EN["对方"] ??= "the sender";
EN["没办完"] ??= "Unfinished";
EN["在等"] ??= "Waiting";
EN["办这件事的主任务已经删了"] ??= "The main task doing this was deleted";
EN["不用你处理，等到了它会接着办"] ??= "Nothing for you to do; it goes on when that arrives";
EN["办完自动回给"] ??= "The result goes to";
EN["去处理"] ??= "Handle it";
EN["具体要办什么"] ??= "What it has to do";
EN["主任务有事要你处理，处理完它接着办"] ??= "The main task needs you; it goes on after that";
EN["让它接着办"] ??= "Tell it to go on";
EN["已经让主任务接着办"] ??= "Told the main task to go on";
EN["下面有更新的一份，在那边选"] ??= "There is a newer one below, answer there";
for (const [k, v] of Object.entries({"写成专业 prompt": "Write a professional prompt", "「{0}」提了 {1} 次，还没说清要改成什么样": "You have raised “{0}” {1} times without saying what it should become", "换个问法：{0}": "Ask it this way: {0}", "点一下，用专业的说法写成 prompt": "Click to turn it into a prompt that uses the right term", "原来没说清：{0}": "Was unclear: {0}", "{0} 秒": "{0}s", "已经说清楚了，不用改": "Already clear, nothing to change", "专业 prompt": "Professional prompt", "正在重写…": "Rewriting…", "正在看最近的对话，把你写的改写成专业 prompt…": "Reading the recent conversation and turning what you wrote into a professional prompt…", "正在看你最近说的几句，挑没说清的改写…": "Looking for something unclear in what you said recently…", "最近说的都清楚，不用改写。想改哪句，写在输入框里再点": "What you said recently is clear, nothing to rewrite. To rewrite something, type it here and click again", "根据你最近说的：": "Based on what you said: ", "看最近的对话，找出哪里没说清，替你写成一段专业的 prompt。再点一下恢复原文": "Reads the recent conversation, points out what is unclear and writes a professional prompt for you. Click again to restore your text", "重新写一份": "Write another one", "填进去以后还能改，再点一下图标恢复原文": "You can still edit it. Click the icon again to restore your text", "先写一句你想要的，再点这里": "Write what you want first, then click here", "语音输入": "Voice input", "任务进展": "Task progress", "接待": "Reception", "翻译": "Translation", "后台小模型": "Background models", "语音改错字、写任务进展这些小事用的模型。语音默认跟任务的主 agent 用同一家，点模型名可以换；写 prompt、任务进展也跟主 agent，翻译在任务的「转翻译」里换": "Models used for small jobs such as fixing misheard words and writing task progress. Voice follows the task's main agent by default; click the model name to change it. Prompts and progress follow the main agent too; change translation in the task's translation settings", "语音输入用": "Voice input uses", "改回跟主 agent": "Follow the main agent again", "跟主 agent 用同一家": "Follows the main agent", "今天": "Today", "近 14 天": "Last 14 days"})) EN[k] ??= v;
EN_RE.push([/^子代理(「.*」)?交回了$/, (_, n) => `Subagent ${n ?? ''} reported back`.replace('  ', ' ')], [/^子代理(「.*」)?发来消息$/, (_, n) => `Message from subagent ${n ?? ''}`.trim()], [/^任务(「.*」)发来消息$/, (_, n) => `Message from task ${n}`], [/^ADE 自动发的$/, () => 'Sent by ADE'], [/^会话(「.*」)?发来消息$/, (_, n) => `Message from session ${n ?? ''}`.trim()]);
Object.assign(EN, {
  [`正在读取`]: `Reading`, [`读取`]: ``, [`次提交`]: `commits`, [`行`]: `lines`, [`个仓库`]: `repositories`, [`另外`]: `Another`,
  [`gh 还没登录：在终端运行 gh auth login，登录后这里会显示`]: `gh is not signed in: run gh auth login in a terminal and this fills in`,
  [`这次没读到，稍后会再试：`]: `Could not read this time, will retry: `, [`第一次要读最近 30 天的，大约一分钟`]: `The first read covers the last 30 days and takes about a minute`,
  [`粗略统计：按你的 GitHub 账号算，每个仓库看最近更新的 20 个分支，不含合并提交；自动生成的文件也算在行数里。`]: `A rough count for your GitHub account: the 20 most recently updated branches of each repository, without merge commits; generated files count as lines too.`,
  [`没听清要做什么，再说一次`]: `I didn't catch what to do. Say it again`, [`不再提示`]: `Don't show again`,
  [`现在用系统声音念，比较生硬。可以下载更自然的声音，约 2 GB`]: `Answers are read in the system voice, which sounds stiff. A more natural voice is available, about 2 GB`,
  [`朗读声音`]: `Reading voice`, [`语音模式把结果念给你听时用的声音`]: `The voice that reads results to you in voice mode`,
  [`男声，年轻，带一点北京口音`]: `Male, young, slight Beijing accent`, [`女声，温和`]: `Female, soft`,
  [`系统声音`]: `System voice`, [`试听`]: `Listen`, [`下载`]: `Download`, [`停止`]: `Stop`, [`继续下载`]: `Resume download`,
  [`模型没下载完，检查一下网络，再点一次会接着下`]: `The download did not finish. Check your network; the next try resumes it`, [`没下载完，再点一次会接着下`]: `The download did not finish; the next try resumes it`,
  [`下载的模型不完整，再点一次重新下载`]: `The downloaded model is damaged. Download it again`, [`磁盘空间不够，要留出 6 GB`]: `Not enough disk space: 6 GB is needed`,
  [`运行环境没下载下来，检查一下网络`]: `Could not download the runtime. Check your network`, [`运行环境没装好，检查一下网络`]: `Could not install the runtime. Check your network`,
  [`下载好了，但在这台电脑上运行不起来，先用系统声音`]: `Downloaded, but it does not run on this Mac. The system voice stays in use`,
  [`语音下载好了，语音模式下一句就会用它`]: `The voices are ready. Voice mode uses yours from the next sentence`,
  [`，可以先做别的；下好之前用系统声音`]: `. You can keep working; the system voice is used until it finishes`,
  [`这台电脑只能用系统自带的声音朗读：以上声音需要 Apple 芯片和 macOS 15 或更高版本。`]: `Only the built-in system voice works on this Mac: these voices need Apple silicon and macOS 15 or later.`,
  [`声音在这台电脑上生成，不联网。语音模式打开时约占 1.2 GB 内存，10 分钟没用到会自动释放。`]: `Speech is generated on this Mac, offline. It uses about 1.2 GB of memory in voice mode and frees it after 10 idle minutes.`,
  [`声音不包含在安装包里，需要单独下载，约 2 GB，两个一起下载；下好之前用系统自带的声音朗读。`]: `The voices are not part of the app. Both come in one separate download of about 2 GB. The built-in system voice is used until it finishes.`,
});
EN["Token 用量"] ??= "Token usage";
EN["GitHub 代码量"] ??= "GitHub code";
EN["这段时间没有提交"] ??= "No commits in this period";
EN["点击在浏览器中查看改动"] ??= "Click to see the changes in your browser";
EN["显示更多（还有 {0} 次）"] ??= "Show more ({0} left)";
Object.assign(EN, { [`打开这个任务`]: `Open this task` });
Object.assign(EN, {
  [`提交次数`]: `Commits`, [`新增行数`]: `Lines added`, [`删除行数`]: `Lines deleted`, [`提交过的仓库`]: `Repositories`, [`占`]: `·`,
  [`昨天 {0} 次`]: `{0} yesterday`, [`平均每天 {0} 次`]: `{0} a day on average`, [`平均每次提交 {0} 行`]: `{0} lines per commit on average`, [`是新增的 {0}%`]: `{0}% of lines added`,
  [`{0}：{1} 次提交`]: `{0}: {1} commits`, [`提交时段`]: `When you commit`, [`最多：{0}`]: `Busiest: {0}`,
  [`按仓库`]: `By repository`, [`仓库`]: `Repository`, [`点开看每次提交`]: `Open one to see its commits`, [`显示其余 {0} 个仓库`]: `Show {0} more repositories`,
});
Object.assign(EN, {
  [`撤回`]: `Take back`, [`放回输入框，改好再发`]: `Puts it back in the box so you can edit and resend`, [`Codex 会先停下手上这一步，这句放回输入框`]: `Codex stops its current step first; this goes back in the box`,
  [`重连中`]: `Reconnecting`, [`会自动接着做，不用你操作`]: `Continues by itself — nothing to do`,
  [`连接被拦下了，可能是代理没开或防火墙拦截`]: `Connection blocked — the proxy may be off, or a firewall is in the way`, [`代理连不上`]: `Can't reach the proxy`, [`网络不通`]: `No network`,
  [`请求太多，被限流了`]: `Rate limited`, [`模型服务出错`]: `Model service error`,
  [`它已经收到这句了，撤不回来`]: `It already has this message, so it can't be taken back`, [`没撤成，话还在它那边排着，可以打开终端自己改`]: `Couldn't take it back; it's still queued. Open the terminal to edit it`,
});
