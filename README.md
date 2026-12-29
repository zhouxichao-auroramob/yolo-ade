# YOLO ADE

A macOS desktop app for running **Claude Code, Codex and Gemini (Antigravity CLI)** side by side. Organise work by project, let a lead agent hand tasks to "roles" (developer, PM, QA… each on whichever vendor's model you like), have every plan and code hand-back reviewed by a model from a *different* vendor, and watch conversations, progress, quotas and context usage in one window instead of a wall of terminals.

> ADE = Agent Development Environment. Built with Rust (Tauri 2) and plain JavaScript — no frontend framework, no build step.

Website (Chinese): <https://zhouxichao-auroramob.github.io/yolo-ade/>

## Why

Running several coding agents at once tends to go like this:

- A dozen terminal windows, and no idea which one is working, which is waiting for you, and which quietly crashed twenty minutes ago.
- One model writes the plan and the code, nobody double-checks it, and that model's blind spots never get caught.
- You want A to build, B to test and C to review, so you end up copy-pasting between terminals.
- You don't know how much quota is left or how close a session is to filling its context.

YOLO ADE keeps **the agents exactly as they are — the official CLIs, running in real terminals inside the app** (your logins, permissions and config). It reads the conversation logs those CLIs already write to disk, turns them into readable pages and status, and gives the agents a small local `ade` command so they can hand work to each other, report back and ask questions.

## Features

**Projects and tasks**
- A project is one or more folders; each task is one agent session (Claude / Codex / Gemini / Kimi / Cursor Agent).
- The task list shows what each one is doing: working, waiting for you, asking you something, or stuck. Under a lead task, each role gets one line showing whether it's working or has handed back.
- The conversation view renders replies as Markdown and, while an agent works, lists the steps it's taking with timings. When it needs a decision, a card appears above the input box; A/B options become buttons you click.
- Every task has a real terminal (⌘J) you can type into.
- After ADE restarts, open tasks resume their original conversations.

**Delegating to roles**
- A lead agent runs `ade dispatch developer "…"` to hand work to a role. Each role has a job description and an ordered list of preferred models (falls back to the next if one is unavailable). Roles are Markdown files in `~/.yolo/ade/roles/` and can be edited in the app.
- Roles finish with `ade done` and ask questions with `ade ask`. ADE batches these for a few seconds and types a single update into the lead agent's input once it's idle — the lead never has to poll.

**Cross-review**
- When a role hands back a plan or code, ADE automatically gives it to a model from another vendor for an independent review (can be switched off per task). The review verdict reaches the lead together with the original hand-back.
- The lead can also request one: `ade review <id> "focus" --by claude|gpt|gemini`.

**Status you don't have to go and check**
- ADE reads each terminal's screen and conversation log itself and says, in one line, what's going on: working, no progress for N minutes, crashed (will retry automatically vs. a login/quota problem you need to fix), or waiting on a menu choice.
- If an agent says "I'll carry on" but its turn has actually ended, a "make it continue" button appears.

**Models and usage**
- Pick a model and effort level per task. Claude switches immediately; Codex and Gemini switch once the current turn ends, resuming the same conversation.
- Switch vendor mid-task (e.g. Codex → Claude): ADE writes a handover note, starts a new task with the new vendor to continue, and moves the roles over.
- Quota usage and reset times for each account (read from what each CLI stores locally; Claude needs the claude-hud status line with "external usage" enabled), plus daily token totals per vendor.
- Context usage for the current session; set "compact at x%" from the indicator.

**Also**
- Type `/` in the input box for a list of slash commands (your commands, skills and plugin commands).
- File paths, images and HTML reports in replies open in a side drawer.
- Remote machines: a project can run on another Mac reachable over SSH.
- Android app: follow tasks and answer from your phone ([source](https://github.com/zhouxichao-auroramob/yolo-ade-android), [APK](https://zhouxichao-auroramob.github.io/yolo-ade/dl/YOLO-ADE-android.apk)).
- Installed CLIs are kept up to date automatically.

## Install

### Download (Apple silicon Macs)

Grab the `.dmg` from [Releases](../../releases) and drag the app into Applications.

The build isn't signed with an Apple Developer certificate, so macOS blocks the first launch. Right-click the app in Applications → **Open** → **Open**, or run once:

```bash
xattr -dr com.apple.quarantine "/Applications/YOLO ADE.app"
```

### Build from source

Requires macOS on Apple silicon, [Rust](https://rustup.rs) and Node.js 18+.

```bash
git clone https://github.com/zhouxichao-auroramob/yolo-ade.git
cd yolo-ade/app
npm install
npx tauri build --bundles app dmg
```

The app ends up in `target/release/bundle/macos/YOLO ADE.app` and the installer in `target/release/bundle/dmg/`.

For development: `cd app && npx tauri dev`. Tests: `cargo test` from the repo root.

### Prerequisites

ADE doesn't ship any agent — it drives the CLIs you already have. Install and log in to whichever ones you want to use, and make sure they run in your own terminal:

| Vendor | Command | Install |
|---|---|---|
| Anthropic | `claude` | [Claude Code](https://docs.anthropic.com/en/docs/claude-code) |
| OpenAI | `codex` | `npm i -g @openai/codex` |
| Google | `agy` | Antigravity CLI |
| Moonshot | `kimi` | Kimi CLI (optional) |
| Cursor | `cursor-agent` | Cursor Agent CLI (optional) |

ADE launches them through your login shell (`zsh -l -i`), so proxies, `PATH` and shell functions from `.zshrc` all apply.

## Usage

1. **Create a project** — "添加项目" (Add project) on the left; pick one or more folders. Several projects can share a folder.
2. **Start a task** — "+ 新任务" (New task, ⌘N) in a project. Choose a model and effort level and describe the work. With "子任务：跟主 agent" (sub-tasks follow the lead) enabled, the task is a lead and can delegate.
3. **Follow along** — the task list shows status; open a task for its conversation, ⌘J for its terminal. When it asks you something a card appears — click an option or just reply.
4. **Delegate** — tell the lead, e.g. "have the developer build X and QA verify it". It uses `ade dispatch`; hand-backs get cross-reviewed and come back to the lead. You can open any role's page to see its exchanges with the lead and talk to it directly.
5. **Settings** (top right) — models per vendor and per role, role descriptions, remote machines, theme.

### Shortcuts

| Key | Action |
|---|---|
| ⌘N | New task |
| ⌘J | Show / hide the current task's terminal |
| Enter / Shift+Enter | Send / new line |
| `/` | Slash-command suggestions |
| Esc | Close drawers and menus |

### The `ade` command (for agents)

On launch ADE writes a small script to `~/.yolo/ade/bin/ade` and puts that directory on the `PATH` of every terminal it opens. Agents call it to talk to ADE; it only connects to `127.0.0.1` and authenticates with a token generated on each launch.

| Command | Used by | Purpose |
|---|---|---|
| `ade roles` | lead | List roles and their responsibilities |
| `ade models` | lead | List available models |
| `ade dispatch <role> "<task>" "<short title>" [--model m] [--effort e]` | lead | Hand work to a role (one worker per role; later work goes to the same one) |
| `ade tasks` | lead | Status of everyone it has delegated to |
| `ade read <id> [lines]` | lead | Read what a worker said recently |
| `ade send <id> "<message>"` | lead | Talk to a worker (rework, extra requirements) |
| `ade review <id> "<focus>" [--by claude\|gpt\|gemini]` | lead | Independent review of a worker's output by another model |
| `ade done "<what was done and how it was verified>"` | role | Hand back finished work |
| `ade ask "<question>"` | role | Ask the lead |
| `ade progress "<milestone>"` | role | Report intermediate progress |

## Architecture

```mermaid
flowchart LR
  subgraph UI["UI: app/ui, plain JS"]
    list["Task list, conversation, cards"]
    xterm["xterm.js terminals"]
  end
  subgraph Shell["Desktop shell: app/src-tauri, Rust"]
    cmds["Tauri commands"]
    pty["pty.rs: pseudo-terminals"]
    live["live.rs: live status"]
    progress["progress.rs: update delivery"]
    api["api.rs: local API on 127.0.0.1"]
    review["Delegation and cross-review"]
  end
  subgraph Core["yade-core: Rust library"]
    readers["Log readers: transcript, codex_log, agy_log"]
    store["store.rs: SQLite"]
    usage["usage, tokens"]
    catalog["catalog, models: roles and models"]
  end
  CLIs["claude, codex, agy: running in the pseudo-terminals"]
  logs[("Conversation logs written by each CLI")]

  list <-->|"invoke, events"| cmds
  xterm <-->|"keys, output"| pty
  pty --> CLIs
  CLIs -->|"write"| logs
  CLIs -->|"ade command via curl"| api
  readers -->|"read"| logs
  cmds --> readers
  cmds --> store
  cmds --> usage
  cmds --> catalog
  live --> readers
  live -->|"task-live events"| list
  api --> review
  review --> pty
  progress -->|"typed into the lead's input"| pty
```

### Layout

```
crates/yade-core   Core library: parses each CLI's logs, usage, models and roles; SQLite store
crates/yade        CLI (yade) for debugging and background jobs
app/src-tauri      Desktop app: terminals, local API, live status, delegation, cross-review, auto-update
app/ui             UI: index.html + app.js + app.css; vendor/ holds xterm and icons
tests              End-to-end script and fake agents (exercise delegation and review without real models)
```

### Design notes

**Read, don't take over.** Every CLI already writes its conversation to disk: Claude to `~/.claude/projects/**/<session>.jsonl`, Codex to `~/.codex/sessions/**/*.jsonl`, Gemini (Antigravity) to SQLite under `~/.gemini/antigravity-cli/`. `yade-core` parses each format into the same shape — messages, the steps of the current turn, context usage, token usage. Large logs are read from the tail (starting at 1.5 MB and growing only as needed) and cached by file length, so multi-hundred-MB logs stay fast.

**Real terminals.** Each task is a pseudo-terminal (`portable-pty`) that starts the CLI through your login shell and streams output to xterm.js. ADE only writes into a terminal for actions you take and for messages between agents. Permission prompts are left to the CLI; ADE just passes the permission flags you picked when the task started.

**Status detection (`live.rs`).** First the log (did a turn start, which steps ran, did it end), then the screen: unchanged for minutes once timers are stripped out, how long background commands have been running, whether a menu is waiting for a choice, whether an error is on screen (and whether it's a transient one the CLI will retry or a login/quota issue). Results are pushed to the UI as events; the UI never polls.

**Agent-to-agent messaging (`api.rs` + `progress.rs`).** The `ade` script calls the local API with curl, identifying the caller by the `YADE_TASK` environment variable. Dispatching starts a sub-task with the chosen model. Hand-backs, questions and stops are batched for a few seconds into one `[ADE · 子任务进展] …` message, typed into the lead's input once its terminal is idle and nobody is typing. Undelivered updates are re-queued after a restart.

**Cross-review.** When a role runs `ade done`, ADE holds the hand-back and starts a review with another vendor's model (one reviewer per tool per lead task; later reviews go to the same one). When the review finishes, the original hand-back and the verdict go to the lead together. A reviewer's own hand-back is never sent for review.

**Local-only data.** Tasks, projects and settings live in `~/Library/Application Support/YOLO ADE/yade.db` (SQLite); role descriptions, reports and handover notes in `~/.yolo/ade/`. ADE doesn't send your data anywhere: quotas come from what each CLI stores locally. The only outbound requests are an empty connectivity check against each vendor's official endpoint ("can this model be reached?") and each CLI's own update command.

## Code signing (optional)

Builds are ad-hoc signed by default, so macOS treats every rebuild as a new app and asks again for permissions such as App Management. To keep them, create a self-signed code-signing certificate in Keychain Access and add `app/src-tauri/tauri.macos.conf.json` (git-ignored):

```json
{
  "identifier": "com.yourname.yoloade",
  "bundle": { "macOS": { "signingIdentity": "Your Certificate Name" } }
}
```

Tauri merges it into `tauri.conf.json` at build time.

## Limitations

- macOS on Apple silicon only; terminal and process handling rely on macOS APIs.
- Gemini (Antigravity) stores sessions in an undocumented format parsed from real data; CLI updates may require changes.
- Conversation logs for Kimi and Cursor Agent aren't parsed yet — use their terminals.

## Third-party model

Voice input tells your voice apart from others with [CAM++](https://github.com/modelscope/3D-Speaker) (3D-Speaker, Apache-2.0). It is not bundled: ADE downloads it (about 28 MB) the first time you use voice input, and it runs only on your Mac.

## License

[MIT](LICENSE)
