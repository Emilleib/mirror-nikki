# Mirror Nikki

A 2D face for the agent you already have. Or just a quiet companion on your desktop: everything beyond the figure is up to you.

<img src="assets/front.png" alt="Nikki, with teal hair and a diary that has a little mirror on its cover, beside the chat page" width="640">

The figure stands on your desktop, blinks, breathes and looks about. Drag it where you like. If it covers something you need, right-click it: it goes faint and lets clicks
through, and is back once the pointer leaves. A click opens a small panel, and under **More**
you turn on what you want:

- **Tasks**: a list with days
- **Schedule**: reminders, scripts and small jobs at set times
- **Pings**: Claude Code, or any program that speaks MCP, says when something is done; tell your companion beforehand what to do then, or if no word comes in time
- **Wardrobe**: several looks to change between, each with its colours: with a click, by asking, or at set times with Schedule
- **Expressions**: smiles, worried looks and nods that go with what is said, as your companion's character would make them
- **Music**: what a player or browser plays, with buttons to pause and skip, or by asking (Linux and Windows)
- **LLM** and **Chat**: any service that speaks OpenAI's API, one on your own computer too, or Claude Code
- **History**: several chats, kept and listed
- **Voice** and **Listening**: with a service of your choice, and a keyboard shortcut for the microphone
- **Wake word**: a phrase of your own, such as “Hey Nikki”, starts the microphone, and if you pause, a short “Yes?” asks for your question; it is recognised on your computer
- **Notifications**: calls out what the apps you choose announce, by plain rules and without a model (Linux)
- **your own modules**: a few lines of Lua, or any MCP server

With nothing on, there is only the figure. That is fine too.

Nikki is only the default. Use your own pictures, or an [Iki](https://www.npmjs.com/package/@ikijs/engine) model, and choose the colours or have them matched. With
Claude Code and Node.js, the app can also turn a single picture into a moving figure.

It is one file of about 18 MB that needs no browser, no Node and no graphics driver, and takes about 12 MB of memory with only the figure.

## Get it

There is one file for each system:

- **Linux**: X11, or Wayland with XWayland
- **macOS** 12 or newer, with an Apple processor
- **Windows** 10 or newer, 64 bits. So far it has only been tried under Wine.

To build it on Linux you need [Rust](https://rustup.rs) 1.94 or newer, a C compiler and a static libc (`libc.a`; part of glibc on Arch, `glibc-static` on
Fedora, `libc6-dev` on Debian):

    build/linux/build.sh
    dist/linux/mirror-nikki

`build/mac/build.sh` and `build/windows/build.sh` make the others, on Linux as well; `HACKING.md` says what they need.

## Your own modules

    mirror-nikki --new water-count     # makes a folder with a small working example
    mirror-nikki --check FOLDER        # tries it

[`modules/README.md`](modules/README.md) is the guide, written so that you can simply hand it to your agent.

## What to know

- Modules in Lua cannot reach your files or the network. Modules that are programs can do anything you can, and the app says so before you turn
  one on. If a module's files change, it is off until you turn it on again.
- You are asked before the assistant uses a program's tools, saves a script, or, with Claude Code, edits a file or runs a command.
- Keys are kept in files only your account can read. They are not encrypted.
- What you write goes to the service you chose, and nowhere else.

How it is made, and why: [`HACKING.md`](HACKING.md).

## Licence

MIT, see `LICENSE`. What others made and is built in is listed in `THIRD-PARTY.txt`, which `build/licences.py` writes.
