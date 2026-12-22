# zed-syntax

Teaches Aiden a language: `.zed` files, `zed` code blocks in Markdown and
diffs of `.zed` files are highlighted with the grammar in
`syntaxes/zed.sublime-syntax`. A plugin that ships grammars needs no Luau:
`plugin.toml` lists them under `syntaxes`, and Aiden loads them beside the
built-in ones while the plugin is on.

```toml
syntaxes = ["syntaxes/zed.sublime-syntax"]
```

An entry may also name a folder, whose `*.sublime-syntax` files all load.
Edits apply as they are saved: open `sample.zed`, change the grammar, and
the file re-highlights. Turning the plugin off in Preferences › Plugins
takes its grammars away.

## Install

```sh
aiden plugin install github.rbc.com/aiden/aiden-studio/sdk/plugins/examples/zed-syntax
```

or, to load a clone in place and reload on every save:

```sh
git clone --depth 1 --filter=blob:none --sparse https://github.rbc.com/aiden/aiden-studio
git -C aiden sparse-checkout set sdk
aiden plugin link aiden/sdk/plugins/examples/zed-syntax
```

Guide: <https://aiden-docs.rbc.com/guides/syntaxes.html>.
