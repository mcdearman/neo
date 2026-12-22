# Plugins, scripting and config for Neo — draft

Status: draft for discussion. Written 2026-12-04 with Meadow as the
scripting language; moved to Idyll on 2026-12-21, when Meadow was retired.
Nothing here is built: Neo's settings are TOML today and no app runs
scripts yet. Names, file layouts and signatures are proposals to argue
with. The Idyll side of the API is sketched as a package that type-checks,
in `scripting/idyll` (§4.5).

It covers three things that share one design:

1. **Config**: what every Neo app reads from files. It should feel like a
   tiling window manager's config: lots of options, keys bound to anything,
   rules and hooks, and everything reloaded live.
2. **Scripting**: small programs that bind keys to logic, react to events
   and drive the apps. The same language and the same idea work in every
   app.
3. **NeoCode plugins**: packages that add commands, panels, language
   support and so on to the editor. A plugin is scripting with a manifest
   and more of the editor opened up to it.

---

## 1. The idea in one page

Every Neo app is already an Elm-style program: messages come in, `update`
changes the state, `view` draws it. That gives a natural seam. Each app
publishes three lists:

| List         | What it is                                                     | Example                                   |
| ------------ | -------------------------------------------------------------- | ----------------------------------------- |
| **Settings** | Typed values with defaults and a line of help                  | `editor.tab-size = 4`                     |
| **Commands** | Named things the app can do, maybe with arguments              | `code.open "src/main.rs"`, `recorder.save-replay` |
| **Events**   | Named things that happen, with what happened                   | `code.saved { path }`, `files.opened { path }`     |

Everything else is built from those three:

- **Config files** set settings, and bind keys and rules to commands.
- **Scripts** run commands, listen for events and read settings.
- **Plugins** add new settings, commands, events and UI to an app.
- **The `neo` command line** (IPC) runs commands and watches events in
  running apps from a terminal, as `swaymsg` and `hyprctl` do.
- **The Settings panel** of each app is generated from its settings list,
  so the panel, the docs and config checking can never disagree.

Config holds **data**: values, bindings and rules. A Settings UI can read
and write it, and a person can edit it by hand. Scripts and plugins hold
**logic**. Keeping the two apart is the main decision in this draft,
because Neo apps already write settings back to their files in place
(`neo_desktop::config`, comments kept). An app cannot safely write back
into a program.

---

## 2. The config language: suggestions

The aim is one language for every app's config, so learning one app's file
teaches all of them.

### Option A — TOML for data, Idyll for logic (recommended)

- **Data stays TOML**, as it is today: `neo.toml` and `apps/<app>.toml`.
  Every app already reads it through `neo_desktop::config::File`. That
  module edits in place (comments kept), refuses to write over a file with
  a mistake, and reloads on change. Nothing is migrated.
- **Logic is Idyll**: `init.idl` per app, plus shared scripts. Idyll is
  the language of Chris's projects now that Meadow is retired, and mira
  has Idyll bindings already. Its effects are typed rows and handled by
  handlers, which fit this well (§4). Glade, which runs Idyll programs, has
  a host API (`Vm.host`) that was written for Neo.
- Pros: nothing to migrate; TOML is well known and well supported; the
  Settings UI keeps working; scripts are typed and sandboxed by
  construction.
- Cons: TOML is wordy for nested things like key bindings and rules (the
  forms in §3 keep it flat). Two languages, though each has one job.

### Option B — KDL for data, Idyll for logic

