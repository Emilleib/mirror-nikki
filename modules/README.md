# Modules

Everything besides the figure is a module: a folder with `extra.json` and `module.lua`, or with `extra.json` and a program
(see the end). Nothing is compiled. This guide is
written for an agent asked to make one, and works for people too.

## Make one

1. `mirror-nikki --new water-count` makes the folder, with a small working example in it. Names are small letters, digits
   and dashes, 24 at most. Folders starting with `_` are ignored.
2. Edit the two files.
3. `mirror-nikki --check FOLDER` starts it, draws its page and lists its tools. `mirror-nikki --check FOLDER add '{"count": 1}'`
   runs a tool. Neither touches what the module has kept.
4. Ask the user to turn it on: More, Modules. Only they can. After any change it is off until they turn it on again.

## extra.json

- `title` (24 letters at most), `about`: what the user reads.
- `rules`: a sentence or two for the assistant on when to use the tools. Optional.
- `icon`: lines `[x1, y1, x2, y2]` on a field of 24 by 24, for its button beside the figure. Optional.

## module.lua

It runs once when the module is turned on or the app starts, and returns a table:

- `page(ui)`: draws its page. It is called again after everything the user does, so keep what must last in local variables
  outside it. Optional.
- `tools`: a list of `{name, about, args, need, run}` for the assistant. `args` maps a name to its description, or
  to `{type = "integer", about = "..."}`; types are string, integer, number, boolean. `need` lists the ones that must be there,
  `run(args, asked)`, where `asked` is what the user wrote, returns short plain text for the assistant and, if it
  changed something, a second text for the user, such as `"Added: milk"`. A type may have an `enum`. Optional.
  With a function `leave(args, asked)` as well, the user is asked first. It returns the text for that, or nil if there is nothing to
  ask. The first line is the heading and is also said aloud: begin with a verb and name the thing, such as `Send the letter to Ann`. `run` then gets that text as a third value
  once they have said yes, so that it can check that it does only what they saw. Its errors go to the assistant, before anyone is asked.
- `undo(what)`: takes back what a tool did. When `run` returns a third value, the user gets an Undo button beside the second one, and
  that value comes back here. It is kept with the chat, so make it plain data, and check that it still fits. Optional.
- `due(free)`: called every few seconds, for what should happen at a set time. Return nil, or `{id, title, say = text}` to have it said
  aloud as a reminder and announced beside the figure (`tell = text`: the same, in just these words), or `{id, title, ask = text}` to have the assistant do it in a chat of its own, with every
  module's tools but yours; only when `free` is true. Note that it is done before you return it, or it comes again. Optional.
- `due` may also return `{id, title, module = id, run = name}` to start what a program has ready (`app.triggers()`), without any model,
  and `free = true` beside `ask`, if the user has allowed the assistant to act then without asking.
- `plan({module, trigger, title, at})`: a program wants something of its own started at that time. Optional.
- `ended(id, {title, text, again})`: how something you asked for went. `again`: nothing was done yet, so it may be tried once more. Optional.
- `look()`: a short text that the assistant is given with every message, such as the list the module keeps. Optional.

A module with tools needs nothing more: once LLM is on, its tab gets a line to ask for changes in words, and Chat can use it.

`ui` has:

| | |
|---|---|
| `ui:title(text)`, `ui:text(text, {tone, small, strike})` | `tone` is `"muted"` or `"danger"` |
| `ui:button(label, {main, plain, tone, help})` | true when it was pressed |
| `ui:tick(on, label, {round, help})` | whether it is on now; `round` is for things that get done |
| `ui:day(key, text, {hint, width})` | a text field with a calendar beside it; gives what `ui:input` gives |
| `ui:input(key, text, {hint, lines, width, most})` | the text now, and true if Enter ended it |
| `ui:choice(key, value, {{value, name}, …}, {width})` | the value chosen from a list |
| `ui:focus(key)` | puts the keyboard in that input |
| `ui:copy(label, text)` | a button that copies the text |
| `ui:row(left, right)` | functions; `right` is optional and stands at the right edge |
| `ui:fold(key, label, part, {open})` | opened and closed by its label; `open` is how it is at first |
| `ui:scroll(key, height, part)` | a long list in a place no higher than this |
| `ui:column(part)`, `ui:card(part)`, `ui:line()`, `ui:space()` | |

`app` has:

- `app.read()`: what was kept, or nil. `app.write(table)`: keeps a table of texts, numbers, booleans and tables.
- `app.date(n)`: the date `n` days from today as `2026-12-24`, and its weekday (Monday is 1). `app.days(date)`: how many days
  away it is, or nil if that is no date. `app.now()`: the time in UTC. `app.clock()`: the time here, as `2026-12-24 15:30`.
- `app.triggers()`: what programs can start at a set time, as a list of `{module, name, title}`. `app.asks()`: whether the assistant has
  anything that asks the user before it acts.
- `app.has(text, words)`: whether all these words are in the text, whatever their case; for a search field above a long list.
- `app.face(name)`: the figure makes that face or gesture for a moment, such as `"smile"`, `"sad"` or `"nod"`, if Expressions is on and it has it. `app.faces()` gives the ones it has, the faces and the gestures, each `{ name, about }`.
- `app.on(id)`: whether that module is on, such as `"tasks"`; `"chat"` means that there is an assistant.

`print` writes to stderr. Lua is 5.4 with `string`, `table`, `math` and `utf8`; there is no `io`, `os`, `require` or `load`.

## Good to know

- `error("what to do instead", 0)` in a tool goes to the assistant, which may try again. On a page, an error replaces the rest of it,
  so use `pcall` around what a user can get wrong.
- A call that takes over a second is stopped, and a module has 64 MB.

