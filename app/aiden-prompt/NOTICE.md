# Third-party code

The native prompt draws powerlevel10k's segments without p10k installed. These files are taken or
ported from [powerlevel10k](https://github.com/romkatv/powerlevel10k) at commit
`8ed1f58e082e1cce85e1d69235d1a906cf3c643e`:

- `lib/term/shell/zsh/native-prompt-icons` and `lib/term/src/prompt_bar/looks/icons.rs`: its
  icon table (`internal/icons.zsh`) and color names (`internal/p10k.zsh`).
- `lib/term/shell/zsh/native-prompt-segments`: ports of its `prompt_<element>` functions.
- `src/segments/*.rs` here: ports of those segments, with their states, default colors, icons and
  content.

powerlevel10k's `LICENSE` at that commit:

```text
Copyright (c) 2009-2014 Robby Russell and contributors (see https://github.com/robbyrussell/oh-my-zsh/contributors)
Copyright (c) 2014-2017 Ben Hilburn <bhilburn@gmail.com>
Copyright (c) 2019 Roman Perepelitsa <roman.perepelitsa@gmail.com> and contributors (see https://github.com/romkatv/powerlevel10k/contributors)

MIT LICENSE

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```
