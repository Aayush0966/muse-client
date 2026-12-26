# Muse Client

A small desktop app for [Muse](https://muse.ai). Keep two or more Muse accounts in one window, watch what each one is doing, and decide what it may do on your computer.

![The Now screen: a box to start a task, a card for each Muse, what was finished today and your workflows](docs/images/now.webp)

<sub>The pictures use sample data.</sub>

> [!IMPORTANT]
> This is an unofficial client. It talks to Muse through the private protocol the website uses, which is not a supported API. Muse can change it without notice, and using it may not be allowed by Muse's terms. [More about this](LIGHT-CHAT.md).

## What it does

**Several Muses, side by side**
- Each account has its own private profile, colour and pages, and stays signed in.
- One Muse can ask another a question and use the answer.

**Now, on one screen**
- Start a task with either Muse, see what each one is doing with the page it works in, answer what is waiting, read what was finished today, and run a workflow again.

**Workflows for what you do again and again**

![A workflow on its way: the Muse's gem has reached a step that asks before it merges](docs/images/workflow.webp)

- Do a task once and it becomes a workflow, with inputs, conditions, steps where Muse decides, and stops for your yes.
- Watch it travel its path, step by step, with the page it works in beside it.
- When a button moves, it finds the new one and asks you before using it.
- Five are included: check a pull request, merge and release, deploy, check MST and check mail. [How workflows work](docs/workflows.md).

**A full chat**

![Iris at work in a chat, with the page she is reading in the Activity panel](docs/images/chat.webp)

- Attach files, preview what Muse makes, search, dictate, and run code blocks in a sandbox.
- Everything Muse does for one request is one short turn: what it is doing now, then the answer. Open it to see every step.
- The Activity panel shows the page Muse is working in, live. Click it to open the page beside the chat.
- Quick ask puts a question to either Muse from any program.

**Top pill & voice** (Linux Wayland)
- Stays hidden while listening silently for "Hey Nova" (or toggle anytime), appears on wake with live exact-command status and session token usage, and re-hides on sleep.
- Each wake-to-sleep session runs in its own dedicated Work-mode chat; click **Open in Muse** to jump straight to that pill session.
- Optional local Ollama word cleanup fixes speech-to-text mistakes (such as "orth" → "auth") using chat context, custom vocabulary, and one-click `qwen2.5:0.5b` download in Settings.
- Under full access, non-destructive actions run automatically while showing the exact command on the pill; destructive or breaking actions always ask first (`sudo` and password fields stay refused).

**In your meetings** (Linux)

![Iris in a Google Meet call, with what was said beside it](docs/images/meeting.webp)

- In **Settings → Meetings**, paste a Google Meet link and a Muse joins as a visible guest, for example "Iris (AI)". Someone in the call lets it in.
- It hears the call and answers aloud when someone says its name. You can also make it speak only when you say so, or let it help by itself.
- Ask it something privately during the call, and get a summary afterwards.
- Your own microphone and speakers are not used.

**Muse at work in your app**
- Muse can open websites, read them and click in them. Pages never open by themselves on your screen. You can take over a page, or pause Muse everywhere.
- Choose which skills each Muse has, in **Settings → Skills**.
- If you allow it, Muse can read files, edit them and run commands in folders you pick.

**You decide**

![Two requests for permission waiting on the Now screen](docs/images/approval.webp)

- Muse asks before it writes a file or runs a command that changes something. Each question comes to one place: the app while you use it, otherwise the top pill, and a notification only when neither is on screen. Set a chat to ask less often if you like.
- Each request shows exactly what will run, and when the request expires.
- Even with **Approve all**, commands that delete, publish, change the system or name a secret file still ask. `sudo` never runs.
- Computer access and the shell are off until you turn them on.

**Comfortable all day**

![The Tourmaline, Ruby and Jade themes in Settings](docs/images/themes.webp)

- Three dark themes with their own artwork and fonts: Tourmaline, Ruby and Jade. Choose in **Settings → Look**.
- Four text sizes and a compact layout.

## Install

### Linux

```sh
curl -fsSL https://raw.githubusercontent.com/Aayush0966/muse-client/main/install.sh | sh
```

This installs `muse-client` to `/usr/local/bin`, with its desktop entry and icon under `/usr/local/share`. It asks for `sudo` if needed.

| Variable | What it changes |
|---|---|
| `MUSE_VERSION=v0.1.1` | Installs that release instead of the latest |
| `MUSE_PREFIX="$HOME/.local"` | Installs for you only, without `sudo` |
| `MUSE_BIN_DIR="$MUSE_PREFIX/bin"` | Puts the program in another folder |

There are also `.deb` and `.AppImage` files on the [releases page](https://github.com/Aayush0966/muse-client/releases/latest). Running code blocks for Python, shell and similar languages needs `bwrap` (bubblewrap).

Meetings need Google Chrome or Chromium and the package `pulseaudio-utils`, which also works with PipeWire. Install `espeak-ng` too: it speaks when Muse's own voice is not available.

### Windows

Download the `.exe` or `.msi` installer from the [releases page](https://github.com/Aayush0966/muse-client/releases/latest).

### macOS

There is no download yet. You can [build it yourself](#build-it-yourself).

## First steps

1. Open the app and choose **Sign in with muse.ai**.
2. Add another account in **Settings → Accounts**.
3. To let Muse work with your files, add a folder in **Settings → What Muse can do**.

## Shortcuts

| Keys | What they do |
|---|---|
| `Ctrl K` | Go to any chat, page, screen or action |
| `Ctrl 1` to `Ctrl 9` | Switch account |
| `Ctrl Tab` | New page beside the chat |
| `Ctrl F` | Search your chats |
| `Ctrl M` | Start or stop dictation in chat |
| `Alt A` / `Alt D` | Allow once, or don't allow, the first request waiting |
| `Ctrl Shift M` | Show or hide the app from anywhere |
| `Ctrl Shift Space` | Quick ask from anywhere |

On Wayland, the two that work from anywhere depend on your desktop allowing them.

## Your data

- Your sign-ins and settings stay on your computer. Signing out deletes the account's login.
- What you send, and what Muse reads with its tools, goes to Muse. Dictation goes to Meta's speech service, as it does on the website.
- In a meeting, what everyone says goes to the same speech service and then to your Muse. Tell the others before it joins: some places require everyone to agree.
- The optional [relay](docs/relay-deploy.md) lets Muse reach the app through a server you run yourself. It is off until you set it up.

[LIGHT-CHAT.md](LIGHT-CHAT.md) lists what is stored and where.

## Build it yourself

You need [Node.js](https://nodejs.org), [Rust](https://rustup.rs) and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system. On Windows you also need [NASM](https://www.nasm.us). On Ubuntu or Debian, install these packages:

```sh
sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libasound2-dev
```

Then run the app while you work on it:

```sh
npm ci
npm run tauri dev
```

Or build the installers:

```sh
npm run tauri build
```

[VS Code](https://code.visualstudio.com/) with the [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) and [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer) extensions works well.

## More to read

- [LIGHT-CHAT.md](LIGHT-CHAT.md): how the chat works, its limits and what it stores
- [DESIGN.md](DESIGN.md): how the app should look, and why
- [docs/relay-deploy.md](docs/relay-deploy.md): setting up the relay
- [docs/outbound-channel.md](docs/outbound-channel.md): how the relay and the shell are kept safe
- [PROJECT.md](PROJECT.md): goals and roadmap
