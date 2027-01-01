# Theorycrafter

`theorycrafter` is a bundled mod for private local games. It edits items and the hero inside the game, shows
damage numbers and a damage log, and connects Codex or Claude to the running game by voice or chat.

It is off by default. Turn it on with `Esc` -> **Mods** -> **Theorycrafter** before you host a game.

## Where it works

Only in a local TCP/IP game that this client hosts and that is not public. Joined games and realms are never
changed: the editor opens there to look things up, but every change is refused.

| Part | Where |
| --- | --- |
| Editor, tools, MCP server, assistant | native plugin, `src/mods/theorycrafter/` |
| Game window side (hotkeys, numbers, chat lines) | `src/presentation/window/theorycrafter.rs` |
| Applied damage | `mods/theorycrafter/server.wasm` in the local game server |

The server part writes each hit to the log of the server process, which the client that hosts the game reads. The
game's wire stays unchanged in every version. In somebody else's game there are no damage numbers.

## The editor

Open it with **Ctrl+Shift+E**, with the **EDIT** button beside the open inventory, or with a right click on an
item that has no use of its own. Both hotkeys can be changed on the Settings tab, with Ctrl, Shift and Alt.

- **Items**: carried items, bases, uniques, set items and runewords with item classes and a search field. Change
  quality, affixes, sockets, runes, rolls, defense, durability and single stats. The preview shows the finished
  item and compares it with the worn one.
- **Hero**: level, attributes, points, gold and skills; breakpoints; stored builds that you can switch between.
- **Monsters**: life and resistances by difficulty and player count, time to kill, spawn, kill, travel.
- **Damage**: damage per second, by element and monster, biggest hit, and the log.
- **Assistant** and **Settings**.

### When a change arrives

The game server owns a running character. Simple items (base and quality) drop beside the hero at once, and so do
monsters and commands such as healing. Exact items and hero values wait in a list. **Apply: save and leave** ends
the game; the changes are written when you enter it again. The client first copies the save to
`<name>.d2s.edited.<time>.bak`. If one change fails, the others are still applied and the chat names the reason.

### Limits of the save formats

Each save format stores a value in a fixed number of bits. The editor takes every limit from the tables of that
format and refuses larger values instead of cutting them off. Some examples:

| Value | 1.14d save | 3.4 save |
| --- | --- | --- |
| One resistance on an item | 205 | 311 |
| Strength, dexterity, vitality, energy | 1023 | 1023 |

A 1.14d character needs the tables of your own classic installation. The client finds it in the registry or takes
its folder from `D2R_CLASSIC_DIR`. Characters without the expansion get no expansion items.

## The assistant

Type a line that starts with `?` in the game chat, use the Assistant tab, or hold **Ctrl+Shift+T** and speak. It
answers questions from the installed tables and can act: "give me a perfect Shako", "spawn ten cows", "how much
cast rate to the next step?".

It runs the command line program you already use, with your subscription login:

| | Codex | Claude |
| --- | --- | --- |
| Program | `codex` (`codex app-server`) | `claude` |
| Login | `codex login` | `claude` -> `/login` |
| Text | yes | yes |
| Voice | Codex or Whisper writes down the words | Codex or Whisper writes down the words, Claude answers |

API keys in the environment are not passed on unless you allow it in the settings. The assistant gets the mod's
tools and nothing else: no shell, no files, none of your own MCP servers.

## Voice

Hold **Ctrl+Shift+T** and speak. The words appear in the middle of the screen. Names of items, monsters, skills and
areas that were misheard are put right from the installed tables and shown in gold, with the heard wording below.
The Voice tab chooses who writes down the words:

| Choice | Words appear | Needs |
| --- | --- | --- |
| Codex, while you speak (default on Windows) | about half a second behind your voice | Windows, a Codex login |
| Codex, after you speak | after you let go of the key | Windows or macOS, a Codex login |
| Whisper on this computer | with a fast processor or graphics card while you speak, else after it | the downloads below |

The first choice uses the realtime connection of `codex app-server`, which Codex marks as experimental. If it
fails, the recording is sent the second way and a note says so. Whisper keeps your voice on your computer. The
written words still go to the assistant you chose.

More options on the same tab:

- **Show me the words before they are sent**: change them, then Enter sends and Escape drops them.
- **Put misheard game names right**: switch it off to send exactly what was heard.
- **Try it**: while the Voice tab is open, spoken words are shown and not sent.

### Whisper downloads

Nothing is downloaded until you click Download. Each file is checked against its known SHA-256. Programs come from
the [whisper.cpp releases](https://github.com/ggml-org/whisper.cpp/releases/tag/b5907) (MIT licence), models from
[ggerganov/whisper.cpp](https://huggingface.co/ggerganov/whisper.cpp) on Hugging Face.

| Program | Download | On the disk |
| --- | --- | --- |
| Processor | 9.2 MB | 23 MB |
| NVIDIA graphics card, with NVIDIA's CUDA files | 736 MB | 1.3 GB |

| Model | Download |
| --- | --- |
| Tiny | 78 MB |
| Base | 148 MB |
| Small, compressed | 190 MB |
| Small | 488 MB |
| Medium, compressed | 539 MB |
| Large turbo, compressed | 574 MB |
| Large turbo, less compressed | 874 MB |
| Large turbo | 1.6 GB |
| Large | 3.1 GB |

There is no official build for AMD or Intel graphics cards. Choose "My own" and enter the path of a
`whisper-server` you built, for example with Vulkan.

**Other models**: enter `owner/repository`, a Hugging Face link or the path of a `.bin` file in the ggml format of
whisper.cpp. Models that ask for a login need a Hugging Face token. It is stored encrypted for your Windows account
and sent only to `huggingface.co`.

### Claude Desktop's Quick write

Claude Desktop can [type what you say into any program](https://claude.com/changelog/dictate-with-quick-write).
The mod cannot start it or read from it. If the words end up on the clipboard, paste them on the Assistant tab with
Ctrl+V. "Copy game names" on the Voice tab copies names for its list of words to recognize.

## The MCP server

The assistant reaches the game through an MCP server on `127.0.0.1` with a random port and a token. To connect
another program, set a port on the Settings tab. The same tab shows the address; the token is in
`mcp-token.txt` in the mod's settings directory.

Tools: `search`, `lookup`, `table_rows`, `monster`, `experience`, `breakpoints`, `time_to_kill`, `hero_status`,
`hero_items`, `preview_item`, `create_item`, `modify_item`, `copy_item`, `delete_item`, `edit_hero`, `builds`,
`pending_changes`, `spawn_monsters`, `kill_monsters`, `nearby_monsters`, `hero_command`, `travel`,
`damage_report`.
