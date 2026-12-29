# How Mirror Nikki works

For whoever changes the app itself, person or agent. To add something to it, a module is usually enough: see `modules/README.md`.

## How it is made

In `src/`, which the names below leave out:

- `main.rs` and `window/`: the program, its two windows, and the file for each system
- `figure/`: models and pictures, how they move, how they are drawn, and rigging
- `panel/`: the panel's pages, its colours, and its drawing
- `chat/`: the conversation, services and Claude Code
- `modules/`: modules in Lua, and those that are programs. The modules that come along are in the `modules/` folder beside `src/`
- `sound/`: voice and microphone, with a file for each system
- `music/`: the players that are open, on Linux and Windows
- `notices/`: notifications of other apps, on Linux
- `wake/`: the wake word
- `system/`: what else systems have in ways of their own, and where on the screen things stand

In more detail:

- `figure/model.rs` reads and checks an `.iki`; `figure/pose.rs` bends it; `figure/motion.rs` moves it. Ported from @ikijs/engine 0.16.0 (MIT).
  Not there yet, and refused with a reason where it matters: loops, hair chains, occlusion, non-PNG textures.
- `figure/raster.rs` draws on the processor, front to back, eight pixels at a time with AVX2, else one. Each piece's
  triangles first note which texel every pixel wants, and a whole row is then read at once: they are only a few pixels wide.
  OpenGL was left out on purpose: the driver alone took 90 MB here (Mesa, AMD), and the figure takes 9.
- `figure/stage.rs` shrinks the textures to what the figure's size on screen needs, and says whether it moved visibly (0.02 pixels). The window looks sixty
  times a second, and passes over every other look while it only drifts: about 33 drawings a second instead of 60;
  only then is it drawn. `window/mod.rs` is what the windows do, `window/x11.rs`, `window/mac.rs` and `window/windows.rs` are the windows themselves, `system/place.rs` where it stands.
- `modules/mod.rs` is Lua: each module has one of its own, without `io`, `os`, `require` or `load`, with 64 MB and a second for
  each call. A page is drawn anew after every event, by egui. `panel/desk.rs` is what stands in the panel, `panel/theme.rs` its colours,
  `panel/paint.rs` draws egui's triangles on the processor. `window/panel.rs` is its window: XKB keys with compose, clipboard. No input
  methods yet (Chinese, Japanese), and only the letters of the fonts inside: JetBrains Mono (OFL, assets/FONT-LICENSE) and egui's own (Latin, Greek, Cyrillic, some emoji).
- Kept in `~/.config/mirror-nikki` (macOS: `~/Library/Application Support/mirror-nikki`, Windows: `%APPDATA%\mirror-nikki`): `settings.json`, `float.json`, `kept/MODULE.json`, `modules/` with the user's own.
- `tests/same.rs` compares the figure with the original engine, whose answers `tests/tools/original_engine.js` writes; without them it checks
  nothing. `tests/desk.rs` types and clicks in the panel without a window. `tests/tools/speed.rs` times a frame.
  Tests build fastest with `cargo test --profile quick`.

## More decisions

- The core is the figure, its buttons, the panel and the list of modules. Everything else is a module, off until chosen.
- LLM, Chat and History (`chat/talk.rs`) are part of the app, not Lua: no module sees the key or the network. `chat/service.rs` speaks
  OpenAI's API over ureq and rustls, never follows a redirect, and gives a key only to the service it was typed for. `chat/turn.rs` is
  the conversation: the model answers on a thread, tools run in the window's own, and an eventfd wakes its loop.
- Keys are in `llm.key`, `ears.key` and `voice.key`, readable by this account alone, not encrypted. Voice and Listening use the
  LLM's service unless they have an address of their own.
- `sound/mod.rs` speaks PulseAudio's protocol itself (PipeWire understands it), so no system library is needed. Services must answer in
  wav: there is no mp3 decoder. Listening ends after 1.6 s of silence, or when the microphone is pressed again.
- `SOUND=1 cargo test --profile quick --test sound` needs a sound system whose default source is the monitor of its default sink.
- The microphone's shortcut (`system/shortcut.rs`, part of Listening, Ctrl+Alt+M until another is chosen) is registered by the app on macOS (Carbon, the one way that needs no
  permission) and Windows. On Linux a Wayland desktop keeps such keys to itself, so its own settings run `mirror-nikki --talk`, which
  tells the running app by an X message.
