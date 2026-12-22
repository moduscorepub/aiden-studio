# Remote Hosts and Phones

Aiden can show the sessions of another machine in your window, as if they
ran locally: their shells, agents and files run there. Phones and tablets
work the same way, with your computer as the host.

## Adding a host

**Add remote host…** ⌃⌘N (Ctrl+Shift+Y) sets a machine up over your own
`ssh`, so your `~/.ssh/config`, keys and jump hosts apply. It logs in,
installs Aiden there if needed (in your home folder, never with `sudo`),
starts Aiden's remote service as your user, adds this device's key to the
host's `authorized_keys` and pins the host's key. The same from a shell:

```sh
aiden remote setup [user@]HOST[:SSH-PORT]
```

Aiden then connects over UDP port 8376, or through Aiden's relay when that
port can't be reached.

On macOS, nobody needs to sign in at the desktop, and closing SSH or signing
out of the desktop doesn't stop the service. Run **Add remote host…** again
to move an older installation out of the desktop session; its host key stays
the same. By default, a desktop sign-in or another SSH setup starts the
per-user service after a reboot. For unattended startup, opt in below.

## Working with hosts

| Command | Does |
| --- | --- |
| **Switch host…** ⌃⌘H (Ctrl+Shift+J) | Show another host's sessions |
| **Switch host window…** | Show another of the current host's windows here: the sessions its window there runs, or those a window left running |
| **New session on host…** | Start a session there |
| **Disconnect from host…** | Close the connection; the host's programs keep running |
| **Forget saved host…** | Remove a host from the list |
| **Update remote host…** | Update a host running an older Aiden (also **Update** on its row in Settings › Hosts, or `aiden remote update HOST`): it installs the newest build there, no sign-in needed, and your sessions there carry on |

Connecting opens a session of your own on the host when it kept none for
this window. If the host's other windows run sessions, **Add remote host…**
then offers them: pick one to attach to it instead (the window remembers
the choice), or press Esc to keep the new session. From a shell:

```sh
aiden remote windows HOST          # the host's windows and what they run
aiden remote attach HOST [WINDOW]  # show one of them in Aiden
```

`aiden remote attach` picks the window running sessions when there's only
one and asks which otherwise; `1` names the host's first window.

The Files pane works on the host's files; **Files: Upload files to remote
folder…** and **Files: Download to this machine** copy between machines.
In a shell on the host, `aiden download PATH` and `aiden upload` do the same.

Settings › Hosts lists the hosts you use, the ones in your SSH config, and
the host keys Aiden has pinned. **Connection notices** says when a host
can't be reached or drops. **Remote panes reach localhost on** picks whose
`localhost` a remote pane's browser blocks open: the remote host's (the
default) or this machine's. Settings › Sessions › At launch › Reconnect to
remote hosts attaches the hosts the last window used when Aiden starts.

## Starting an unattended Mac at boot

To host **your own account** after a reboot *before any login*, run this on
the Mac as yourself. Don't use `sudo`:

```sh
aiden remote install --user --at-boot
```

It starts the same service now and adds an `@reboot` entry to your own
crontab. Your host key and authorized clients stay the same. To stop
starting it at boot, remove the Aiden `@reboot` line with `crontab -e`.
If this Mac doesn't allow your account to use cron, Aiden reports the
failure; the service still runs until reboot. No service can start while
FileVault is waiting for the startup disk to be unlocked.

### Serving several accounts

Only the **system service** needs administrator installation: it logs clients
in as different local users. To use it instead of the per-user host:

```sh
sudo aiden remote install --allow "$(id -un)"
sudo launchctl bootstrap system /Library/LaunchDaemons/ca.rbc.aidenstudio.remote.plist
```

Both services listen on the same port. If you're switching from the per-user
service, first move `ca.rbc.aidenstudio.remote.plist` and, if present,
`ca.rbc.aidenstudio.remote-login.plist` out of `~/Library/LaunchAgents/`. Stop
the loaded job with `launchctl bootout user/$(id -u)/ca.rbc.aidenstudio.remote`
(use `gui` instead of `user` for an older desktop-only install).

