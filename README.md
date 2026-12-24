# Neo

A cross-platform GUI toolkit in Rust, a suite of desktop apps built with it, and the foundation for the Neo Linux desktop.

Every widget paints through a theme: a flat design with hairline borders and higher contrast, in light and dark schemes (dark uses Monokai Pro colours on #181818), with four accents: royal blue (default), teal, coral and amber. Users can adjust corner radius, text size and motion. **Glass** windows are translucent, and the compositor blurs what is behind them.

## The apps

| App | Package | What it does |
|---|---|---|
| Files | `neo-files` | Browse folders with places, breadcrumbs, back and forward, search, sortable columns and hidden files. Three views: list, compact list, and a grid with picture thumbnails. Double-click or Enter opens with the default app. New folder, rename and Move to Trash (freedesktop.org Trash on Linux), also from a right-click menu. Shift and Command/Ctrl clicks select several entries. Drag entries onto a folder to move them, drop files from other apps to copy them in, and on macOS drag entries out to other apps. Pictures open in Photos and videos in Videos. Folders show how much they hold, added up in the background, and sort by it. The right-click menu also opens a file or folder in NeoCode, shows what is using a folder's space in NeoDisk, copies its path, duplicates it, and shows its Properties: kind, exact size and room on disk, what a folder contains, a picture's dimensions, when it was created, changed and last opened, and who owns it and may do what. Folders can be bookmarked in the sidebar from their right-click menu or by dropping them on the Bookmarks heading. In the grid, videos show a frame of themselves as pictures show a small copy: made by the system's own thumbnailer on macOS for the kinds it reads and by `ffmpeg` for the rest, and kept so each is made once. Each folder is shown the way it was last set, list, compact or grid, and a folder with no view of its own follows the one it is in; that is kept between runs. |
| NeoTerm | `neo-terminal` | A GPU-drawn terminal using `alacritty_terminal` for emulation and the pty: 256 and true colour, bold, underline, inverse, wide characters, scrollback, mouse selection, copy and paste, bracketed paste and window titles. |
| Settings | `neo-settings` | **Appearance**: colour scheme, accent (one of four, or any colour of your own: dragged out of a plane of shades, typed as a hex code, or picked off the screen with an eyedropper, and shifted just far enough to be read in each scheme), corner radius and glass, applied to every open Neo app at once, and the desktop picture, chosen from those beside the one now set, those the system comes with, or any file. **Windows**: whether windows float where you put them or are tiled to share the screen, and for tiling the layout (a main window and a stack, columns, a grid, or one at a time) with a picture of it, the main window's share and how many main windows there are, where a new window goes, the gap between windows and the margin at the screen's edge, apps that always float, and the keys that work it. **Trackpad** (where there is one) and **Mouse**: reverse scrolling for each on its own, the trackpad following the fingers and the wheel not, to begin with. **Sound**: which device sound plays through and which it is heard through, each picked from a list, with the system's output volume, mute and input volume. **Network**: Wi-Fi on and off, and each connection's address, router, name servers and hardware address. **Bluetooth**: on and off, and the devices this computer knows, with what they are and their battery where they say. **Notifications**: how long they stay, and one to try. **Startup**: which of Neo's background apps (Launcher, NeoShell, NeoCap, Apollo) start at login; one turned off stays off. **Shortcuts**: the keys that work from anywhere, for reference. **Accessibility**: text size and reduced motion. **About** this computer. |
| System Monitor | `neo-monitor` | Processes with filter, sort, thread counts and End process (with confirmation); each one's CPU is of one core, as Activity Monitor and `top` give it, so a process busy on two cores reads 200%. Open a process to see its memory, its swap and a live table of its threads with each one's CPU use. Per-core CPU, memory, swap and network history; disk usage. A Network page shows what is coming and going and how much in all, each interface with its addresses and its own rates, and, on macOS, which programs are sending and receiving. A Sensors page shows temperatures for the CPU, GPU, memory and storage where the hardware reports them, with fan speeds. An Energy column shows the power each process has drawn since the last sample: on macOS from the kernel's own count for each process (your own processes; the system's need permission), on Linux an estimate that shares the processor's measured power by processor time, where the system lets it be read. Memory pressure, coloured green, yellow or red as Activity Monitor has it, is in the sidebar and graphed on the Resources page: from the kernel's own figures on macOS, and from pressure stall information on Linux. On macOS a process's memory is its physical footprint, the figure Activity Monitor shows, which counts compressed and swapped-out memory as well as what is in RAM. **Ask Apollo** finds out about the selected process and puts it to Neo's assistant: where its program is and whose it is (macOS, an app, Homebrew, your own), who signed it, what started it and whether it would be started again, the files it has open, and, watched for a second, which libraries its processor time went to and what that work is. Apollo answers from those facts and shows them under its answer. Shift with the arrow keys selects several, which are described and asked about together. |
| NeoCal | `neo-calculator` | Type expressions with precedence, brackets, powers, `%`, `!`, functions, `π`, `e` and `ans`; the result previews as you type, and a history panel recalls past results. Basic and scientific keypads. |
| Photos | `neo-photos` | Views pictures: scroll or pinch to zoom, drag to pan, rotate, and step through the folder. PNG, JPEG, GIF, WebP, BMP, TIFF and ICO everywhere, playing animated GIFs and WebPs; on macOS also HEIC and anything else the system reads. |
| Videos | `neo-videos` | Plays video with play/pause, seeking and volume. Plays any kind of video: on macOS the system's player (AVFoundation) plays what it reads, and `ffmpeg` with `ffplay` plays the rest (`.mkv`, `.webm`, `.avi` and so on), taking over too if the system gives up on a file. On Linux and Windows it is always `ffmpeg` and `ffplay`. |
| Launcher | `neo-launcher` | A search box that opens apps. ⌘' (Ctrl+' on Windows) brings it up from anywhere. The search is fuzzy and always shows the closest matches, and apps opened often rank higher. On Linux, bind `neo-launcher` to a key in the window manager. Before anything is typed, the apps opened most and most lately come first: each opening adds to an app's weight and the weight halves every week, so yesterday's app stands above one used often a month ago, and the same weight settles a search between two names that fit alike. |
| NeoCap | `neo-recorder` | Records the full screen, one window, or an area you frame by dragging and resizing a see-through outline. While recording, a small bar shows the time with Pause and Stop, and is left out of the recording where the system allows. Options for the microphone and for saving a GIF. ⌘⇧S (Ctrl+Shift+S) takes a screenshot of the same three kinds. It keeps an icon in the menu bar or system tray, and the installed app starts at login (a setting, on by default) so the shortcut is always ready. ⌘⇧R (Ctrl+Shift+R elsewhere) brings up the window from anywhere, set to record the full screen, and stops a recording. Uses the system's `screencapture` on macOS, `wf-recorder` or `ffmpeg` on Linux and `ffmpeg` on Windows. The screenshot shortcut (⌘⇧S, or Ctrl+Shift+S) goes straight to the mouse: the screen dims, and the area you drag out is left clear so it stands out; let go to take it. Escape backs out. (On macOS and on Wayland; on X11 the selection is the system tool's own.) Pressing S while it is up opens NeoCap's window instead, for a window or the whole screen. After a screenshot the screen flashes and NeoShell shows a notification with the picture and a link to it in Files; without NeoShell, NeoCap's own window says so. The screenshot shortcut takes the screen as it stands at that moment and shows that still in the screen's place while an area is dragged out, so what moves meanwhile is neither seen nor taken; the picture is cut from the still. From a script, `neo-recorder --screenshot --out FILE` (or `--hidden`) takes the picture, prints where it went and ends; `--pid N`, `--window-id N`, `--app NAME` or `--window TEXT` chooses a window, which is taken whole even with others over it, and `--list-windows` prints the windows there are. |
| NeoShell | `neo-shell` | Runs in the background and shows notifications from other Neo apps: cards at the top right that slide in, stay for a time you choose in Settings, and go. Clicking a notification about a file opens it, a picture in Photos and a video in Videos; its Show in Files link opens the folder with the file selected and in view. The clock on a card puts it aside to be shown again in ten minutes, an hour, or tomorrow, marked with a bell when it comes back; reminders are kept across restarts, and `neo-shell --reminders` lists them. `neo-shell --notify "Title" "Body" [--image file] [--reveal file] [--open file]` sends one from a script. On a Neo session on Linux this is where the rest of the shell will go. With **Tiling** turned on in Settings it is also a dynamic tiling window manager: it lays every app's windows out to share each screen and lays them out again as windows open, close or change screen. Control+Option with J/K moves between windows, Return makes one the main window, H/L change the main window's share, comma/period the number of main windows, Space the layout, F floats a window and R lays everything out again; dragging a window onto another swaps them. Where each window was before it was tiled is kept, and turning tiling off puts them back. On macOS this needs NeoShell allowed to control the computer, which is asked for from the Accessibility page of Settings (the switch itself is macOS's, under Privacy & Security, Accessibility); on Linux the desktop's own window manager places windows. On macOS, which scrolls the trackpad and the mouse the same way, it also turns round the scrolling of whichever Settings says is to differ, in every app, with the same leave. |
| NeoDisk | `neo-disk` | How full each disk is, and what is using the space: pick a disk or a folder and it is measured, then shown as a list, largest first, beside a treemap in which each block's area is its size. Click either to go into a folder. Hard links are counted once, other disks mounted inside the one being measured are left out, and things too small to matter are gathered into one row. Folders are read in parallel, and on macOS a whole folder's names and sizes come back in one call, so a home folder of two million files takes about ten seconds. The result is kept as an index, in memory and in the user's cache folder, so opening a disk measured before shows it at once and then brings it up to date by reading only the folders that changed: on macOS from the system's own record of changes, elsewhere by checking each folder's time, which misses a file that only grew where it was. Measure from Scratch (⇧⌘R) reads everything again. `neo-disk --measure <folder>` times a scan without opening a window. A second tab, Drives, lists the startup disk and whatever is plugged in, to mount, unmount, eject or format. Formatting is for external drives only, and asks for the drive's name to be typed first. It uses `diskutil` on macOS, and `lsblk`, `udisksctl` and `mkfs` (through `pkexec`) on Linux; on Windows the Drives tab is not available yet. |
| Apollo | `neo-apollo` | Neo's assistant, running on this computer. It reads the folders it is given (Pictures, Movies and Documents to begin with) and remembers what each thing is about: a picture is described by a local vision model, a video is looked at in a few places along its length, a document is read in passages. What is said in a video, and in an audio file (a voice memo, a podcast, a song), is listened to and written down by Whisper running here (`whisper-cli`, with a model of about 570 MB fetched once), so both are found by what was said in them. The first twenty minutes of sound are listened to when a file is read, with the silences taken out, and the rest of a long one behind, a stretch at a time, by runners that take up where they stopped. The model that listens is chosen in Sources from Whisper's sizes, Base to Large v3 Turbo: the larger are surer of names and of speech over noise, and slower. Memories go into an encrypted database (SQLite with SQLCipher, searched by meaning with sqlite-vec) whose key is in the system keychain. **Ask** answers questions from what it remembers and names the files; say "remember that …" to have it keep a note. **Memory** asks for your login (Touch ID or password) and then searches the database by meaning, by kind, and through a word cloud: click a word and it becomes a graph, the word joined by edges to the words that share memories with it, and clicking one of those grows the graph, with Back and Forward to step through the words picked. Choosing a kind (Photos, Videos, Documents…) narrows the cloud, the graph and the list to that kind, and photos and videos in the list show a small picture of themselves, made when they are listed and kept only in memory. A search or a question finds its files through the index, by meaning and by the words asked for, so the model that answers only has to word the reply: it is a small one (under a gigabyte, back in a second or two), and between questions Apollo holds only the embedding model, about a third of a gigabyte. The larger model that can see is in memory only while folders are being read. Answers show the files they drew on as small pictures that open Files at the file, not as names. A question about a kind of thing or a stretch of time ("what videos do I have from this month?") is answered from a list of just those. Every file is listed by its name, place and date as soon as it is found, which takes moments, and documents are read in full; a photo or a video is looked at, which takes the model some seconds, when a question or a search turns it up, and is remembered from then on. Looking at everything up front instead is a switch in Sources. The status in the corner of the window opens **Activity**, which says what is being read, why it takes the time it does and about how long is left, how much has been listed and looked at, and the files gone through lately. While Apollo is open the system tells it which files change, so a new screenshot or an edited note is read within moments and nothing else is looked through; a full look through the folders happens when it starts and hourly after, and only compares each file's size and date. **Sources** chooses the folders and shows how the reading is going, and chooses the models: one to answer, one that can see to describe pictures, and one to make embeddings, each picked from a menu of the models that are here and can do that job, or given by name (a Qwen model, say), which is downloaded. Any of the three can instead be run on another computer of yours that runs Ollama, named by its address in Sources, for models too large for this one: its models join the menus under its name, and what a model there is asked is sent to that machine while the memory stays here. A memory keeps to the embedding model it was made with, so changing that one offers to start the memory afresh. The memory itself is a file on disk; what takes memory is the model while it runs, so it is unloaded as soon as a reading ends or Apollo closes, reading holds off while the computer is short of memory, and reading by itself can be turned off. `neo-apollo --index` reads the folders without a window. While it is open Apollo also keeps watch and warns through NeoShell: when memory or the disk is running out, naming what is using it; and when something stands open, such as an unencrypted disk, a firewall that is off, a model server the whole network can reach, questions sent unprotected to another computer, or a key or token lying in a file it reads (which it leaves out of its memory). It looks and tells, and changes nothing; the warnings are also listed in Activity, and can be turned off in Sources. Apollo stays ready in the background: closing its window only puts it out of sight, it starts at login the same way, and the small model that answers is kept in memory (about a gigabyte), so the search bar is answered at once; It keeps out of the Dock and has an icon in the menu bar (or system tray) instead, whose menu opens the window, says what Apollo is doing, reads the folders, locks the memory and quits it; a switch in Sources turns staying ready off. Unlocked once, the memory stays unlocked while questions keep coming and locks again when it has gone unused for a time you choose (15 minutes to begin with); a question asked while it is locked brings up the login check first. ⌘⇧A (Ctrl+Shift+A) brings up a bar for asking Apollo from anywhere, kept by the Launcher: type a question and Apollo's window opens with it asked. `neo-apollo --ask "…"` does the same from a script. **Agents** shares a piece of work out between agents as a workflow, drawn as a graph: a Question comes in, each node does its part and passes on what it made, and an Answer comes out. A node is an Agent with instructions of its own, Workers (the model splits what reaches it into pieces and sets a worker to each), or a look in Apollo's Memory; any node that thinks can be given a model of its own, so a small model can sort and a larger one write. Nodes are dragged about and joined by dragging from one's edge to another; a run shows each node's work as it is done. Workflows are kept as TOML in `apollo/workflows` in the settings folder. |
| NeoCode | `neo-code` | A code editor with a file tree, tabs, syntax highlighting and optional Vim or Helix keys. Opens a folder from the Explorer, with Cmd/Ctrl+O, by dropping it on the window, or as a command-line argument. Where a language server is found for a file, resting the mouse on a word shows what the server says about it, with any problem reported there first; Cmd/Ctrl+I does the same at the caret, and code in the answer is coloured. Cmd/Ctrl-click a word to go to where it is defined, in this folder, another package or the language's own library; the file opens in a tab with the same server looking after it, and Go ▸ Back (Cmd/Ctrl+[) returns to where the jump was made. What a server offers to do to a function shows as buttons above it, as in VS Code: Run and Test run the command (`cargo test …` for Rust, `meadow test … --exact` for Meadow) and show what it prints in a panel under the editor, with Stop and Run Again. Debug starts a debugger: Meadow's own (`meadow dap`), asking first for a function's arguments, or `lldb-dap` for Rust, after building with cargo. Click the margin or press F9 for a breakpoint; F5 continues, F10 steps over, F11 into and Shift+F11 out, Shift+F5 stops. While the program is stopped its line is marked, and a panel under the editor shows the call stack, the variables (open one to see inside it) and what the program has printed. A strip down the left edge switches the side pane between pages: the Explorer, and Source Control, which shows the branch and what has changed since the last commit, stages and unstages files, commits with a message, and pulls and pushes. The button before the tabs, or Cmd/Ctrl+B, puts the side pane away. Ctrl+Tab brings up a terminal under the editor, in the folder that is open, and Ctrl+Tab again puts it away with the shell still running. NeoCode comes back to the folder it had open, with the same files in the same tabs and the caret where it was in each; File lists the folders opened lately. Settings are `apps/neo-code.toml` in Neo's settings folder (File ▸ Open Settings; saving it, here or in any editor, applies it), with VS Code's names where there is one, each under its table (`tabSize` under `[editor]`): `editor.keymap`, `editor.fontSize`, `editor.tabSize`, `editor.hover.enabled`, `editor.hover.delay`, `editor.codeLens`, `workbench.colorTheme`, `window.restoreWorkspace`, and `editor.colorScheme` (`meadow`, the default, or `monokai`). Meadow colours code as the Meadow REPL does, with a colour for each kind of name: keywords, types, constructors, modules, functions, other names, numbers and strings, mostly in the shades Neo's terminal gives the REPL's own, with types in peach and module paths in orchid. A project's own `.neocode/settings.toml` wins for that project. |

```sh
cargo run -p neo-files [folder]
cargo run -p neo-terminal [folder]
cargo run -p neo-settings
cargo run -p neo-monitor
cargo run -p neo-disk [folder]
cargo run -p neo-calculator
cargo run -p neo-photos [picture or folder]
cargo run -p neo-videos [video]
cargo run -p neo-recorder [--mode area --record --for 10 --gif]
cargo run -p neo-code [folder]              # Cmd/Ctrl+S saves
cargo run -p neo-files -- --snapshot target/snapshots   # every app renders PNGs this way
cargo run -p neo --example gallery          # the widget gallery
cargo test --workspace
```

Every setting is in a TOML file in `~/.config/neo` (`%APPDATA%\Neo` on Windows; `$XDG_CONFIG_HOME` and `$NEO_CONFIG_DIR` override it), so whatever can be changed in an app can be changed in a file, and the other way about. `neo.toml` has what applies to the whole desktop, and `apps/<app>.toml` what is one app's own (`apps/neo-code.toml`, `apps/neo-apollo.toml`). Apps look for a change about once a second and take it up; what an app changes it changes in place, leaving comments, order and anything it does not know as they were. A file with a mistake in it is not read or written over until it is put right, and things stay as they were meanwhile. Settings ▸ About opens `neo.toml`.

```toml
[appearance]
scheme = "auto"            # auto, light, dark
accent = "royal"           # royal, teal, coral, amber, or a colour: "#e0569b"
radius = 14
text-scale = 1
reduce-motion = false

[appearance.glass]
enabled = true
opacity = 0.8
blur = 24

[notifications]
seconds = 5

[windows]
mode = "tiling"            # floating, tiling
layout = "master-stack"    # master-stack, columns, grid, monocle
main-share = 0.55
main-windows = 1
gap = 8
margin = 8
new-window = "stack"       # stack, main
float = ["System Settings"]

[trackpad]
reverse-scrolling = true   # what is on screen follows the fingers

[mouse]
reverse-scrolling = false

[startup]                  # false keeps a background app from starting at login
shell = true
launcher = true
```

Settings kept in the older `.conf` files, and NeoCode's `settings.json`, are brought over the first time they are read; the old files are left where they are.

### Keys, rules, hooks and the `neo` command line

Every app has commands, each named for what it does (`code.open`, `files.go`, `recorder.screenshot`, `shell.tiling.focus-next`), and says what happens in it as events (`code.saved`, `files.trashed`, `recorder.recording-saved`). Beside its settings, any of the files above can bind keys to commands, set settings while a condition holds, and run a command when an event happens:

```toml
include = ["~/dotfiles/neo/keys.toml"]   # read first; this file wins

[vars]
leader = "space"           # used as $leader; mod is Cmd on macOS and Ctrl elsewhere unless set here

[keys]                     # keys to a command, or to a list of the command and its arguments
"mod+shift+o" = ["code.open", "~/notes/today.md"]
"mod+k" = "none"           # frees a key a file before bound

[keys.normal]              # only in that mode, in an app with modes (NeoCode's Vim and Helix keys)
"$leader g" = "code.git.refresh"

[[rule]]                   # settings that hold while every condition does
when = { path = "*.md" }
set = { editor.wrap = true }

[[hook]]                   # a command run when an event happens and its conditions hold
on = "code.saved"
when = { path = "*.rs" }
run = "code.format"

[when.os.windows]          # laid over everything else, on that system or that computer only
keys."mod+alt+t" = "code.terminal.toggle"

[when.host."chris-mac"]
editor.fontSize = 13
```

`neo.toml` is read first, then the app's own file, each after what it includes; the `[when.*]` blocks that hold are laid over the lot. A key bound twice does what the later file says, and every file's rules and hooks count. A key in a file comes before the app's own keys, but only for keys no part of the window has taken already, so the editor's and the terminal's own typing comes first. A mistake is named, with its file, and the rest is read. For now, rules and the settings in `[when.*]` blocks are worked out and answered by `neo get`, but the apps themselves don't take them up yet: each still reads its own settings as before.

`neo` drives the apps that are running, from a terminal or a script (`cargo install --path apps/cli` puts it on the path). Each app listens on a socket only its user can reach.

```sh
neo run code.open src/main.rs 12     # run a command in the running app
neo watch code saved                 # its events as they happen, a JSON object a line
neo list commands code               # what an app offers (also events, keys, problems)
neo list apps                        # the apps running now
neo get code editor.wrap --path README.md   # a setting as it stands, after per-machine blocks and rules
neo config check                     # read every settings file and say what is wrong in them
```

Scripts, which would call commands and wait for events in a language rather than a file, are to be written in Idyll; see `docs/design/plugins-and-config.md`.

### Install

```sh
cargo xtask install     # get what Neo depends on, build the apps and add them to this computer's app launcher
cargo xtask uninstall   # remove them
cargo xtask deps        # say what Neo depends on and whether it is here; --install gets it
```

Neo depends on a few programs it does not build. **`ffmpeg`** reads every kind of video: Files makes thumbnails with it for videos the system cannot read (`.mkv`, `.webm` and the like), Apollo looks at videos with it, and on Linux and Windows Videos plays with it and NeoCap records with it. **`ollama`** runs Apollo's model on this computer (the model itself, about 3.6 GB, is downloaded from inside Apollo the first time), **`pdftotext`** (from poppler) lets Apollo read PDFs, and **`whisper-cli`** (whisper.cpp) lets it listen to what is said in videos and recordings. `cargo xtask install` looks for them and installs what is missing with the system's package manager: Homebrew on macOS, `apt`, `dnf`, `pacman`, `zypper` or `apk` on Linux (which asks for the administrator's password), `winget` on Windows. `--no-deps` only reports. On Linux, Ollama comes from its own installer at ollama.com rather than a package. A package of Neo should list `ffmpeg` and poppler's tools as dependencies.

| | Where they go | Where they appear |
|---|---|---|
| macOS | `~/Applications/Files.app` and so on | Launchpad, Spotlight, the Dock and Finder |
| Linux | `~/.local/bin`, with `.desktop` entries and icons under `~/.local/share` (set `PREFIX` to change) | The app menu of GNOME, KDE Plasma or any freedesktop.org desktop |
| Windows | `%LOCALAPPDATA%\Programs\Neo` | The Start menu's Neo folder |

The apps have the same names everywhere. The ones named for what they do (Files, Photos, Settings) can sit beside a system app of the same name; their IDs (`org.neo.Photos` and so on) keep them apart, and Neo apps open each other by path, never by name. Installing clears away copies under the earlier "Neo …" names. `cargo xtask icons` redraws the app icons in `dist/icons` with `armature-render`.

## Writing an app

Neo uses the Elm architecture. State lives in your type, `update` applies messages, and `view` describes the interface.

```rust
use neo::prelude::*;

#[derive(Default)]
struct Counter { n: i32 }

#[derive(Clone)]
enum Msg { Inc, Dec }

impl App for Counter {
    type Message = Msg;
    fn update(&mut self, m: Msg) {
        match m { Msg::Inc => self.n += 1, Msg::Dec => self.n -= 1 }
    }
    fn view(&self) -> Element<Msg> {
        row().spacing(12.0)
            .push(button("−").on_press(Msg::Dec))
            .push(text(self.n.to_string()).role(TextRole::Heading))
            .push(button("+").on_press(Msg::Inc))
            .into()
    }
}

fn main() -> Result<(), neo::Error> { neo::run(Counter::default()) }
```

On Android the app is a library the system loads into an activity, begun at `android_main`, and run in that activity with `neo::run_in`:

```rust
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(activity: neo::AndroidApp) {
    neo::run_in(activity, Counter::default()).unwrap();
    std::process::exit(0); // one event loop to a process
}
```

There the window is the screen, with no title bar, and the view is kept clear of the status bar and the soft keyboard, which comes up while a text field has focus. A finger is the pointer: a tap is a click, a drag scrolls a `scrollable` (and the list flies on when it is flicked), and two fingers pinch. For a phone's narrow screen, `drawer(view, sheet, open, on_close)` puts a sidebar in a side sheet that slides in from the left over a scrim and closes on a tap on the scrim, Escape, or a swipe back toward the edge. The headless harness plays fingers too (`tap`, `swipe`), so this is tested on a desktop. See Armature's README for what Android is like underneath. The apps above are desktop apps and are not built for Android.

## The Meadow colours in VS Code

`dist/vscode/neo-meadow` is a VS Code extension with the same colour scheme, as **Neo Meadow Dark** and **Neo Meadow Light**. `dist/vscode/package.sh` packs it as a `.vsix` under `target/`, to install with `code --install-extension`. Its colours are a copy of the ones in `crates/neo/src/widgets/highlight.rs` and `neo-theme`, to be brought up to date by hand if those change.

## Crates

Neo is built on [Armature](https://github.com/mcdearman/armature), a GUI framework with no look of its own, which supplies the windows, input, layout, renderer and test harness. Cargo fetches it at the revision `Cargo.toml` names, so nothing needs cloning. To work on both at once, clone Armature next to this repository and copy `.cargo/local.toml.example` to `.cargo/local.toml`, which builds against that checkout instead; a change to Armature that Neo is to use is pushed there and the revision here moved on to it../armature`); the workspace finds it there.

An app that draws a picture of its own, a game say, can share the window's graphics device: `App::graphics` hands it the device and queue (made with whatever `App::wanted_features` and `App::wanted_limits` asked for), `App::step` is called before each frame so it can draw its own first, `Image::from_texture` shows a texture it draws into, and the `viewport` widget puts that picture among Neo's widgets, reports its size and scale, and passes on the pointer and keys while it has the keyboard, holding the pointer for looking around if asked.

`dock` arranges panels in a window: side by side, one above another, or behind one another as tabs. The arrangement is a `Dock` value the app keeps; the widget shows it and hands back what it would be after a tab is chosen, a bar between groups is dragged, or a tab is dragged onto another group or to one side of it. `Dock::encode` writes it as a line of text (`row(0.25, tabs(*scene, assets), column(0.7, tabs(*view), tabs(*console, log)))`) to keep in a settings file, and `Dock::parse` reads it back. Drawn `TabStyle::Flat` (`dock(..).tabs(TabStyle::Flat)`), tabs are plain rectangles parted by lines, the one in front marked along its top and open to its panel, and groups meet at a hairline with no room between; the default keeps each group a card with its tabs as pills.

`tree` shows things inside things, from `TreeNode`s that carry an ID of the app's own: rows open and close, one is selected with the pointer or the arrow keys, a name is edited where it stands (a double click, Enter or F2), and a row is dragged into another or between two. Which rows are open, which is selected and what is being typed are the app's to keep; the widget says what was done. A tree made `draggable` carries a row's ID out of it, and `drop_area` is somewhere to let go of what is carried: it takes values of the kind it is for, shows it would while one is over it, and says what was dropped and where.

For the properties of things: `number_field` is a number dragged like a slider with no ends, nudged with the arrow keys or typed over, kept to a step and a range, and saying when a drag begins and ends; `vector_field` is one to each part of a vector, named and coloured as axes; `reference_field` stands for something else, an entity or a file, and is clicked to choose another. The plane of shades, the strip of hues and the hex codes that Settings picks a colour with (`Plane`, `shades`, `hues`, `Hsv`, `hex`, `parse_hex`) are in the toolkit for any app, and `color_field` is the whole of it in one: a swatch and its code that opens where it stands into the plane and the strip, picked from by dragging or given as a code.

For a conversation: `transcript` shows what has been said (`Said`, by `Speaker::You`, `Them` or a `Note`), scrolling and kept at its end as more arrives; `prompt` is a few lines of prose to write the next thing in, wrapped to its width and growing with what is written, where Enter sends it and Shift with Enter starts a new line. `conversation` is the same for something that works as it answers: among what is said are the tools it uses, each a row that opens to show what it was given and what came back (text, or a picture), and what it asks leave for, with a button to each answer. Both stay at their end as more arrives, and stay where they are put when scrolled back to read. What whoever answers says is read as Markdown: `markdown` shows headings, lists, bold and italic, inline code, fenced code in its language's colours, quotes and rules, and tells the app the address of a link that is clicked; what is still arriving, with a fence or a pair of stars not yet closed, is shown as far as it goes.

| Crate | Role |
|---|---|
| `neo-theme` | Neo's design tokens: palettes, surface materials, type scale, bundled fonts and 1,539 Lucide icons. |
| `neo` | The Neo toolkit: themed controls (buttons, inputs, toggles, sliders, menus, the code editor), the Neo title bar, and the `App` trait the apps implement, built on `armature`. |
| `neo-desktop` | What the apps share: the appearance file and live reload, file helpers (standard folders, sizes, dates, Trash, open with the default app) and common layout pieces such as the sidebar and settings rows. |
| `neo-term` | A terminal to put in an app: a shell in a pty, its screen, and the widget that shows it. NeoTerm and NeoCode's Ctrl+Tab panel are both this. |
| `apps/*` | The desktop apps above, one binary each. |

### Widgets

Text, Icon, Picture, Container, Row, Column, Stack, Space, Divider, Scrollable, Drawer, MouseArea, PopupMenu, Button (raised, accent, ghost, round), Toggle, Checkbox, Slider, Segmented, TextInput, TextEditor, ProgressBar, Gauge and Sparkline.

An app's menu bar comes from `App::menus`: a list of `Menu`s holding `MenuEntry`s, each with an optional `Shortcut`. macOS shows them in its own menu bar at the top of the screen; on Windows and Linux Neo draws them in the title bar. Entries without a message are greyed out, and a shortcut works whether or not its menu is open. `App::app_menu` holds entries about the app as a whole, such as Settings: macOS puts them under the app's name, and elsewhere they follow the first menu.

Every Neo app has **Settings…** there (Cmd/Ctrl+,), opening a panel with that app's own settings. One of them is in every app: **Glass window**, which makes that one app's window solid while the rest of the desktop stays glass. `neo_desktop::Desktop` supplies the entry, the panel and the setting; an app adds its own rows.

Apps tell the user things through NeoShell: `neo_desktop::notify::Notification::new(title, body).image(path).reveal(path).send()` returns false if NeoShell is not running, so the app can say it another way. **Reduce motion** in Settings turns off the sliding and the screenshot flash.

TextEditor edits an app-owned `Document`. It supports undo and redo, auto-indent, word motions, the clipboard, and syntax highlighting. Rust, TOML and Markdown have readers of their own; a general-purpose one covers C, C++, C#, CSS, Go, Haskell, Java, JavaScript, JSON, Koka, Kotlin, Lua, OCaml, PHP, Python, Ruby, shell scripts, Swift, TypeScript, YAML and Zig, knowing each one's comments, strings, keywords and built-in types. It is a good guess, not a parser; a language server's colours go over it where there is one.

A document can be driven by standard, Vim or Helix keys: `Document::set_keymap(Keymap::Vim)`, and `Document::mode_status` gives a status bar the mode, pending keys and messages for either.

**Vim** (`Keymap::Vim`):

- **Modes:** Normal, Insert, Visual, Visual Line and Visual Block (`Ctrl-v`, with `I`, `A`, `c`, `r` and block paste).
- **Editing:** counts; `d c y > < gu gU g~` with motions and text objects; `x D C s S r J gJ ~ p P`; `u` and `Ctrl-r`; `.` repeat, including Visual changes and a new count; counted inserts such as `3ix<Esc>`.
- **Registers:** `"a`–`"z` (uppercase appends), `"0`–`"9`, `"-`, `"_`, `".`, `":`, `"/`, and `"+`/`"*` for the system clipboard. `:set clipboard=unnamedplus` makes `y` and `p` use the clipboard. In Insert mode, `Ctrl-r {reg}` pastes a register.
- **Macros and marks:** `q{reg}`…`q`, `@{reg}`, `@@`, `@:`; `m{a-z}`, `'x`, `` `x ``, `''`, `'<`, `'>`, `'.`, `gv`, `gi`.
- **Search and Ex:** `/ ? n N * #` with Rust regex syntax plus Vim's `\<`, `\>` and `\c`; `:s/pat/rep/gi` with `&`, `\1` and `\n`; ranges (`%`, `N,M`, `.`, `$`, `'<,'>`, `+N`); `:d :y :> :< :j :{line}`; `:set ic scs`; `:reg`, `:marks`; `:w :q :q! :wq :x`.
- **Scrolling:** `Ctrl-d u f b e y`, `zz zt zb` and `H M L`, using the editor's real height.

**Helix** (`Keymap::Helix`), where you select first and then act:

- **Modes:** Normal, Insert and Select (`v`). Outside Insert there is always a selection at least one character wide.
- **Moving and selecting:** counts; `h j k l`; `w b e W B E`, which select what they pass; `f t F T`; `gg ge gh gl gs gt gc gb` and `G`; `x` and `X` for lines; `%` for everything; `;` to collapse and `Alt-;` to flip; `mm`, and the text objects `mi` and `ma` with `w W p ( [ { < " ' `` ` ``.
- **Changing:** `i a I A o O`; `d` and `c` (`Alt-d` and `Alt-c` skip the yank); `y p P R`; `r`; `~`, `` ` `` and ``Alt-` `` for case; `> <`; `J`; `u` and `U`; surround with `ms`, `md` and `mr`.
- **Registers and clipboard:** `"a` and other named registers; `Space y`, `Space p`, `Space P` and `Space R` for the system clipboard.
- **Search and commands:** `/ ? n N *` with Rust regex syntax; `:w :q :q! :wq :x` and `:{line}`.
- **Scrolling:** `Ctrl-d u f b`, `zz zt zb zj zk`.
- **Several selections:** every motion and change applies to each one, and they merge when they come to overlap. `C` and `Alt-C` copy a selection to the next or previous line; `s` selects matches of a pattern inside the selections and `S` splits on them; `Alt-s` splits into lines; `_` trims blank space; `,` keeps only the main selection and `Alt-,` drops it; `(` and `)` choose which is the main one. Yanking takes one piece per selection and pasting gives each its own. In Select mode `n` adds the next match.
- **Not included:** macros; the jump list; `.` repeat; aligning selections (`&`).

The application carries out `:w` and `:q` from either keymap through `Document::take_vim_requests`.

### Language servers in NeoCode

NeoCode looks for a language server for each file it opens and starts it for the folder that is open. Servers work on files on disk, so the built-in sample project has none, and the status bar says so. NeoCode reopens the folder from last time, and `neo-code path/to/file` opens a file with its project around it. There is nothing to configure: it searches your `PATH`, the `PATH` your login shell sets up (an app started from a dock or launcher gets a bare one), and the usual install folders such as `~/.cargo/bin`, `~/.local/bin`, Homebrew and Mason. If a copy will not start, such as a rustup proxy without the component behind it, it tries the next. **Settings…** lists what was found.

| Files | Server looked for |
|---|---|
| Rust | `rust-analyzer` |
| C, C++, Objective-C | `clangd` |
| Go | `gopls` |
| Python | `basedpyright-langserver`, `pyright-langserver`, `pylsp`, `ruff server` |
| TypeScript, JavaScript | `typescript-language-server`, `vtsls`, `deno lsp` |
| Haskell | `haskell-language-server-wrapper`, `haskell-language-server` |
| Koka | `koka --language-server` |
| Java, Kotlin, C#, Swift | `jdtls`, `kotlin-language-server`, `csharp-ls` or `OmniSharp`, `sourcekit-lsp` |
| Ruby, PHP, Elixir, Dart | `ruby-lsp` or `solargraph`, `intelephense` or `phpactor`, `elixir-ls` or `expert`, `dart language-server` |
| OCaml, Zig, Lua, Nix | `ocamllsp`, `zls`, `lua-language-server`, `nixd` or `nil` |
| TOML, Markdown, JSON, YAML, HTML, CSS, shell | `taplo`, `marksman`, the `vscode-*-language-server` programs, `yaml-language-server`, `bash-language-server` |

To use a server that is not listed, or a different one for a listed language, list it in `apps/neo-code.toml` in Neo's settings folder, giving the file extensions and the command:

```toml
[[servers]]
extensions = ["hs", "lhs"]
command = "haskell-language-server-wrapper --lsp"

[[servers]]
extensions = ["vue:vue"]   # extension:language ID
command = "vue-language-server --stdio"
```

If a server will not start, the status bar passes on what it said, such as a compiler version it has no build for.

With a server running:

- **Problems** are underlined as you type, counted in the status bar, and described there for the line the caret is on.
- **Colours** come from the server (semantic tokens) on top of the built-in highlighter, so languages Neo does not colour itself are coloured too.
- **Completions** appear as you type a word or one of the server's trigger characters: Up and Down choose, Enter or Tab accepts, Escape dismisses. **Go ▸ Complete** (Cmd/Ctrl+.) asks for them.
- **Go ▸ Show Hover** (Cmd/Ctrl+I) shows what is under the caret, and **Go ▸ Go to Definition** (Cmd/Ctrl+G) jumps to where it is defined, when that is in the open folder.
- **Edit ▸ Format Document** (Shift+Cmd/Ctrl+L) formats the file as one undo step.

The text editor widget does the drawing through `TextEditor::marks`, `tokens` and `popup`; the protocol client and the search live in `apps/code/src/lsp`.

### How it works

- **Surfaces, not colours.** Widgets ask the theme to paint a role such as card, raised, pressed, well, inset or accent. How each role looks is decided in one place, in `Theme::paint`.
- **Windows that follow app state.** `App::window_state` says whether the window is shown, on top, or bare and see-through; `on_close` lets an app hide instead of quitting; `on_window_frame` tells it where the window is. Recorder uses all three.
- **Messages from anywhere.** `App::start` hands the app a `Proxy` that sends messages from other threads, such as the terminal's pty reader, and wakes the event loop. Widgets can report layout results, such as the terminal's size in cells, with `Cx::defer`.
- **Widget state survives rebuilds.** Hover, focus, caret and animation state is keyed by tree position, or by an explicit `.key()`.
- **Browser-style blending.** The canvas is sRGB-encoded and blends in sRGB space, so it matches the HTML mock-ups.
- **Accessibility.** Keyboard focus with Tab and Shift+Tab, visible focus rings, contrast tested against WCAG AA, larger text and reduced motion.

## Platform support

| | Rendering | Glass blur | Title bar |
|---|---|---|---|
| Linux, Wayland | Vulkan / GL | KDE blur protocol over the whole window for now; translucent elsewhere | Neo, with edge resizing |
| Linux, X11 | Vulkan / GL | Translucent, no blur | Neo, with edge resizing |
| macOS | Metal | Clear Liquid Glass on macOS 26+, HUD blur before that; both clipped to Neo's corner radius | Neo, with native shadow and resizing |
| Windows 10/11 | DX12 / Vulkan | Acrylic (Windows 11 rounds it with its own 8px corner) | Neo, with edge resizing |
| Android 8+ | Vulkan / GL | None: the window is the screen | The system's status bar |

Blur strength is adjustable on macOS and for in-window glass everywhere. Windows acrylic and KDE's blur have no strength setting. On macOS, Neo sets the radius on the system glass's backdrop filter. That key is undocumented, so if a macOS update renames it, the slider stops affecting the window blur and the system default applies.

Tested so far: macOS, both running and with the test suite. Linux and Windows type-check (`cargo check --target …`) but have not been run yet. The toolkit builds for Android (`aarch64-linux-android`) and its touch handling is tested headlessly; it has not yet been run on a phone.

## Roadmap

See [docs/ROADMAP.md](docs/ROADMAP.md): from apps that run on any distro, to a Neo session on an existing distro, to a Neo distribution.