- The wake word (`wake/`) is any phrase, said three times. `wake/ear.rs` runs Google's speech_embedding by itself, no library: 96 numbers
  every 80 ms, computed from the new sound alone, under 1 % of a core. They are evened out by the statistics of other sound and aligned
  with the three takes. The limit is set for each phrase by how far ordinary speech is from it. `assets/wake/wake.bin` holds the network,
  the statistics and that speech, as numbers; `assets/wake/LICENSE` says where they are from. Do not add openWakeWord's own wake words or
  its feature sets: they are not for commercial use.
- After the phrase, whoever goes on talking is recorded in one piece. After a second of silence a short word asks for the question (`Gate` in
  `sound/mod.rs`): it is made ready at once, said only then, and `record` leaves out all that comes in while it is said and 250 ms after.
- Only numbers of the three takes are kept (`kept/wake.json`), never sound. The microphone is closed while a reply is made or said and when
  the part is off. Once the phrase is heard, the open microphone goes over to `record()` with the last half second, so that a question
  said in one go with the phrase arrives whole.
- `WAKE_CHECK`, `WAKE_SOUNDS` and `SOUND` turn on the longer tests of it, see `tests/wake.rs`.
- Whatever a tool keeps gets a line in the chat, also if the module does not say so or fails afterwards. The model's word is not
  taken for it.
- `LIVE=MODEL cargo test --profile quick --test talk live -- --nocapture` talks with a real model of Ollama.
- Claude Code as the LLM (`chat/mind.rs`): `claude -p` in one folder, one session a chat. The modules' tools and the question for leave
  reach it over MCP, from a server inside the app that lives for one message, behind a token made for it. Unless the user follows
  their own Claude Code settings it runs with `--restricted`, and every edit and command waits for Allow.
- `LIVE=haiku cargo test --profile quick --test mind live -- --nocapture` tries the real one in a scratch folder, on your plan.
- Texts never call the character he or she: anyone can be on show. A button's label is a word or two.
- The look (`figure/looks.rs`, kept in the data folder's `look/`): Nikki, pictures (`figure/pictures.rs`: at least one; others for speaking,
  blinking, listening, thinking) or an .iki model. `panel/dress.rs` is Look and Colours under More. Hair chains in a model are passed over.
- "Rig this picture" (`figure/rig.rs`) runs Claude Code with Iki's tools, fetched by npm at the versions in `assets/rig`; it needs Node.js
  and a Chromium browser on the computer, the rest of the app does not. `LIVE_RIG=haiku PICTURE=x.png cargo test --profile quick
  --test look rigging_begins -- --nocapture` tries the start of it for real, on your plan.
- Schedule's scripts (`modules/scripts.rs`): plain files in the data folder's `automations/`, or where the user says. Each is allowed once, by
  the hash of its contents, in Chat or on the page, and a copy of exactly that is what runs; no model is needed for it. Only the app's own
  Schedule gets `app.scripts`, never a module of the user's.
- Pings (`modules/pings.rs`, `modules/pings/`): `--mcp` is a small MCP server that the other program starts. It only leaves files in the data
  folder's `pings/`, and reads the names that are expected from `kept/pings.json`; the module does the rest. A ping's words are another
  program's: the assistant is given them only in a turn that asks before it acts. Only the app's own Pings gets `app.pings`.
- Wardrobe (`modules/wardrobe.rs`, `modules/wardrobe/`): each outfit is a folder in the data folder's `wardrobe/`, laid out like `look/`, and is
  copied over that one when it is put on. An outfit is known by the hash of its pictures and model; its colours go back into
  it when another is put on. What is hidden from below is one value in `look/look.json` for every look, and no part of an outfit. A look that is in no outfit is kept first, so changing never loses one. Schedule starts them as `Wear NAME`,
  without a model. What is removed last stays in `wardrobe/removed/`, for Undo; Nikki, who has no files, is only marked as not wanted.
  Only the app's own Wardrobe gets `app.wardrobe`.
  Small models take a reminder for the deed, or change at once although a time was named: both modules refuse that once and name the right call.
  `LIVE=MODEL SAY='...' cargo test --profile quick --test wardrobe live -- --ignored --nocapture` tries sentences with a real one.
- Expressions (`figure/face.rs`, `modules/faces.rs`, `modules/expressions/`): the faces and gestures are the model's own (`expressions` and `motions` of the `.iki`),
  laid over what it does by itself. The mouth's bend may go to three times what the model has, as nobody would see it otherwise; shut eyes and a dropped jaw
  go back after two seconds; the voice always has the mouth. The assistant writes `[smile]` before a sentence, which costs no extra call. `chat/turn.rs`
  takes the marks out, and the speaker tells of each when its sentence begins. Pictures have no faces, so nothing is said of them to the model then.
  `cargo run --profile quick --example faces` draws them all; `LIVE=MODEL WHO='a character' cargo test --profile quick --test faces live -- --ignored --nocapture` shows what a real model makes of them.
