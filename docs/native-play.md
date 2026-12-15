# Playing 1.14d and 3.4 on Windows

For a **published package**, use the instructions and launchers that came with its tag.
Older ZIPs may have only `Play.cmd`, `Play-TCPIP.cmd` and `Play-MadWars.cmd`. The versioned
presets below describe the **development package**. Copying scripts into an older ZIP
cannot add the required client, gateway or server support.

## Choose a mode

Extract the entire package to a fresh folder on a local drive. Use Windows x64, DirectX 12
and your installed Diablo II: Resurrected. The client checks for a local D2R sign-in through
Battle.net within the last 30 days. The PowerShell examples assume the package directory
is current. Substitute your own installation paths and trusted host names.

| Run without arguments | Mode | Character storage |
| --- | --- | --- |
| `Play.cmd` or `Play-1.14d-TCPIP.cmd` | 1.14d Offline or TCP/IP | Local v96 files |
| `Play-3.4-TCPIP.cmd` | 3.4 Offline or TCP/IP | Local v105 hero (edition 3) and shared stash, build **95032** |
| `Play-1.14d-MadWars-online.cmd` | 1.14d online, looks up the MadWars address when starting | Third-party realm |
| `Play-1.14d-Gateway.cmd` | 1.14d private realm on this PC | 1.14d realm database |
| `Play-3.4-Gateway.cmd` | 3.4 private realm on this PC | 3.4 realm database |

**Join only hosts you trust.** TCP/IP sends your hero to the host. With `Play-3.4-TCPIP.cmd`,
**Play**, **Host** and **Join** all upload the hero and the **entire shared stash** for that
mode, including items left by other heroes. Saves returned during play or on exit can replace
both files. Use separate play copies and keep originals and backups outside the play folders.

Online play uses the realm's account and roster, even on loopback. The 3.4 private realm
uses its own stash and uploads neither your personal `.d2s` nor your `.d2i` files.
Trust the operator before signing in and use a unique test password for each realm.

## Check the package

Before extracting a published ZIP, compare `Get-FileHash -Algorithm SHA256 .\package.zip`
(use the actual filename) with the checksum from the trusted release. Run these checks
from the extracted development package.

```powershell
.\Play.cmd --check
.\Play-1.14d-Gateway.cmd --check
.\Play-3.4-Gateway.cmd --check
```

The only option the five presets accept is `--check`. The TCP/IP and MadWars checks run
the same client and server verification as `Play.cmd --check`. The Gateway checks also verify
the gateway, launcher and `Play.cmd` hashes against `BUILD.json` and check the gateway revision
against `d2r-realm.manifest`. The 3.4 check confirms the client arguments for that profile.
These checks skip address lookup, installation checks, service startup and sign-in. They
cannot establish server compatibility or the trustworthiness of a download or realm.
On a mismatch, obtain a clean matched package and extract it to a new folder.

## Start a private realm on this PC

Choose one Gateway preset. Both use Windows PowerShell 5.1 and the shared `LocalRealm.ps1`.

- **1.14d** needs the classic installation with `d2data.mpq` and `d2exp.mpq`. If discovery
  fails, set `$env:D2R_CLASSIC_DIR = 'C:\Games\Diablo II'` before starting the preset.
- **3.4** requires a matched client, launcher, gateway and game server and active build
  **95032**. Set `$env:D2R_GAME = 'C:\Games\Diablo II Resurrected'` to the installation
  containing `.build.info` and `Data\data`. The cache in `D2R_GAME_FILES` is separate.
  The gateway needs the 3.4 profile and the server needs 3.4 realm hosting, character
  creation and inspection. A server with 3.4 TCP/IP support alone is insufficient.
  The helper stops if those capabilities are missing.

The helper starts `d2-gateway.exe` first, then `d2-server.exe`. It waits for readiness and
checks that the new processes own the listeners on `127.0.0.1` before opening sign-in.
Leave TCP ports 6112 (login), 6113, 6380 (built-in store) and 4000 (game) free.
Only one preset can host at a time. No separate database service is needed.

Keep the launcher open while playing. Exit the game normally and wait for the launcher
to stop the game server and then the gateway. Forced shutdown can lose recent progress.
Accounts and characters persist across launches in separate files for your Windows user.

- `%LOCALAPPDATA%\d2r-client\realms\1.14d\realm.redb`
- `%LOCALAPPDATA%\d2r-client\realms\3.4\realm.redb`

Keep these files private. Back them up after both services stop. Extracting a new package
in another directory still uses the same database for that profile.

## Local save folders

Offline and TCP/IP share a folder within each version. The two versions keep separate saves.

| Launcher | Mode | Example path |
| --- | --- | --- |
| `Play.cmd` | 1.14d (v96) | `1.14d-saves\Hero.d2s` |
| `Play.cmd --d2r` | 3.4 (v105) | `d2r-saves\Hero.d2s` |

The client checks the selected folder beside the running `d2r-client.exe` first, then the
same folder name in the working directory. It ignores loose `.d2s` files in either parent
directory and never moves them automatically. Keep only one copy per character name
**within each mode** across both locations. Use plain, writable folders separate from the
retail save directory. Avoid links and junctions, including in parent folders.

To bring over loose 1.14d characters from an earlier package, close the client and extract
the new package into a fresh folder. Copy your own v96 `.d2s` files into `1.14d-saves`
beside the new executable. Create the folder if needed. Keep the originals and skip any
conflicting names, including the seven bundled characters. Never overwrite an existing
save when copying. 1.14d uploads must be smaller than 8,192 bytes.

## Play a 3.4 character locally

