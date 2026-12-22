# Third-party code

The rich Markdown editor in this folder ports these packages to Rust over a fixed schema; each
module's documentation names what it ports:

| Ported | Upstream | Commit |
| --- | --- | --- |
| `model/` | [prosemirror-model](https://github.com/ProseMirror/prosemirror-model) | `6264de069d8439131e88f8ba06973551916184e4` |
| `transform/` | [prosemirror-transform](https://github.com/ProseMirror/prosemirror-transform) | `662b7a937bafde19b7e2a83241dbc8888e257c89` |
| `state/` | [prosemirror-state](https://github.com/ProseMirror/prosemirror-state) | `ffad5d9450a0b93438be53a801deee1a223a81bf` |
| `state/` (gap cursor) | [prosemirror-gapcursor](https://github.com/ProseMirror/prosemirror-gapcursor) | `72657d003f3d0230f9c17903c725aa14334b3d90` |
| `view/` | [prosemirror-view](https://github.com/ProseMirror/prosemirror-view) | `ca4c78e9b56f1b164c0b3758b59d8748f11b7534` |
| `commands/base.rs` | [prosemirror-commands](https://github.com/ProseMirror/prosemirror-commands) | `52a84a842774fadec3b167bcdbd56085ec6c85df` |
| `commands/list.rs` | [prosemirror-schema-list](https://github.com/ProseMirror/prosemirror-schema-list) | `15016199fc6defd2a605466f4ebffb4ef128620a` |
| `source/write.rs` | [prosemirror-markdown](https://github.com/ProseMirror/prosemirror-markdown) | `6b95bfe7b1252ae04f50b3eb9577da1a866b3620` |
| `rules.rs`, parts of `state/` and `commands/` | [Tiptap](https://github.com/ueberdosis/tiptap) core | `9d52ccb7888c0c63dcabaef69b03f29c1bf9e0e3` |

Every ProseMirror package above has this `LICENSE` at the commit listed:

```text
Copyright (C) 2015-2017 by Marijn Haverbeke <marijn@haverbeke.berlin> and others

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

Tiptap's `LICENSE.md` at the commit listed:

```text
MIT License

Copyright (c) 2025, Tiptap GmbH

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