[KDL](https://kdl.dev) is what niri and Zellij use. It reads much more
like a tiling window manager config:

```kdl
keys {
    bind "mod+enter" { spawn "neo-terminal"; }
    bind "mod+shift+q" { close; }
}
window-rule app="neo-calculator" { float true; }
```

- Pros: better for blocks of bindings and rules; the `kdl` crate (v6) also
  edits in place with formatting kept.
- Cons: every existing file and every app's settings code has to move;
  fewer people know it; and it only looks better, it is no more capable.

### Option C — Idyll is the whole config (like xmonad or AwesomeWM)

The config *is* a program: `neo.idl` returns a record of settings.

- Pros: one language; full logic everywhere.
- Cons: the Settings panels can no longer write the file. A config that
  fails to type-check leaves the app without settings. Starting an app
  means compiling first. Idyll is at 0.1.0-alpha, with breaking changes
  coming.

### Option D — a line-based language of Neo's own (like i3 or Hyprland)

`bind = mod, Return, exec, neo-terminal`, one statement per line.

- Pros: familiar to tiling window manager users; easy to write back a line
  at a time.
- Cons: a third language to design, parse, document and give editor
  support; it soon grows variables and conditions, and becomes a bad
  scripting language.

**Recommendation: A.** If wordy bindings in TOML turn out to annoy in
practice, B can come later: data and logic are already separate, so only
the data reader changes. Considered and left out: Lua, which Chris ruled
out for voxl; Rhai and Steel (Helix's plugin language), both fine to
embed, but neither is Idyll; and WASM, which is worth keeping for native
plugins later (§5.8).

---

## 3. One shape for every app's config

### 3.1 Files

```
<neo config>/
  neo.toml                 desktop-wide: appearance, windows, keys shared by all apps
  apps/<app>.toml          one app's settings, bindings and rules
  scripts/                 Idyll scripts any app can load
  init.idl                 desktop-wide script (NeoShell runs it)
  apps/<app>.idl           one app's script, run when the app starts
  plugins/<name>/          installed plugins (NeoCode first, any app later)
<project>/.neocode/
  settings.toml            per-project NeoCode settings (exists today)
  init.idl                 per-project script, run only if the user trusts the folder
```

### 3.2 Sections every app file has

The same table names mean the same thing in every app:

```toml
# apps/neo-code.toml

include = ["~/dotfiles/neo/code-keys.toml"]   # read first; this file wins

[vars]                       # names usable in bindings as $name
mod = "ctrl"                 # "cmd" on macOS by default
leader = "space"

[settings]                   # optional wrapper; bare tables work as today
editor.tab-size = 4
editor.keymap = "helix"

[keys]                       # key -> command, for the whole app
"$mod+s" = "code.save"
"$mod+shift+p" = "code.palette"
"$mod+`" = "code.terminal.toggle"

[keys.normal]                # key -> command, only in this mode (modal apps)
"$leader f" = "code.picker.files"
"$leader a" = ["code.panel.show", "agent"]     # command with arguments
"g d" = "code.goto.definition"
"$leader r" = "script:run-tests"               # a function in apps/neo-code.idl

[[rule]]                     # when ... then ...
when = { file = "*.md" }
set = { editor.wrap = true, editor.font-size = 15 }

[[rule]]
when = { project = "~/Repositories/idyll/**" }
set = { editor.tab-size = 2 }

[[hook]]                     # event -> command
on = "code.saved"
when = { file = "*.rs" }
run = ["code.format"]

[when.os.windows]            # conditional blocks, laid over everything above
keys."$mod+alt+t" = ["code.terminal.shell", "pwsh"]

[when.host."chris-mac"]
settings.editor.font-size = 13
```

Conventions:

- **Key notation** is one notation for every app: `mod+shift+k`, with
  sequences split by spaces (`space f`). `mod` means Cmd on macOS and Ctrl
  elsewhere unless `[vars]` says otherwise. Helix-style modes (`normal`,
  `select`, `insert`) are tables under `[keys]` for apps that have modes.
- **A binding's value** is a command name, or a list of name then
  arguments, or `script:<fn>` for a function in the app's script.
- **`[[rule]]`** changes settings while a condition holds: a file, project,
  window or monitor for the desktop, a kind of recording for NeoCap. It
  plays the part of window rules in a tiling window manager. The desktop's
  window rules (`neo_desktop::tiling`) become rules in this same form.
- **`[[hook]]`** runs commands on events.
- **`[when.*]`** blocks hold per-machine and per-OS overrides, so one
  dotfiles repo can serve all of Chris's machines.
- **Lists merge, tables override**, in this order: built-in defaults <
  `neo.toml` < `apps/<app>.toml` < project file < `[when.*]` blocks that
  match, each file read after what it includes, so that the file itself
  wins over its includes. (This is how #5 reads them; the project file is
  not read yet.)

### 3.3 Behaviour every app shares

These live once, in `neo_desktop`, so no app does them differently:

- **Live reload**: files are already watched about once a second; keep
  that, plus scripts.
- **Mistakes**: a file with a mistake is not applied, and the app keeps
  the last good settings (this exists already). New: the mistake appears
  as a notification with the file, line, column and what was expected.
  Unknown keys get a warning, not a refusal, so a newer config still works
  on an older app.
- **Settings schema**: each app declares its settings once: type, default,
  help, range or choices, and whether a change needs a restart. From that
  one list come the Settings panel rows, checking, `neo config docs <app>`
  and completion when the file is edited in NeoCode. NeoCode can act as a
  language server for its own config files.
- **Writing back**: the Settings UI only ever changes the value of a
  setting, in place, in the file it came from (the user's file, never an
  include it can't see). This is what `config::File` already does.

---

## 4. Scripting with Idyll

### 4.1 What a script can do

A script is Idyll code whose effects are answered by the app. Each app
offers the effects that make sense for it. The common one exists
everywhere (from `scripting/idyll/src/Neo.idl`):

```idyll
-- Everywhere
effect Neo where
  run : Command -> Result String Value   -- run any command by name, with arguments
  setting : String -> Maybe Value        -- read a setting, after rules
  notify : String -> ()                  -- a toast or notification
  next : () -> Event                     -- wait for the next event this script listens to
  listen : String -> ()                  -- say which events to wake up for

data Value = Flag Bool | Number Int | Text String | Many (List Value)
record Command = { name : String, args : List Value }
record Event = { name : String, fields : List (Pair String Value) }
```

Each app adds its own effects with richer types, for example NeoCode's
`Editor`, NeoCap's `Recorder` and Files' `Files`. Section 5 lists NeoCode's.

Because Idyll puts every effect in a function's type, a script's type says
what it touches. A script typed `() -> () ! Neo` cannot write files, and
one without `Div` in its row always finishes. That makes permissions
something the compiler checks rather than a promise (§5.5).

The names in Idyll's own `Eff` (`Console`, `Fs`, `Process`, `Random`,
`Time`, `Test`, `Abort`, `Log`, `Mut`, `Div`, `Thread`) are the runtime's,
so Neo's effects keep clear of them: what the Meadow draft called
`Process` is `Programs` here. Neo builds a script only if its
entry's row has none of `Fs`, `Process` or `Console`, which the runtime
would do itself (§4.2), so a script reaches files and programs only
through Neo's effects, which check its permissions.

### 4.2 How scripts are hosted

Idyll compiles to Cut, the IR it shares with Meadow's back end, and runs
on Meadow's runtimes: Glade (bytecode and a JIT) and Silo (native code).
Chris's plan is for both to become Idyll's own runtimes. That gives two
ways to host a script, and the first is the one this design wants:

**A. On Glade, as a hosted VM (wanted).** What Glade allows today decides
the shape:

- **One VM per script, on its own thread.** A hosted VM runs one entry to
  the end and calls the host (`Vm.host`, a closure given the effect, the
  operation and its argument) for every operation the script doesn't
  handle. A long-lived script is therefore a loop around `next ()`: the
  host thread blocks in `next` until an event arrives on a channel. The
  UI thread never waits on a script. Script requests reach the app as an
  ordinary `Msg`, and the answer goes back over the channel.
- **Fuel**: `vm.run(entry, fuel)` already bounds how long a script can run
  without returning to the host. A script that runs out is stopped and
  reported, and the app carries on.
- **Hot reload**: a changed script is compiled to a new image and run in a
  new VM; the old one is dropped. Scripts that want state across reloads
  ask for it through a `Store` effect.
- **Compiling**: in-process. Idyll's Rust compiler, `idyllic`, is a set
  of crates as well as a program, and its passes end in Cut; Meadow's
  tools already lower Cut text to a Glade image (what `meadow cut` runs).
  Joined into one crate (§4.6), Neo needs no `idyll` or `meadow` binary on
  the machine to run scripts.
- **Values** are copied across the boundary (the collector moves objects).
  Glade's host builds constructors and tuples (`Build::Ctor`,
  `Build::Tuple`). An Idyll record is a type with one constructor, so
  `Command` and `Event` should cross as constructors; to be checked once
  a script runs (§4.6).

What stops this today is in §4.6: Idyll refuses a program whose top level
still has an effect the runtime does not handle, so there is no way yet
to leave `Neo` to the host.

**B. As a native library (works today, not wanted for scripts).** mira
already loads Idyll plugins this way (`bindings/mira` in the idyll
repository): a package of `@export` functions, built with
`idyllic -o lib<name>.so`, which the app loads and calls through C, and
which calls back into the app through a table of functions passed to it
over `Std.Ffi`. It runs now, but it gives up what makes Idyll worth
having here: no fuel, so a script that loops hangs its thread; no
sandbox, so a script that crashes takes the app with it; and the host
calls are `Std.Ffi` calls with the `Process` effect, so a script's type
no longer says what it touches. It also needs `idyllic` and Silo's
toolchain on the machine to build a script. It is the fallback if A is
far off, and a fair choice later for native plugins that want speed.

### 4.3 Examples

A key bound to `script:runTests` in `apps/neo-code.idl`:

```idyll
use Neo (Neo, notify)
use Code (Buffer, Editor, Terminal, active, sendLine)
use Std.String (endsWith)

runTests : () -> () ! {Editor, Terminal, Neo}
runTests _ = case active () of
  Just f -> if endsWith ".rs" f.path
            then sendLine "cargo test"
            else notify "No tests for this kind of file."
  Nothing -> ()
```

A script that stays running: a "focus mode" for the desktop in `init.idl`.
Its row has `Div`, because it never finishes:

```idyll
use Neo (Neo, Value, Command, field, run, next, listen)
use Value.*

quiet : Bool -> Command
quiet on = Command { name = "settings.set", args = #[Text "notifications.quiet", Flag on] }

isCode : Maybe Value -> Bool
isCode app = case app of
  Just (Text name) -> name == "neo-code"
  _ -> False

focusMode : () -> () ! {Neo, Div}
focusMode _ =
  let _ = listen "desktop.window-focused" in loop ()
  where
    loop : () -> () ! {Neo, Div}
    loop u =
      let e = next ()
          _ = run (quiet (isCode (field "app" e)))
       in loop ()
```

### 4.4 The `neo` command line (IPC)

Each running app listens on a per-user local socket (a named pipe on
Windows, `\\.\pipe\neo-<app>-<user>`, with an access list for the user
only; a Unix socket in the runtime directory elsewhere). It speaks one
JSON object per line. The CLI is a thin wrapper:

```
neo run code.open src/main.rs        # run a command in the running NeoCode
neo run recorder.save-replay         # what the Ctrl+Alt+S key does, from a script
neo get code editor.tab-size         # a setting's current value, after rules
neo watch code saved                 # print events as they happen (like swaymsg -t subscribe)
neo list commands code               # what an app offers, with help
neo config check                     # check every config file without starting anything
neo config docs code                 # every setting, its type, default and help
```

This is what lets shell scripts, a status bar or another app drive Neo.
Idyll scripts get it for free, because `run` and `next` are the same
commands and events.

### 4.5 The `NeoScripts` package

`scripting/idyll` in this repository is the Idyll side of the API as far as
this draft goes: `Neo.idl` (the `Neo` effect and its types), `Code.idl`
(NeoCode's effects, §5.3, and the plugin view, §5.4) and `Scripts.idl`
(the examples above). `Main.idl` is a stand-in host made of handlers, so
the package type-checks with no Neo app around it:

```sh
idyllic scripting/idyll
```

Every type in this document's Idyll is checked there; when the two
disagree, the package is right. It is what would ship with the apps as
the prelude scripts `use`.

### 4.6 What Idyll needs first

Checked against Idyll's master on 2026-12-21:

1. **An effect left to the host.** The type checker refuses a program
   whose top level has an effect outside `Eff` ("unhandled effects"), and
   `main` must be `() -> () ! Eff`. A script entry typed
   `() -> () ! {Neo, Editor}` therefore can't be built to run. Idyll needs
   a way to say an effect is the embedder's, for example `@host effect
   Neo where ...`, kept by the lowering to Cut as an operation Glade
   passes to `Vm.host`, the way Meadow's hosted programs do (Glade's
   `tests/host.rs`).
2. **An embedding crate.** One Rust call from source text to a Glade image
   with a named entry: `idyllic`'s passes up to Cut, then Glade's lowering,
   with diagnostics returned rather than printed. Neo would depend on it
   and on Glade's `Vm`.
3. **Glade's home.** Glade is a crate in the Meadow repository, which is
   archived. Neo can only depend on it from wherever it lives once it is
   Idyll's runtime.
4. **A lowering bug met on the way.** In a package, a Std function brought
   in with `use` in any module but the root type-checks and then fails to
   lower: `idyllic` says "endsWith, a type, is used as a value: this is
   not lowered yet" (two files, `use Std.String (endsWith)` in the second,
   reproduce it). `scripting/idyll` type-checks but does not run for this
   reason.

None of these is worked around here. Steps 1 to 3 of §7 don't need any of
them.

---

## 5. NeoCode plugin API

### 5.1 What a plugin is

A folder with a manifest and code:

```
plugins/agent/
  plugin.toml
  src/Main.idl         # or an executable for a process plugin (§5.8)
  README.md
```

```toml
# plugin.toml
name = "agent"
version = "0.1.0"
description = "Talk to Claude about the open project."
api = "1"                         # the plugin API version it was written for
entry = "src/Main.idl"             # or: process = { command = "neo-agent", args = [] }

# When to start it. Nothing runs until one of these happens.
activate = ["command:agent.*", "panel:agent"]

# What it may do. The user is shown this list on install and when it grows.
[permissions]
files = "project"                 # none | project-read | project | any
process = ["claude"]              # programs it may start
network = false
clipboard = "write"

# What it adds, declared so NeoCode can show it before the plugin has run.
[[command]]
name = "agent.ask"
title = "Ask Claude"

[[command]]
name = "agent.new"
title = "New conversation"

[[panel]]
id = "agent"
title = "Agent"
place = "right"                   # left | right | bottom
icon = "sparkle"

[keys.normal]
"space a" = "agent.ask"

[settings]                        # its own settings, under [plugins.agent] in neo-code.toml
permission-mode = { type = "choice", choices = ["plan", "accept-edits"], default = "plan", help = "What Claude may do without asking." }
```

Everything a plugin adds is declared up front: commands, panels, keys,
settings, languages, themes, snippets. NeoCode can then list it in the
palette and Settings, and bind its keys, without starting it. A plugin's
key bindings are defaults; the user's `[keys]` always wins.

### 5.2 What a plugin can declare (contribution points)

| Declared in `plugin.toml` | NeoCode does with it                                       |
| ------------------------- | --------------------------------------------------------- |
| `[[command]]`             | lists it in the palette; can be bound to a key; runnable from `neo run` |
| `[[panel]]`               | a slot in the side pane or under the editor                |
| `[[status]]`              | an item in the status bar                                  |
| `[keys.*]`                | default bindings                                           |
| `[settings]`              | rows in the Settings panel, checked like built-in ones     |
| `[[language]]`            | file patterns, comment tokens, brackets, indentation       |
| `[[server]]`              | a language server to start for a language (as `lsp::servers` does now) |
| `[[debugger]]`            | a debug adapter (as `dap` does now)                        |
| `[[grammar]]` / `[[theme]]` / `[[syntax]]` | highlighting and colour schemes          |
| `[[snippet]]`             | snippet files                                              |

Many plugins need no code at all: a language with its server and grammar
is only a manifest. The built-in languages could be shipped that way, which
tests the format.

### 5.3 What a running plugin can do (effects)

An Idyll plugin uses these effects, beside `Neo` (§4.1) for commands and
events. A process plugin gets the same thing as JSON-RPC methods, with the
same names. They are `scripting/idyll/src/Code.idl`, where the records
they use (`Buffer`, `Range`, `Change`, `Spawn`, …) are declared:

```idyll
effect Editor where
  buffers : () -> List Buffer                         -- open buffers: id, path, language, dirty, lines, version
  active : () -> Maybe Buffer
  text : Int -> String
  slice : Int -> Range -> String
  selections : Int -> List Range                      -- several, Helix-style
  mode : () -> Mode                                   -- Normal | Select | Insert
  edit : Int -> Int -> List Change -> Result String ()   -- buffer, its version: refused if the version moved on
  select : Int -> List Range -> ()
  open : String -> Maybe Position -> Int
  save : Int -> Result String ()

effect Ui where
  show : String -> View -> ()                         -- replace a panel's contents (§5.4)
  status : String -> String -> ()
  toast : Level -> String -> ()
  pick : List Item -> Maybe String                    -- the fuzzy picker, with plugin items
  prompt : String -> Maybe String
  decorate : Int -> String -> List Decoration -> ()   -- inline hints, underlines, gutter signs, ghost text

effect Workspace where
  root : () -> String
  read : String -> Result String String               -- within the files permission
  write : String -> String -> Result String ()
  find : String -> List String
  watch : String -> ()                                -- file-changed events arrive through next

effect Lsp where
  request : String -> String -> String -> Result String String   -- language, method, JSON: ask the running server anything
  diagnostics : Int -> List Diagnostic

effect Programs where
  spawn : Spawn -> Result String Int                  -- only programs in permissions.process
  send : Int -> String -> ()
  kill : Int -> ()                                    -- output lines arrive through next

effect Terminal where
  sendLine : String -> ()
  openTerminal : Maybe String -> ()

effect Store where                                    -- per plugin, survives reloads
  get : String -> Maybe String
  put : String -> String -> ()
```

An effect's operations are names in the module that declares it, so two
effects there can't share one: `Ui.toast` and `Terminal.openTerminal` are
named so as not to meet `Neo.notify` and `Editor.open`. The Meadow draft's
`Code` effect (run, next, listen) is `Neo`'s, which NeoCode answers like
every app.

Events a plugin can listen for: `opened`, `closed`, `saved`, `changed`
(coalesced, at most every 100 ms), `selection`, `mode`, `focus`,
`file-changed` (on disk), `diagnostics`, `process-output`,
`process-exited`, `panel-input` (§5.4), `command` (one of its own
commands was run), and `settings-changed`.

### 5.4 Plugin UI

Plugins don't draw. They hand NeoCode a description of what to show, built
from a fixed set of Neo widgets, and NeoCode draws it in `view` like
anything else:

```idyll
data View
  = Column (List View) | Row (List View) | Scroll View
  | Text String | Markdown String
  | Code String String                  -- language, text
  | Transcript (List Said)              -- the chat widget Neo already has
  | Input String String Bool            -- id, placeholder, several lines
  | Button String String                -- id, label
  | Choices String (List Item)          -- id, items: a list (List is the type's name)
  | Tree String (List Node)             -- id, nodes
  | Divider | Spinner
```

Clicks and typing come back as `panel-input` events carrying the widget's
`id`. This keeps NeoCode's rule that `view` does no work: it draws the last
`View` a plugin sent, and never asks the plugin. A slow plugin makes its
own panel stale, not the editor slow. More widgets are added to the list as
plugins need them. Raw drawing may come much later, if ever.

### 5.5 Permissions and trust

- The manifest declares permissions. NeoCode shows them on install and
  asks again if an update adds any.
- For Idyll plugins, an effect the plugin has no permission for is one the
  host **does not answer**; better, NeoCode refuses to build a plugin whose
  entry's row names an effect its manifest doesn't allow, so the mismatch
  shows before it runs. The call fails with "agent may not start
  programs; see its permissions" and nothing else happens. For process
  plugins, the same check is made on each JSON-RPC method, and the process
  itself is no more sandboxed than any program. The install prompt says so.
- A project's `.neocode/init.idl` and `.neocode/plugins/` run only after
  the user says the folder is trusted, as VS Code does with workspace
  trust. A cloned repository can't run code just by being opened.

### 5.6 Lifecycle

- **Install**: put the folder in `plugins/`, or run
  `neo plugin add <git url | path>`. That clones the plugin, checks `api`,
  shows the permissions and builds it.
- **Start**: lazily, on an `activate` trigger. Starting is cheap: a new VM
  or a new process.
- **Reload**: when the plugin's files change (for plugin authors), or by
  the `code.plugin.reload <name>` command.
- **Failure**: a plugin that panics, runs out of fuel or exits is stopped.
  Its panels show what went wrong, a notification names it, and the editor
  carries on. After three failures in a minute it stays stopped until
  started by hand.
- **Disable / remove**: from a Plugins page in Settings, or by setting
  `enabled = false` under `[plugins.<name>]` in `neo-code.toml`.

### 5.7 Rules that keep NeoCode fast

These come straight from the lag fixed on 2026-11-29 (KB #1267):

1. The UI thread never waits on a plugin. Every plugin call is a message
   in and a message out.
2. `view` draws what plugins last sent and does no plugin work.
3. `changed` events are coalesced. A plugin that wants every keystroke
   doesn't get it.
4. Edits carry the buffer version they were computed against, and are
   refused if the buffer moved on, as LSP versioned edits are. A plugin
   can't clobber what the user typed while it was thinking.
5. Each plugin's time and failures can be seen in its Plugins row, so a
   slow one is easy to find.

### 5.8 Process plugins (any language)

A plugin can be a program instead of a script: `process = { command = ... }`.
NeoCode talks to it as it talks to a language server: JSON-RPC over stdin
and stdout, with methods named after the effects above (`editor/text`,
`ui/show`, …) and events sent as notifications.

- This is the way in for Rust, Haskell, Python or anything else. It is
  also the easy path for wrapping existing tools.
- The cost is a process per plugin and serialising every call, which is
  fine for panels and commands but poor for per-keystroke work.
- WASM components (as in Zed) could later provide a sandboxed, in-process
  native option with the same interface. That can wait until there is a
  plugin that needs it.

### 5.9 Versioning

`api = "1"` in the manifest. Within version 1, things are only added,
never changed or removed. NeoCode refuses a plugin that asks for a newer
API than it has, and says which NeoCode version it needs. The
`NeoScripts` package (`scripting/idyll`) carries the same version.

---

## 6. The agent panel as the first plugin

The Claude panel being added to NeoCode now is built into the app to start
with, but kept to its own module behind an `Agent` trait, so it can move
out. As a plugin it would be:

- **Manifest**: as in §5.1: commands `agent.ask` and `agent.new`, a right
  panel, `space a`, permission to start `claude`, a permission-mode
  setting.
- **Code**: a process plugin (§5.8) that wraps `claude -p --output-format
  stream-json`, or an Idyll plugin using `Programs.spawn`.
- **What it uses**: `Editor.active`, `selections` and `slice` (context
  for the question); `Workspace.root` (the folder Claude works in);
  `Ui.show` with `Transcript`, `Input` and `Button` (the panel);
  `Process` (claude itself); `file-changed` events, plus NeoCode's own
  reload of unmodified buffers (Claude's edits on disk).

The touch points the built-in version needed are the checklist for API
version 1: if the panel can't be written against the API above, the API is
missing something. The built-in panel lives in `apps/code/src/agent/`.
Only `host.rs` there touches NeoCode's internals; `panel.rs`, `claude.rs`
and `mod.rs` know nothing about it. What `host.rs` needed:

| The built-in panel uses                                   | In the API above                         | Gap? |
| --------------------------------------------------------- | ---------------------------------------- | ---- |
| a slot to the right of the editor, shown and hidden        | `[[panel]]` with `place = "right"`, `Ui.show` | no |
| a View-menu entry "Agent" with Ctrl/Cmd+L                  | `[[command]]` + `[keys]`                 | **yes**: commands need an optional `menu = "View"` so they can appear in menus, not only the palette (NeoCode has no palette yet) |
| the prompt taking the keyboard when the panel opens       | —                                        | **yes**: `Ui.focus : (PanelId, String) -> ()` and `Editor.focus : () -> ()` |
| root folder, project name                                  | `Workspace.root`                         | add `Workspace.name` |
| active file: path, caret line, line count, selection, selected text, dirty, language | `Editor.active`, `selections`, `slice` | `BufferInfo` must carry `dirty`, `language`, line count |
| every open file's path                                     | `Editor.buffers`                         | no |
| open a file at a line                                      | `Editor.open path (Just pos)`            | no |
| save its own setting (`agent.permissionMode`)              | plugin `[settings]`                      | **yes**: plugins need `Settings.set` for their own settings, written in place like the Settings panel does |
| messages from a worker thread (claude's output)            | `Programs.spawn` + `process-output` events | no |
| run the process with NeoCode's search folders as PATH, and without the `CLAUDE*` variables | `Spawn`              | `Spawn` has `env` and `unset` now; it still needs a `path-from-servers` option, or `Lsp.searchPath` |
| reload open files Claude changed on disk, keeping the caret; warn on unsaved ones; tell the language server and git | — | **yes, the biggest gap**: NeoCode should do this itself for every file changed outside it (it did not before the panel), and send a `file-changed` event with `{ path, reloaded : Bool }`. Then the panel doesn't need it |
| a toast                                                    | `Ui.notify`                              | no |

So API 1 needs five additions: menu placement for commands, focus,
writing a plugin's own settings, NeoCode's search path for `Spawn`, and
NeoCode reloading files changed on disk as a built-in feature with an
event. That last one should be moved out of the panel into NeoCode before
the panel becomes a plugin.

---

## 7. Order of work

Each step is useful by itself:

1. **Commands and events in every app.** Give each app a named command
   list and event list over its existing `Msg`s. Key bindings in config
   point at command names. (No scripting yet; this is the base for
   everything.)
2. **Shared config shape.** Add `[keys]`, `[[rule]]`, `[[hook]]`,
   `[when.*]`, `include` and `[vars]` to `neo_desktop::config`, plus
   settings schemas that generate the Settings panels and the
   `neo config` checks and docs.
3. **The `neo` CLI and per-app sockets.**
4. **Idyll scripts**: `apps/<app>.idl` and `script:` bindings, with the
   `Neo` effect, a VM per script on its own thread, compiled in-process.
   Waits on what §4.6 lists from Idyll.
5. **NeoCode plugins, API 1**: manifest, contribution points, process
   plugins first (no Idyll dependency), then Idyll plugins. The agent
   panel moves out as the proof.
6. **Plugins for other apps**, the same way, where wanted.

---

## 8. Questions for Chris

1. **Config language**: A (TOML data + Idyll logic) as recommended, or B
   (KDL), C (all Idyll) or D (a line language of our own)?
2. **Hosting**: wait for Idyll to leave an effect to its host and for an
   embedding crate (§4.6), so scripts run on Glade with fuel and effects
   as permissions? Or start with native libraries as mira does (§4.2 B),
   and move over later?
3. **Process plugins first?** They don't depend on Idyll's timeline and
   cover the agent panel. Idyll plugins would follow.
4. **Plugin UI**: is a fixed widget set (§5.4) enough to start with, or is
   there a plugin you have in mind that must draw for itself?
5. **Scope of IPC**: should the `neo` CLI be able to change settings in
   running apps (writing the files), or only run commands and watch
   events?
6. **Where config lives**: keep Neo's current settings folder, or also
   honour `~/.config/neo` on every OS, so dotfiles work the same on
   Windows and macOS?
