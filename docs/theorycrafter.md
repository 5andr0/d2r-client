# Theorycrafter

`theorycrafter` is a bundled mod for private local games. It edits items and the hero inside the game, shows
damage numbers and a damage log, and gives the [Assistant](assistant.md) mod tools for all of it.

It is off by default. Turn it on with `Esc` -> **Mods** -> **Theorycrafter** before you host a game.

## Where it works

Only in a local TCP/IP game that this client hosts and that is not public. Joined games and realms are never
changed: the editor opens there to look things up, but every change is refused.

| Part | Where |
| --- | --- |
| Editor and tools | native plugin, `src/mods/theorycrafter/` |
| Game window side (hotkeys, numbers) | `src/presentation/window/theorycrafter.rs` |
| Applied damage | `mods/theorycrafter/server.wasm` in the local game server |

The server part writes each hit to the log of the server process, which the client that hosts the game reads. The
game's wire stays unchanged in every version. In somebody else's game there are no damage numbers.

## The editor

Open it with **Ctrl+Shift+E**, with the **EDIT** button beside the open inventory, or with a right click on an
item that has no use of its own. The hotkey can be changed on the Settings tab, with Ctrl, Shift and Alt.

- **Items**: carried items, bases, uniques, set items and runewords with item classes and a search field. Change
  quality, affixes, sockets, runes, rolls, defense, durability and single stats. The preview shows the finished
  item and compares it with the worn one.
- **Hero**: level, attributes, points, gold and skills; breakpoints; stored builds that you can switch between.
- **Monsters**: life and resistances by difficulty and player count, time to kill, spawn, kill, travel.
- **Damage**: damage per second, by element and monster, biggest hit, and the log.
- **Settings**.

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

## With the assistant

This mod needs the bundled [Assistant](assistant.md) mod and switches it on with itself. It gives the assistant its
tools, so you can say "give me a perfect Shako", "spawn ten cows" or "how much cast rate to the next step?".

These talks start with one click:

| Button | Where |
| --- | --- |
| Check my hero | Hero tab, Assistant |
| Plan a build, Find an upgrade | Hero tab, Assistant; you finish the sentence |
| Ask the assistant to explain my damage | Damage tab, Assistant |
| Ask the assistant about it | Items tab, for the chosen item |

Tools, all with `theorycrafter_` in front: `search`, `lookup`, `table_rows`, `monster`, `experience`, `breakpoints`,
`time_to_kill`, `hero_status`, `hero_items`, `preview_item`, `create_item`, `modify_item`, `copy_item`,
`delete_item`, `edit_hero`, `builds`, `pending_changes`, `spawn_monsters`, `kill_monsters`, `nearby_monsters`,
`hero_command`, `travel`, `damage_report`.