1. Close the game. Create `d2r-saves` beside `d2r-client.exe` if needed.
   Copy a v105 hero into it. To bring a shared stash, copy the matching file beside the
   selected `.d2s` in the same `d2r-saves` folder. Never overwrite existing files.

   | Hero mode | Shared stash filename |
   | --- | --- |
   | Softcore | `ModernSharedStashSoftCoreV2.d2i` |
   | Hardcore | `ModernSharedStashHardCoreV2.d2i` |

   For a blank stash, leave the matching file absent in a fresh folder. The client writes
   it on the first confirmed save. Heroes of the same mode in that folder share one stash.
   Only one game can use it at a time, even with different heroes. Classic is unaffected.

2. Keep the matching `d2-server.exe` beside `d2r-client.exe`. For a nondefault installation,
   set `D2R_GAME` to the installation directory. Start the 3.4 TCP/IP preset.

   ```powershell
   .\Play-3.4-TCPIP.cmd
   ```

3. Select the character on **Offline**. Keep multiplayer off and choose **Play** for a private,
   single-player game on loopback. **Host** opens a listener on all IPv4 interfaces.
4. With the stash open, **Ctrl-click** an eligible material in your backpack for automatic
   placement in its designated stack. Other backpack items target the selected grid if they fit.
5. Leave normally and wait for character selection before closing. Never edit or sync the
   folder during play. `Hero.d2s.bak` backs up only the hero and can change during the session.
   Keep your own matching backups of both files.

**If you see a save warning**, recent progress may be missing. Stop playing, close the client
and copy the entire folder somewhere safe before retrying. Keep any `.pair` file for recovery.
Retry with the same hero. If recovery fails, use a matching backup of both files in a fresh folder.

### If the character is missing or refused

- The list shows the first eligible file for each name. A second eligible 3.4 save with
  the same name can block Play or Join. Check both [search locations](#local-save-folders) for your mode.
- Use a fully initialized v105 save smaller than 1,048,576 bytes. The 3.4 TCP/IP server requires
  **Reign of the Warlock edition** (`game_version = 3`). This identifies the save edition separately from the character class.
  Classic and Expansion editions (1 and 2) can appear in the list but cannot enter this server.
  Match the game's Hardcore setting and choose an unlocked difficulty. Dead Hardcore characters cannot join.
- The 3.4 preset requires build **95032** and shared stash support on both ends.
  For TCP/IP without shared stash, use `Play.cmd --tcpip --d2r` with the same build on
  both ends (**93847** or **95032**). A profile mismatch stops the connection before upload.
- Check `D2R_GAME` for the client installation. `D2R_GAME_FILES` selects a cache. To configure the local
  server, pass `--server-exe PATH`, `--server-data-dir DIR` and `--server-data d2r` to the client.
  These override `D2R_TCPIP_SERVER_EXE`, `D2R_TCPIP_SERVER_DATA_DIR` and `D2R_TCPIP_SERVER_DATA`
  respectively. The server directory defaults to `D2R_GAME` or the default install location.
  Changing it does not change the client's profile. 3.4 TCP/IP rejects `legacy` data, `--server`,
  `--check` and `--credentials-stdin`.

### Optional standalone host without shared stash

The client starts its local server automatically when the offline window opens. The following
command is shown for reference only. The client controls this process through standard input.

```powershell
.\d2-server.exe serve-control --data-dir "Path to D2R" --data d2r --d2r
```

To test **Join** on the same machine, start a separate Normal softcore game in another terminal.

```powershell
.\d2-server.exe serve-tcpip -ip 127.0.0.1:4000 --d2r --data d2r --data-dir "Path to D2R" --game-name Local
```

Launch `.\Play.cmd --tcpip --d2r`, choose **Join** and enter `127.0.0.1:4000`. Join accepts an IPv4 address or
hostname with an optional port (default 4000). 3.4 TCP/IP servers reject table overrides, `--classic`
and `--d2r-unverified-build`.

## Connect from the command line

Use `Play.cmd` for custom options. Each row gives two alternatives. The direct client
examples require a Windows build with `world` and bypass the package launcher's checks.
For realm commands the services must already be running. Only the Gateway presets
start and stop a private realm for you.

| Mode | Package command | Direct client command |
| --- | --- | --- |
| 1.14d TCP/IP | `.\Play.cmd --tcpip` | `.\d2r-client.exe realm` |
| 3.4 TCP/IP with shared stash | `.\Play.cmd --tcpip --d2r --shared-stash` | `.\d2r-client.exe --d2r --shared-stash realm` |
| 1.14d realm | `.\Play.cmd --server HOST` | `.\d2r-client.exe realm --server HOST` |
| 1.14d Rust gateway | `.\Play.cmd --rust-gateway --server HOST --in-window` | `.\d2r-client.exe --rust-gateway realm --server HOST` |
| 3.4 private realm with shared stash | `.\Play.cmd --rust-gateway --d2r --shared-stash --server 127.0.0.1 --in-window` | `.\d2r-client.exe --rust-gateway --d2r --shared-stash realm --server 127.0.0.1` |

For a Rust gateway, supply exactly one `--server HOST` (DNS name or IPv4, login port 6112).
Use in-window sign-in and omit TCP/IP hosting and console options. Use `--rust-gateway`
only with a compatible gateway supporting the version 1 MCP character acts extension.
The client requests saved acts for character selection. An act observed in the game takes
precedence. With this switch alone the realm still uses 1.14d rules and server-managed
v96 characters. Add `--d2r` only for a matched 3.4 private realm with build **95032**.

Use each rules switch at most once. Without `--rust-gateway`, `--d2r` selects 3.4 TCP/IP
and cannot be combined with `--server`. Run the package checks separately. Direct 3.4
realm sign-in rejects `--check` and `--credentials-stdin`. Selecting `--server-data d2r`
on the client or `--data d2r` on the server alone keeps 1.14d rules, protocol and saves.
Neither option converts characters.
