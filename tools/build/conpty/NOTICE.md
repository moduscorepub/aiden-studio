# Third-party binaries (Windows)

The Windows packages carry `conpty.dll` and `OpenConsole.exe` from the
[Microsoft.Windows.Console.ConPTY](https://www.nuget.org/packages/Microsoft.Windows.Console.ConPTY)
NuGet package 1.24.260710001 (`tools/build/package-aiden.sh` pins it), unchanged. Microsoft builds it
from [microsoft/terminal](https://github.com/microsoft/terminal) release `v1.24.11911.0` (commit
`5a830b2bf7c053d5c7ac22208fe5a346cb5dd3dc`); the package's license is MIT, © Microsoft Corporation.
Copied unchanged from that tag: its `LICENSE`, [`LICENSE`](LICENSE), and its `NOTICE.md` of the
third-party code in the repository, [`terminal-NOTICE.md`](terminal-NOTICE.md).
