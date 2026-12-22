# Aiden SDK

Build for [Aiden](https://aiden.rbc.com): libraries for programs that draw
native UI in a terminal pane, and example plugins that extend Aiden itself.

## Surface Protocol SDKs

A program describes its UI as a tree of nodes over the
[Aiden Surface Protocol](https://aiden-docs.rbc.com/protocol/index.html);
Aiden lays it out, draws and animates it natively. Outside Aiden the same
program prints plain text.

Before you build a UI, read
[Designing Views](https://aiden-docs.rbc.com/guides/design.html): an app as
a page (a head row, a `stats` strip, `tabs` between views, a full-width
selectable `table` beside the selected item's `card`), which kind does which
job, the sans face for apps, and the mistakes that make a view look like a
web page. Every SDK's `dashboard` example follows it.

| Language | Path | Package |
| --- | --- | --- |
| Rust | [`rust/`](rust) | crate `aiden-sdk` |
| Python | [`python/`](python) | `aiden-sdk` |
| Go | [`go/aiden/`](go/aiden) | `github.rbc.com/aiden/aiden-studio/sdk/go/aiden` |
| TypeScript | [`typescript/`](typescript) | `@rbc/aiden-studio` |

## Plugins

[`plugins/examples/`](plugins/examples) holds example plugins, one
installable folder each;
[`aiden.d.luau`](../app/aiden-extensions/types/aiden.d.luau) is the API they
type-check against (`aiden plugin types DIR` writes the one your Aiden ships).
See the [plugin docs](https://aiden-docs.rbc.com/).

```sh
aiden plugin install github.rbc.com/aiden/aiden-studio/sdk/plugins/examples/jsonx
```

[MIT](LICENSE).