## Programs: for what Lua cannot do

A module in Lua reaches no files, programs or network. For those, write an MCP server (stdio), in any language, or use one that
exists. Its folder has an `extra.json` and no `module.lua`:

```json
{"title": "Water", "about": "Counts glasses of water.", "rules": "Add what they drank.", "command": ["python3", "server.py"], "env": {"UNIT": "ml"}}
```

- `command`: what starts it, from this folder. `env` is optional. The user can also add one that exists under More, Add an MCP program.
- It runs beside the app while it and Chat are on, with all of the user's rights. Do no more than `about` says.
- With an `icon` (above) it has a tab, with its buttons and settings. A tool named `page`, without arguments and quick, gives a text to stand
  there, for the user alone; it is called every few seconds while the tab is open. Without an icon, all of that is under More.
- For a tab like a terminal, offer two tools that the assistant does not get. `console` returns, beside an empty text,
  `"_meta": {"console": {"version": 7, "folder": "~/work", "busy": false, "lines": [{"own": true, "at": "15:30", "folder": "~", "command": "ls",
  "output": "...", "end": "exit code 2"}]}}`: `own` if the user entered it, `end` only if something went wrong, and `busy` while the last
  line is still at work. It is called twice a second with the `version` the tab has; leave the `_meta` out if that is still so. `enter` gets
  `{"text": ...}`, what the user typed, or `{"stop": true}`; it answers at once, with an error if it cannot be run.
- The assistant gets its tools in Chat. Return short, plain text; it may be spoken aloud. Small models make mistakes,
  so check the arguments and answer with an error that says what to fix.
- Every use of a tool is put before the user first, unless they let the program act freely. Tools that change nothing should say
  `"annotations": {"readOnlyHint": true}`; those are not asked about.
- A tool named `look`, without arguments and quick (3 seconds), is not offered to the assistant. Its text is given with every message.
- The environment variable `APP` is the app's own program, such as for `--quit`.
- Files it writes go into the folder in the environment variable `EXTRA_DATA`. Any other change in its folder turns it off until the
  user turns it on again. That cannot notice changes in what npx or uvx fetches, so name a version: `npx -y some-server@1.2.3`.
- A tool has 2 minutes to answer. stdout is for the protocol only; write logs to stderr.
- What the user reads about it is its title, or `"_meta": {"did": "..."}` in the result. With `"_meta": {"undo": ...}` as well, that
  line gets an Undo button. Pressing it calls the tool `take_back`, which is not offered to the assistant, with `{"what": ...}`: the
  value you gave.
- `"_meta": {"shown": "..."}` in the result stands in the chat for the user alone, up to 8000 letters. The model does not get it, so say in
  the text that it is there. It is kept with the chat.
- With `"asked": true` in `extra.json`, every call has the user's own words in `_meta.asked`, to check that the assistant does what was
  meant. Without it they are not passed on.
- To let the user set something, such as a key: `"settings": [{"name": "API_KEY", "title": "Key", "hint": "...", "kind": "secret"}]` in
  `extra.json`. It becomes a field in its tab or under More, and an environment variable of that name. `kind` is `text`, `lines`, `secret`,
  or `choice` with `"options": ["Often", "Rarely"]`, where the first is the usual one. Changing
  one starts the program anew. They are kept in a file only this account can read, not encrypted.
- To ask the user something midway, send the request `elicitation/create`. The first line of its message is the heading, and is said aloud,
  so write it as one would say it to a friend: `Should I open a window? It's warm in here.` If it begins with `May I? ` and a verb
  (`May I? Bake the cake`), the app puts the question, another way each time. Fields may be booleans and plain strings; anything else is answered with `cancel`. While it waits, the time of the call stands still.
- `notifications/progress` with a `message` shows what it is at, and gives the call another 2 minutes.
- `notifications/message` with a text as `data` and a level from `info` up stands below the module's name under More, with the time.
  From `notice` up it is also said aloud, or announced beside the figure if there is no voice. It is kept nowhere and no model sees it.
- To have the assistant begin a talk, send as `data` `{"chat": "say", "message": "...", "about": "..."}`: it says the message, and `about` tells it
  alone what that refers to, in case they answer. `{"chat": "ask", "message": "..."}` has it find its own words for what the message
  describes. This is small talk: it is forgotten half an hour after its last word, unless it leads to something, or they press Keep. Nothing
  comes of it while the app is muted, or while they are in a chat already; `"now": true` beside a `say` is for one they have just asked for.
- Two tools, not offered to the assistant, let Schedule start something at a set time: `triggers` returns a JSON list of
  `{"name", "title"}` as its text, and `trigger` gets `{"name": ...}`. Nobody is there then, so only start what the user has allowed
  before. Its text is said aloud; an empty one is no news. A result with `"_meta": {"schedule": {"title", "at", "trigger"}}`, with `at` as
  `2026-12-24 15:30`, puts one of your triggers into the schedule, or moves it if it is there.
- `_meta.schedule` of a call says whether Schedule is on. `_meta.alone` says that a scheduled job uses the tool: the user has allowed it
  to act without asking, and is not there.
- `"_meta": {"asks": true}` on a tool that puts it before the user itself, with `elicitation/create`, so that they are not asked twice.
- `"_meta": {"button": "Name"}` on a tool without arguments gives the user a button for it, in its tab or under More. Pressing it is leave enough.
- A tool that takes long says `"_meta": {"background": true}` in the list. The chat goes on meanwhile, with a Stop button beside what
  it is at, and the assistant is told how it ended. If the app is closed first, the work ends too. An argument named `title` names it.
- `mirror-nikki --check FOLDER [TOOL [ARGUMENTS]]` starts it and tries it, here with its real data.