- Music (`music/`, `modules/music/`): the players that are open, over D-Bus (MPRIS) on Linux and through Windows' own list of media sessions.
  A thread of its own talks to them, so one that hangs holds up nobody; nothing is asked while neither the page nor the assistant wants it.
  Not on macOS, which has no public way. Only the app's own Music gets `app.music`. Wine has no such list: on Windows only the refusal is
  tested. `LIVE=MODEL cargo test --profile quick --test music live -- --ignored --nocapture` tries it with a real model.
- What can grow long is searched, folded or scrolled: More shows a line for each module and the rest when it is opened. What a program may do
  is always shown before it is turned on.
- MCP servers as modules (`modules/program.rs`): the app is the client, over stdin and stdout. They run on threads, so `chat/turn.rs` goes on when
  one has answered. `modules/README.md` has the guide.
- How the user is asked for leave (`chat/ask.rs`): in one short sentence that names what is about to happen, put another way each time. No model words it.
- Programs can ask the user midway (MCP elicitation), tell what they are at (progress), have settings, and work in the background: then
  the call stays open in `modules/program.rs` (`Job`), and `chat/talk.rs` begins a turn of its own with the news (`End`, role `report`).
- Undo: any tool, in Lua or a program, can return what takes it back. The value is kept with the chat line (`turn::Undo`), and only
  the module understands it.
- A module of the user's own is off again after any change to its files, until the user turns it on.
- Heavy or shared work (HTTP, sound, timers, secrets) is Rust, offered to Lua as functions of `app`.

- Notifications (`notices/`): what other apps announce is judged by plain rules, by app and words, and never reaches a model, a chat or a file.
  Linux: a monitor on D-Bus, for `org.freedesktop.Notifications` and `org.gtk.Notifications`. Not on macOS, on purpose: it has no way for
  it, and what would do (the Accessibility permission, or Full Disk Access) also opens every window and key, or nearly every file. Not on
  Windows, which hands them only to apps from an installer of its own kind.

A second, small model may be named in the LLM tab (`small` in `llm.json`). It gets only what needs neither tools nor thought, each with a
short order of its own in `chat/ask.rs` and no character, which makes small models solemn and wrong: telling how a job in the background
went (if it fails, the usual model does it), and the few words before a reminder. The reminder itself is always said as it was written.
It is not asked while the usual model works, as a computer may not have room for both.

A program can have the assistant speak first (modules/README.md). That is a passing chat, `passing` in `chat/talk.rs`: it is never written to disk and
goes half an hour after its last word. It stays if a tool did something, if they press Keep, or if the model marks its reply `[keep]`; it is asked to
choose between that and `[chat]` with every message, as small models forget a mark that is only sometimes due.

A right-click makes the figure step aside: `Screen::through` lets clicks pass, `system/aside.rs` says when to come back. Wayland does not tell
where the pointer is over other windows, so there the figure takes clicks again for a few milliseconds now and then: if the pointer is
over it, that is told at once.

## Building for the Mac

`build/mac/build.sh` makes the Mac program on Linux; the first lines of `build/mac/cargo` say what that needs. `build/mac/stubs.py` lists the functions
used of Apple's libraries: a new one goes in there, under the library it is really in, or the program does not start. `sound/` has
the sound of each system. macOS does not end children with their parent, so `system/bound.rs` starts them through this program.

## Building for Windows

`build/windows/build.sh` makes `mirror-nikki.exe` on Linux with mingw-w64; the first lines of `build/windows/cargo` say what that needs. It is
one file that loads only what Windows has. What systems have in ways of their own, apart from windows and sound, is in `system/`.

- `window/windows.rs`: layered windows with an alpha channel. Where nothing is drawn, a click goes to what lies behind, until the pointer is over the
  figure. An app that covers the whole screen covers the taskbar too, so the figure may then stand down there.
- `system/bound.rs`: a job object ends what the app started, even if the app is killed.
- Claude Code must be the one with `claude.exe`: Windows gives npm's `claude.cmd` no text of several lines.
- Modules name their program without an ending (`./water`), and `water.exe` is found.
- Tests under Wine, with a prefix of its own and without a screen, or Wine changes the menu and file types of whoever runs it:

      export WINEPREFIX=/tmp/some-folder WINEDLLOVERRIDES="winemenubuilder.exe=;mscoree=;mshtml="; unset DISPLAY WAYLAND_DISPLAY
      APP=1 build/windows/cargo build --profile quick --target-dir target/windows
      export APP=$PWD/target/windows/x86_64-pc-windows-gnu/quick/mirror-nikki.exe CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine
      build/windows/cargo test --profile quick --target-dir target/windows
