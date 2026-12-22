# Third-party font

`fonts/SymbolsNerdFont-Regular.ttf` is Symbols Nerd Font from the
[Nerd Fonts](https://github.com/ryanoasis/nerd-fonts) 3.5.1 release (`NerdFontsSymbolsOnly.zip`,
tag `v3.5.1`, commit `b894ea7803af6aade63d60a4381e006098ec9c4d`), unchanged. Nerd Fonts releases it
under the MIT License, copyright (c) 2014 Ryan L McIntyre: [`licenses/nerd-fonts.txt`](licenses/nerd-fonts.txt).

Its glyphs come from these icon sets (the release's own list, with each set's license as Nerd Fonts
documents it in `license-audit.md` and `src/glyphs/`, or as the set's repository states it):

| Icon set | Upstream | Version | License | Notice |
| --- | --- | --- | --- | --- |
| Codicons | [microsoft/vscode-codicons](https://github.com/microsoft/vscode-codicons) | 0.0.45 | CC BY 4.0, Microsoft and contributors | [`codicons.txt`](licenses/codicons.txt) |
| Devicons | [devicons/devicon](https://github.com/devicons/devicon) | 2.17.0 | MIT, © 2015 konpa | [`devicons.txt`](licenses/devicons.txt) |
| extraglyphs | [source-foundry/Hack](https://github.com/source-foundry/Hack) | - | MIT, © 2018 Source Foundry Authors | [`hack.txt`](licenses/hack.txt) |
| Font Awesome | [FortAwesome/Font-Awesome](https://github.com/FortAwesome/Font-Awesome) | 6.5.1 | CC BY 4.0 (icons), © Fonticons, Inc. | [`font-awesome.txt`](licenses/font-awesome.txt) |
| Font Awesome Extension | [AndreLZGava/font-awesome-extension](https://github.com/AndreLZGava/font-awesome-extension) | 0.0.3 | MIT, © 2017 André Luiz Gava | [`font-awesome-extension.txt`](licenses/font-awesome-extension.txt) |
| Font Logos | [lukas-w/font-logos](https://github.com/lukas-w/font-logos) | 1.3.0 | Unlicense (public domain) | [`font-logos.txt`](licenses/font-logos.txt) |
| Material Design Icons | [Templarian/MaterialDesign-Font](https://github.com/Templarian/MaterialDesign-Font) | Oct 6, 2022 | Apache-2.0, Pictogrammers | [`material-design-icons.txt`](licenses/material-design-icons.txt), [`Apache-2.0.txt`](licenses/Apache-2.0.txt) |
| Octicons | [primer/octicons](https://github.com/primer/octicons) | 18.3.0 | MIT, © 2023 GitHub Inc. | [`octicons.txt`](licenses/octicons.txt) |
| Seti and original | [jesseweed/seti-ui](https://github.com/jesseweed/seti-ui) | 0.8.1 | MIT, © 2014 Jesse Weed | [`seti-ui.txt`](licenses/seti-ui.txt) |
| Pomicons | [gabrielelana/pomicons](https://github.com/gabrielelana/pomicons) | 1.001 | OFL-1.1, © 2021 Gabriele Lana, Reserved Font Name Pomicons | [`pomicons.txt`](licenses/pomicons.txt) |
| Powerline Extra | [ryanoasis/powerline-extra-symbols](https://github.com/ryanoasis/powerline-extra-symbols) | 1.200 | MIT, © 2016 Ryan L McIntyre | [`powerline-extra.txt`](licenses/powerline-extra.txt) |
| Powerline Symbols | [powerline/powerline](https://github.com/powerline/powerline) | 1.000 | MIT, © 2013 Kim Silkebækken and other contributors | [`powerline-symbols.txt`](licenses/powerline-symbols.txt) |
| Power Symbols IEC | [jloughry/Unicode](https://github.com/jloughry/Unicode) | Feb 2015 | MIT, © 2013 Joe Loughry | [`iec-power-symbols.txt`](licenses/iec-power-symbols.txt) |
| Weather Icons | [erikflowers/weather-icons](https://github.com/erikflowers/weather-icons) | 2.0.10 | OFL-1.1, © Erik Flowers | [`weather-icons.txt`](licenses/weather-icons.txt) |

The files in `licenses/` are verbatim copies:

- `nerd-fonts.txt`: `LICENSE` of the 3.5.1 release archive.
- `codicons.txt`, `font-awesome.txt`, `material-design-icons.txt`, `octicons.txt`, `pomicons.txt`,
  `powerline-extra.txt`, `powerline-symbols.txt`, `weather-icons.txt`: the license files Nerd Fonts
  keeps beside each set in `src/glyphs/` at `v3.5.1`.
- `devicons.txt`: devicons/devicon `LICENSE` at `v2.17.0` (`54cfe13ac10eaa1ef817a343ab0a9437eb3c2e08`).
- `hack.txt`: source-foundry/Hack `LICENSE.md` at `a737c121cabb337fdfe655d8c7304729f351e30f`.
- `font-awesome-extension.txt`: AndreLZGava/font-awesome-extension `LICENCE` at
  `09d80249058ee8018a45da30add4339289dbb466`.
- `font-logos.txt`: lukas-w/font-logos `LICENSE` at `v1.3.0` (`e92426e28ee5bbf4ca328b33e3a393b7a5045f01`).
- `seti-ui.txt`: jesseweed/seti-ui `LICENSE.md` at `2d6c5e68b4ded73c92dac291845ee44e1182d511`.
- `iec-power-symbols.txt`: jloughry/Unicode `LICENSE.txt` at `805536fb6f93604da985d80e0c6b099f98f8b4d9`.
- `Apache-2.0.txt`: the Apache License 2.0 as <https://www.apache.org/licenses/LICENSE-2.0.txt>
  publishes it, which the Pictogrammers license names for the Material Design Icons.

Codicons and Font Awesome icons are licensed under the Creative Commons Attribution 4.0 International
License (<https://creativecommons.org/licenses/by/4.0/>). Nerd Fonts changed them: it built a font
of a subset of Font Awesome 6.5.1's release SVGs, repaired Codicons glyphs 0xEA91 and 0xEBF0, and
scaled and placed every glyph in the private-use area of this font.
