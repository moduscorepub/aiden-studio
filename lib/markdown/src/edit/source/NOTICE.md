# Third-party test data

`commonmark.json` holds the Markdown of every example of the
[CommonMark spec](https://spec.commonmark.org/0.31.2/) 0.31.2 as commonmark/commonmark-spec has it at
commit `8a5f7646e9f67c3004f023d262b3e6b596afc2ed` (after the `0.31.2` tag; its examples differ slightly from the tag's), in order,
as a JSON array of strings (`→` written as the tab it stands for); the examples' text is unchanged,
their expected HTML and the prose around them are left out. The spec's `LICENSE` at that commit
says:

```text
The CommonMark spec (spec.txt) and DTD (CommonMark.dtd) are

Copyright (C) 2014-16 John MacFarlane

Released under the Creative Commons CC-BY-SA 4.0 license:
<https://creativecommons.org/licenses/by-sa/4.0/>.
```

`commonmark.json` is therefore under the same license, CC BY-SA 4.0.
