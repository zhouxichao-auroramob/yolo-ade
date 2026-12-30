# YOLO ADE

A macOS app for running **Claude Code, Codex and Gemini (Antigravity CLI)** side by side in one window. See at a glance which agent is working and which is waiting for you, answer with a click, and have another vendor's model check the result.

[Download for Mac](https://github.com/zhouxichao-auroramob/yolo-ade/releases/latest) · [Download for Android](https://zhouxichao-auroramob.github.io/yolo-ade/dl/YOLO-ADE-android.apk) · [Website with a live demo](https://zhouxichao-auroramob.github.io/yolo-ade/) · [中文使用说明](https://zhouxichao-auroramob.github.io/yolo-ade/guide.html)

[![YOLO ADE: the task list on the left, a conversation with a choice to make on the right](site/img/share.png)](https://zhouxichao-auroramob.github.io/yolo-ade/)

ADE stands for Agent Development Environment. It is free and open source, works with the accounts you already have, and is available in Chinese and English.

## How it works

Every task is one agent, running its official CLI in a real terminal inside the app, with your own login, permissions and settings. The same agent follows a task from start to finish. ADE reads the conversation log the CLI writes to disk and turns it into a readable page and a status.

## Features

### Tasks

- **Status at a glance.** The list groups tasks into working, needs you, waiting for your reply and running in the background, with one line on what each is doing. A task that is stuck, crashed, or out of quota says so, and temporary errors are retried.
- **Answer with a click.** Questions and choices become buttons. Replies can also contain sliders, checklists, side-by-side options, charts and progress that you use directly in the conversation.
- **Everything in the conversation.** Pictures, code changes, HTML reports and the full output of each step open without leaving the page.
- **Subagents and background commands.** They are listed under their task. Read what they are doing, send them a message, or stop them.
- **Picks up where it left off.** After a restart, tasks reopen their original conversations. Deleted tasks stay in the trash for 7 days.

### Better results

- **Cross-review.** A model from another vendor checks the work for correctness, performance and code design, and its findings go back to the agent. Start one whenever you like, or turn on automatic review for a task: it runs only after larger changes (300+ lines of code or a 100+ line plan).
- **Professional prompts.** When you don't know the right term, describe it in your own words. ADE reads the recent conversation and rewrites it as a precise prompt, with options for anything still undecided.
- **Scheduled tasks.** See and manage the schedules your tasks have created.
- **Skills and instruction files.** See the skills installed for each CLI, and get suggestions for trimming CLAUDE.md and AGENTS.md that you accept one by one.

### Voice

- **Dictation** that fixes misheard words as you speak, using the names and terms in the current task, and leaves out other people's voices.
- **Hands-free mode.** Double-press right ⌘ and talk: open a task, send a message, change a setting. It reads out finished work and questions, and asks before anything risky.
- **Translation.** Write in your language, send in English, and read replies with the translation underneath.

### Away from your desk

- **Android app** ([source](https://github.com/zhouxichao-auroramob/yolo-ade-android)). Follow tasks, answer, send pictures and talk. Traffic is end-to-end encrypted and only phones you allow can connect.
- **Two Macs.** Projects, tasks and conversations stay in sync over SSH. A project can also run on any other machine you can reach over SSH.

### Models and usage

- Choose the model and effort level for each task, and change them midway.
- See the quota and reset time of each account, and token use by hour and by day.
- See how full the context is, and set the point at which it gets compacted.

## Install

1. Download the `.dmg` from [Releases](https://github.com/zhouxichao-auroramob/yolo-ade/releases/latest) and drag the app into Applications. It needs a Mac with Apple silicon.
2. The app isn't signed with an Apple Developer certificate, so macOS blocks the first launch. Run this once:

   ```bash
   xattr -dr com.apple.quarantine "/Applications/YOLO ADE.app"
   ```

3. Install and log in to at least one of these CLIs. ADE doesn't include them.

   | Vendor | Command | Install |
   |---|---|---|
   | Anthropic | `claude` | [Claude Code](https://code.claude.com/docs) |
   | OpenAI | `codex` | `npm i -g @openai/codex` |
   | Google | `agy` | Antigravity CLI |
   | Moonshot | `kimi` | Kimi CLI (terminal only) |
   | Cursor | `cursor-agent` | Cursor Agent CLI (terminal only) |

ADE starts them through your login shell, so proxies, `PATH` and functions in `.zshrc` all apply. New versions of ADE show up at the bottom left of the window.

## Getting started

1. **Add a project**: one or more folders. Several projects can share a folder.
2. **Start a task** with ⌘N: pick a model and effort level, and describe the work.
3. **Carry on with something else.** When the task needs you, it moves to the top of the list and a card shows what to decide.

| Key | Action |
|---|---|
| ⌘N | New task |
| ⌘J | Show or hide the terminal |
| ⌘⇧M, or hold right ⌘ | Dictate |
| Double-press right ⌘ | Hands-free mode |
| ⌘S | Set aside what you are typing |
| ⌘L | Quote the selected text |
| `@` | Refer to another task |
| `/` | Slash commands |
| Tab | Fill in the suggested next message |

## Privacy

Projects, tasks and settings stay on your Mac, in `~/Library/Application Support/YOLO ADE/` and `~/.yolo/ade/`. The Mac app needs no ADE account and collects no analytics. ADE goes online for:

- **The agents**, which talk to their own vendors as usual. Small jobs such as task summaries, translation, voice correction and prompt writing also run through those CLIs, with your accounts, so the text involved goes to that vendor.
- **Checks and updates**: whether each vendor can be reached, new versions of ADE and of the CLIs.
- **The phone**, if you connect one. A relay server passes on encrypted data that it can't read.
- **Voice**: macOS speech recognition runs on the device where your language supports it, and otherwise uses Apple's servers. Telling voices apart happens on your Mac, with a model of about 28 MB that is downloaded the first time.

Permission prompts are left to each CLI. ADE does not approve them for you.

## Commands for agents

Every terminal ADE opens has an `ade` command, so agents can reach other tasks and models. It talks only to `127.0.0.1`, with a token that changes on each launch.

| Command | Purpose |
|---|---|
| `ade call --by claude\|codex\|gemini "<question>"` | Ask another vendor's model for an opinion |
| `ade review "<focus>" [--by …]` | Have another vendor's model review this task's work |
| `ade read <id> [lines]` | Read another task's recent conversation |
| `ade send <id> "<message>"` | Send a message to another task |
| `ade secret "<why>" '<command>'` | Run a command that needs a password, which you type on the Mac or phone |
| `ade ui` | Show how to put sliders, charts and other components in a reply |

## Development

Requires macOS on Apple silicon, [Rust](https://rustup.rs) and Node.js 18 or later. The interface is plain JavaScript, with no framework and no build step.

```bash
git clone https://github.com/zhouxichao-auroramob/yolo-ade.git
cd yolo-ade/app
npm install
npx tauri dev                       # run it
npx tauri build --bundles app dmg   # build the app and installer into ../target/release/bundle
```

Tests: `cargo test -p yade-core` from the repository root, and `node tools/ask_test.mjs` (also `blocks_test`, `scroll_test`, `voice_send_test`) for the interface.

```mermaid
flowchart LR
  ui["Interface<br/>app/ui"] <--> shell["Desktop app<br/>app/src-tauri"]
  phone["Android app"] <-->|"encrypted relay"| shell
  shell -->|"starts in real terminals"| clis["claude, codex, agy"]
  clis -->|"ade command"| shell
  clis -->|"write"| logs[("Conversation logs")]
  core["yade-core"] -->|"read"| logs
  shell --> core
```

| Path | What it holds |
|---|---|
| `crates/yade-core` | Reads each CLI's logs, usage, models and skills; stores projects and tasks in SQLite |
| `crates/yade` | Command-line tool for debugging and background jobs |
| `app/src-tauri` | Terminals, live status, cross-review, voice, phone connection, sync and updates |
| `app/ui` | The interface |
| `site` | The website |
| `tools`, `tests` | Interface tests, release scripts and an end-to-end script with fake agents |

ADE reads logs instead of taking over: Claude writes `~/.claude/projects/**/*.jsonl`, Codex `~/.codex/sessions/**/*.jsonl`, and Gemini SQLite files under `~/.gemini/antigravity-cli/`. Large logs are read from the end, so long conversations open quickly.

### Code signing (optional)

Builds are ad-hoc signed by default, so macOS treats every rebuild as a new app and asks again for permissions such as App Management. To keep them, create a self-signed code-signing certificate in Keychain Access and add `app/src-tauri/tauri.macos.conf.json` (git-ignored):

```json
{
  "identifier": "com.yourname.yoloade",
  "bundle": { "macOS": { "signingIdentity": "Your Certificate Name" } }
}
```

Tauri merges it into `tauri.conf.json` at build time.

## Limitations

- The Mac app needs Apple silicon. The phone app is Android only, and its interface is in Chinese.
- Gemini (Antigravity) stores conversations in an undocumented format, so a CLI update may need changes here.
- Kimi and Cursor Agent run in the terminal only; their conversations aren't shown as pages yet.

## Credits

Telling voices apart uses [CAM++](https://github.com/modelscope/3D-Speaker) from 3D-Speaker (Apache-2.0).

## License

[MIT](LICENSE)