The system service has its own access policy and host key. Verify its new
fingerprint against `sudo aiden remote host-key` when reconnecting.

## Serving this machine

Turn on **Settings › Hosts › Sharing › Share sessions** to offer this
computer's sessions to your other devices, on macOS, Linux and Windows
alike. To pair a phone, choose **Connect from mobile…** here and scan the
code with Aiden on Android or iOS. Another computer connects with **Add
remote host…** ([Adding a host](#adding-a-host)), which needs an SSH server
on this computer (on Windows, the OpenSSH Server optional feature).

From a shell:

- `aiden remote install --user` sets up your own remote service and prints
  the host key fingerprint clients are asked to trust.
- `sudo aiden remote install` (macOS and Linux) sets up the system service,
  which lets several users log in. It runs Aiden as root, so it runs only a
  copy root alone can change: installed from a Aiden you could change (in
  `~/.local/bin`, or an app bundle you own), it copies Aiden to
  `/usr/local/lib/aiden-remote` (Linux) or `/Library/Application Support/Aiden`
  (macOS) and runs that copy, which updates itself. Run it again to move an
  older system service onto the copy.
- `aiden remote serve --user` runs the service in the foreground. To find
  its outside address, the service asks public STUN servers (Cloudflare,
  Google, Twilio) about every five minutes, keeps the mapping open with up
  to two that answered in between, and asks the router to forward its port
  (NAT-PMP, PCP, UPnP). `--no-stun` and `--no-portmap` turn those off, for
  a host that clients reach on its LAN or VPN address or through the relay.
- `aiden remote host-key --user` prints the host key again.
- `aiden remote pair` prints a code that pairs a phone with this computer,
  as **Connect from mobile…** shows it, for a computer without a window.
- `aiden remote trust HOST[:PORT] SHA256:…`, on the connecting device, pins
  a host's key as `host-key` printed it.
- `aiden remote hosts`, `aiden remote discover` and `aiden remote forget
  ADDRESS` list saved hosts, find hosts nearby and forget one.

### Host keys and endpoint ids

A host proves itself with a post-quantum host key: Ed448 and ML-DSA-44
signatures together. Its **endpoint id** names that key, so a device that
connects by endpoint id (`user@<endpoint id>`, through the relay) needs no
trust prompt. `aiden remote host-key` prints it as 66 hex digits starting
with `01`; the same id also reads as 53 lowercase letters and digits, the
form pairing codes carry:

```json
{"endpoint_id":"01…","fingerprint":"SHA256:…"}
```

A host set up with a Aiden from before post-quantum keys makes its new key
the next time its service starts, and keeps its old Ed25519 key beside it.
Until January 7, 2027 the old key vouches for the new one: a device that
pinned the old key connects as before, then moves the host to the new key
on its own (its pin, its saved hosts, its endpoint id) without asking. While
the host still has its old key, `aiden remote host-key` also prints it as
`legacy_endpoint_id` and `legacy_fingerprint`. From January 7, 2027 old
keys are refused: a device that has not connected since must connect by the
new endpoint id, or pin the new fingerprint with `aiden remote trust`.

## Phones and tablets

Aiden for iPhone, iPad and Android drives your computer's sessions. On the
computer, **Connect from mobile…** shows a pairing code to scan with the
app; `aiden remote pair` prints one in a terminal. See
[Aiden on iPhone, iPad and Android](../guides/mobile.md) for getting
the app, pairing and adding hosts by address.

A paired computer reaches the phone while the app is closed: an agent that
starts waiting for you sends a notification, and while agents work a Live
Activity (iOS) or an ongoing notification (Android) shows what they do.
Settings › Agents › Notifications › Live Activity turns that off.

## When a host doesn't connect

```sh
aiden remote doctor [user@]HOST
```

tests each step between this machine and the host on its own (the address,
your keys, UDP to the port, the relay, the pinned host key and logging in)
and prints `ok`, `warn`, `FAIL` with the fix, or `skip` for each. On the
host, `aiden remote doctor --host` checks the service's side.
