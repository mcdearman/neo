# NeoScripts: Neo's scripting API, in Idyll

The Idyll side of the scripting and plugin design in
[`docs/design/plugins-and-config.md`](../../docs/design/plugins-and-config.md).
Nothing runs it yet: Neo's apps don't host scripts so far. It is here so the
API the design describes is real Idyll that type-checks, and is what scripts
would `use` once they do.

| Module | What it is |
| --- | --- |
| `src/Neo.idl` | The `Neo` effect every app answers (commands, settings, notifications, events) and its types (§4.1) |
| `src/Code.idl` | NeoCode's effects for plugins (`Editor`, `Ui`, `Workspace`, `Lsp`, `Programs`, `Terminal`, `Store`) and the `View` a plugin's panel shows (§5.3, §5.4) |
| `src/Scripts.idl` | The design's example scripts (§4.3) |
| `src/Main.idl` | A stand-in host made of handlers, so the package checks with no app around it. Not part of the API |

Check it with Idyll's Rust compiler:

```sh
idyllic scripting/idyll
```

It type-checks. It doesn't run yet, for the lowering bug in §4.6 of the
design, and a Neo app couldn't host it yet either, for the rest of §4.6.
