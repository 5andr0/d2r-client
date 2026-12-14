# Loot filters

> **Note:** The in-game **Loot Filter** panel edits native `.fltr` show/hide profiles and does not yet expose all advanced loot-filter settings. All advanced features — label colors, renames, local chat alerts, glow pillars and drop bursts, weighted rules, stat predicates and custom drop sounds — work right now when supplied externally through `item.filter` (compatible with the **PlugY LootFilter** plugin config format and **BH** `ItemDisplay` syntax) and/or `advanced.json` in your settings folder.

Press **Esc** in game and choose **Loot Filter**, or press **L** while the pause menu is open. Release the mouse buttons first and use L without modifiers. On first use, both filter switches are off.

In **Options > Controls**, assign **Loot Filter Screen** to open the panel during play and **Show Items (Unfiltered)** to reveal hidden drops for picking. Click a Key 1 or Key 2 cell, then press the desired key or mouse button. Esc cancels a pending assignment. Click **Apply** to keep changes or **Discard** to revert them. Backslash works as a fallback only when both unfiltered slots are empty and the key is free.

In **Options > Gameplay**, **Show Items (Unfiltered)** has its own Hold, Toggle and Timed modes. It defaults to Hold. Ordinary **Show Items** still respects the filter. **Show Item Level** defaults on and adds a tooltip line. If the level is unavailable, the line reads **Unknown**. Changing this display option does not change the facts used by filter rules.

## Set up a profile

1. Click **+** beside the profile selector, enter a unique name of up to 14 characters and confirm. To import instead, copy the complete JSON text of one native `.fltr` profile to the clipboard. Click the download icon or choose **Import** in the profile menu and confirm. The panel reads the clipboard when you confirm. It selects the imported profile and keeps the previous named profile in the selector. Import leaves both enable switches unchanged.
2. Choose **New Rule**. New rules start enabled with **Show** selected. Click the name field to edit it (up to 32 characters). Choose **Show** or **Hide**, then select criteria on **Equipment**, **Items** or both. Expand a category with its arrow. A dash means some items are selected. Clicking that checkbox selects the whole branch.
3. Click the **back arrow** with a nonblank rule name to apply the draft. Esc or the close button cancels it. Use a rule's menu to edit, rename, copy or delete it. Copying to the current profile inserts a duplicate below the original. Copying to another profile appends the rule there without switching profiles.
4. Check **loot.fltr** in the footer to apply the selected native profile. Click **Save** and look for **Saved**. Changes take effect before saving, but closing the panel does not save them.
5. Click the profile name to switch profiles. Save to keep the selection across restarts. **Export** copies only the active native profile to the clipboard. Paste it into a text file to share it.

The same limits apply when renaming profiles and rules. If an imported rule has a name longer than 32 characters, opening it leaves the name intact. Use Backspace to shorten it to fewer than 32 characters before typing more.

If import reports **Profile name already exists**, change the top-level `name` in the copied text. The check ignores ASCII case and includes the active profile. An empty name becomes `Imported`. A failed import keeps the active profile.

## Native matching and exchange

Items start visible. An enabled **Hide** needs a confirmed match. A matching **Show** protects the item regardless of rule order. A **Show** that could match but lacks necessary data also protects it. Moving a rule changes its position in the list without changing this priority.

- On **Equipment**, selecting multiple rarities allows any one of them. The same applies to quality tiers. A drop must satisfy every group you use, including any base selection. **Ethereal / Socketed** adds a separate requirement that the item be ethereal or have at least one socket.
- On **Items**, the gold checkbox enables a strict threshold. **Hide** matches piles below the value and **Show** matches piles above it. Neither matches equality. The slider covers 0 to 50,000. Imported higher values are preserved until the slider changes.
- A rule with no criteria matches nothing. The equipment and miscellaneous selections apply to their respective kinds of drops.

A native profile is an object with `name` and a `rules` array. Each rule requires `name`, `enabled` (boolean), `ruleType` (`"show"` or `"hide"`) and `filterEtherealSocketed` (boolean). Omit unused selectors. Unknown fields and explicit nulls are rejected.

| Optional field | Value |
| --- | --- |
| `equipmentRarity` | Array of `lowQuality`, `normal`, `hiQuality`, `magic`, `rare`, `unique` or `set` |
| `equipmentQuality` | Array of `normal`, `exceptional` or `elite` |
| `equipmentCategory`, `itemCategory` | Arrays of category identifiers |
| `equipmentItemCode`, `itemCode` | Arrays of base item codes |
| `goldFilterValue` | Integer from 0 to 4,294,967,295 |

Native selectors match case exactly. Prefer either categories or codes for a given tab. If both lists are present and disagree about a drop, the client treats that part of the match as unknown. Editing the item selection on a tab converts recognized categories there to individual codes. Changing only the rule name or Show/Hide choice preserves the selectors.

## Files and reload

In Windows Explorer, paste `%USERPROFILE%\.d2r-client` into the address bar. A nonempty `D2R_SETTINGS_DIR` overrides this location. Use an absolute local drive path without junctions or symbolic links. If migration failed at startup, that session can still use `%LOCALAPPDATA%\D2RES`. To locate the active folder, check where Save wrote `loot-settings.json`.

| File | Contents | Written by Save |
| --- | --- | --- |
| `loot.fltr` | Active native profile | Yes |
| `loot-settings.json` | Alternate profiles and both enable switches | Yes |
| `item.filter` | One PlugY LootFilter or BH `ItemDisplay` text filter | No |
| `advanced.json` | Optional JSON rules | No |
| `*.wav`, `*.flac` | Optional custom drop sound files referenced by filter rules | No |

To try an example, check **advanced.json** in the footer and **Save** first. This switch applies **both** external files independently of the native checkbox. The external files are shared across profiles. Write the example as UTF-8 without a BOM under the exact filename shown. Check that your editor did not append `.txt`. Choose **Reload** and confirm. Look for **Reloaded**, then check a new drop. You can use either file alone.

**A successful Reload replaces all unsaved edits**, including switch changes. Reload reads all four files even when a switch is off. A missing file uses its default. Cancelling Reload or encountering a load error leaves your current settings intact. If startup loading fails, both switches start off. Fix the problem and reload before editing existing files.

### When Save or Reload stops

If a warning shows `...\` before a filename, the panel has shortened the folder path. Look for that file in the active settings folder described above.

- **Loot files changed.** Save checks the active profile file, alternate profiles and both switches against the last successful load or save. Even reformatting `loot.fltr` can trigger this warning. Your edits stay in the panel. Before reloading, select each edited profile and use **Export** to copy it into a separate text file. Record the intended active profile, deletions and switch positions separately. Reload, reconcile your edits with the disk versions, then save again.
- **Duplicate profile name.** Existing duplicates can load. Give each profile a unique name before saving. Names that differ only in ASCII capitalization count as duplicates.
- **Loot save in progress.** Wait for the other save to finish before retrying Reload. If the warning persists, check for another running client before inspecting `loot-settings.lock`.
- **Read-only loot file.** Save checks both destination files even for a switch change. Check the named file's attributes and your permission to create and rename files in the folder. The read-only attribute alone still allows Reload.
- **Restore failed.** The client could not put an earlier file back after a failed save. If the warning lists both `loot-settings.json.previous` and `loot.fltr.previous`, preserve both and follow [Interrupted saves](#interrupted-saves) below.

### Interrupted saves

A leftover `loot-settings.first-save`, `loot.fltr.previous` or `loot-settings.json.previous` blocks Save and Reload. A valid first-save marker means there was no active profile file when the save began. Settings may already have existed. The marker alone cannot tell you whether both files were written. **Saved, but review .previous files** means both files were committed but cleanup failed. The panel may still show **Unsaved**.

Preserve your edits, close all clients and back up the entire settings folder. If the marker is invalid or inaccessible, investigate before moving anything. Otherwise compare the current files with any earlier versions. Choose a consistent pair. A switch-only save may have left the active profile unchanged, and an earlier state may have had only one file or neither. If you cannot establish a consistent state, keep the backup and recovery files in place. Once verified, move the leftover recovery files outside the settings folder, reopen the client and check the active profile, alternates and both switches.

## Two alternatives for item.filter

The client supports existing **PlugY LootFilter** (`d2lootfilter`) configuration files as well as **BH** `.cfg` `ItemDisplay` filters. Use one syntax per file. A line beginning with `ItemDisplay` followed by `[` selects the BH reader for the entire file. Indentation and whitespace before the bracket are allowed. With no such line, the client uses the PlugY LootFilter reader. A BH parse error does not trigger a retry as PlugY. Both readers support a subset of their respective formats. The examples below show items with at least four confirmed sockets, color the name gold and the count blue, and request a glow and a rune cue on a fresh drop.

### PlugY LootFilter format (`d2lootfilter` by dschu012)

```text
Show
    Sockets >= 4
    SetName {Gold}{Name} {Blue}[{Sockets}]
    ChatNotify True
    Sound item_rune
    Glow True
```

Use `#` for comments. Conditions in a block must all match. A match stops processing unless the block ends with `Continue`. `ChatNotify` requests a local alert. `Sound` and `Glow` are client extensions. Minimap icons, background, border, inventory colors and description changes are not rendered. Defense uses the displayed total for identified armor when all contributions are known. Price is unavailable.

PlugY uses `Rarity` for grades such as `inferior`, `normal`, `superior` and `rare`. Use `Quality` for `normal`, `exceptional` or `elite`. `Type` matches a base name, `Class` matches an item type and `Code` matches a three-character item code.

### BH ItemDisplay

```text
ItemDisplay[SOCK>=4]: %GOLD%%NAME% %BLUE%[%SOCKETS%]%NOTIFY%%SOUND-item_rune%%GLOW%
```

Keep the rule on one line. Use `//` for comments. Each token has its own opening and closing percent signs. An empty action after the colon means Hide. Use `%CONTINUE%` to keep matching. A later Hide can override a continued rename. `%MAP%` protects a matching item from a later BH Hide and requests a local alert without drawing an automap marker. `NORM`, `EXC` and `ELT` test the equipment tier. `NMAG` includes inferior, normal and superior items. `%SOUND-item_rune%` and `%GLOW%` are client extensions. Unrelated `BH.cfg` settings (such as `Missile Color[...]`, `Monster Color[...]` and `Skill Warning[...]`) are ignored.

## Combining files

JSON takes priority separately for visibility, name, alert, sound and starting color. For example, a JSON rule with only a sound keeps the matching text filter's label. Either file can request glow. JSON `"glow": false` cannot cancel a glow requested by the text filter. If neither supplies visibility, the enabled native profile decides. With no native filter, the item stays visible.

Missing data can affect that fallback. A possible PlugY Show can protect a drop from a native Hide even if no PlugY block definitely matches. In BH, a possible Show that would stop processing or uses `%MAP%` can protect a drop when a later BH Hide matches. The uncertain rule does not supply a label, alert or sound. An explicit matching JSON `show` still takes priority.

## JSON extensions in advanced.json

Use one complete JSON object per file. To disable only the JSON rules, use `{"rules":[]}`. Rules run in file order. **The first matching rule wins.** All conditions in its required `when` object must pass. Use `"when": {}` for an explicit catch-all. Put specific rules first.

```json
{
  "rules": [
    {
      "when": {"sockets": {"gte": 4}, "quality": "normal"},
      "name": "%name [%sockets]",
      "alert": "Dropped %name with %sockets sockets",
      "show": true
    },
    {
      "when": {"ethereal": true, "stats": {"39": {"gte": 20}}},
      "name": "%name (%code) [39 = %stat:39]",
      "alert": "Ethereal %name"
    },
    {
      "when": {"code": "gld", "gold": {"lt": 500}},
      "show": false
    }
  ]
}
```

A normal item with four sockets uses the first rule even if it also meets the second. The last rule hides small gold piles only when the amount is known.

### JSON conditions

| Field | Accepted value |
| --- | --- |
| `code` | Item code, for example `"gld"` |
| `category` | Any confirmed category, including an ancestor |
| `quality` | Rarity, using the `equipmentRarity` values above. Use `"lowQuality"` for inferior and `"hiQuality"` for superior |
| `tier` | Equipment tier, one of `"normal"`, `"exceptional"` or `"elite"` |
| `ethereal`, `identified`, `equipment` | JSON `true` or `false` |
| `level`, `sockets`, `gold` | Item level, total socket count or gold amount |
| `stats` | Object keyed by decimal native stat ID (0–65535), each with a numeric condition |

Text matches exactly, ignoring ASCII case. Numeric conditions accept a signed 64-bit integer for equality or a nonempty object using `eq`, `ne`, `lt`, `lte`, `gt` and `gte`. Combine bounds as in `"level": {"gte": 20, "lt": 40}`. Every listed stat must match. Use each JSON key once.

Only confirmed item data participates. Crafted and tempered items have no resolved rarity. Some equipment categories have no tier. The client supplies numeric stats only for identified items and only when it can resolve a single confirmed value. Missing values fail even `false`, zero and `ne` tests. For example, an unavailable stat 39 does not count as zero.

### JSON actions

Supply at least one action. `show` overrides visibility with a boolean. `name` replaces the ground label and `alert` supplies notification text. Omitted actions have no effect. A rule can also specify a sound, glow or color on its own.

- `sound` selects either an installed `sounds.txt` row such as `item_gold` (1–128 ASCII letters, digits or underscores; only the keys listed below play) or a custom `.wav` / `.flac` filename placed directly in the loot filter config folder (such as `"high_rune.wav"`). Directory paths, traversal (`..`), drive letters, symlinks/junctions and template substitutions are rejected.
- `glow` requests a highlight when true. It defaults to false.
- `color` sets the starting label color. Choose `white`, `red`, `green`, `blue`, `gold`, `gray` (or `grey`), `orange`, `yellow`, `black`, `tan`, `darkgreen` (or `dark_green`) or `purple`. Names are case-insensitive.

In JSON, **`%gold` always inserts the confirmed pile amount** in both `name` and `alert`, regardless of capitalization. For a pile of 202, `"name": "Stack %gold"` displays `Stack 202`. If the amount is unknown, the client omits that template.

Use `"color": "gold"` for a gold label or `%color:gold` to switch to gold within a name. For example, `"name": "%blue[Stack] %color:gold%gold"` displays a blue tag followed by the amount in gold. BH `%GOLD%` and PlugY `{Gold}` still select the color.

In `name`, use `%color:` followed by a color name. Other colors also accept short forms such as `%red` and `%blue`. Color tokens are unavailable in `alert`. This example starts the label in gold, switches to red for the original name and uses blue for the socket count.

```json
{
  "rules": [
    {
      "when": {"sockets": {"gte": 4}},
      "color": "gold",
      "name": "[Drop] %red%name %blue[%sockets]",
      "glow": true,
      "sound": "item_gold"
    }
  ]
}
```

To tint a label without renaming it, set `color` and omit `name`. This preserves the normal amount and multiline formatting when no other filter supplies a replacement. A JSON or BH rename containing only color codes and whitespace leaves the previous label in place. In BH, include `%NAME%` after the color to tint the name. PlugY requires visible content in SetName, such as `{Red}{Name}`.

Both JSON templates read the original item. Use lowercase field tokens except for the special case of `%gold`. Use `%name`, `%code`, `%quality`, `%tier`, `%ethereal`, `%identified`, `%equipment`, `%level`, `%sockets`, `%gold` or a numeric stat such as `%stat:39`. Write `%%` for a literal percent. Separate tokens from following letters, digits or underscores with punctuation or a space. Substituted text is never interpreted again. If a value is missing or the result exceeds the text limit, only that action is omitted. Matching still stops.

Each JSON name or alert template and its expansion is limited to 512 UTF-8 bytes. Text must be nonblank and contain no control characters. Unknown fields, unsupported placeholders and invalid comparisons reject the script.

The starting color counts toward the 512-byte limit for a replacement label, including one from BH or PlugY. If the JSON replacement is too long, the client tries the matching text filter's replacement. If neither fits, the starting color still applies to the normally formatted label.

### Weighted PlugY conditions

A matching block can add to a running total for one drop. Use `Continue` to test that total in another block.

```text
Show
    Weight Stat(1) * 2
    Weight Stat(7)
    Continue
Show
    HasWeight >= 10
    ChatNotify True
```

The total starts at zero. Missing values or arithmetic overflow make the total unknown. Use separate Weight lines for sums. A line supports a scalar stat or a flat Min, MinIn or Max of up to 16 inputs, with an optional signed integer multiplier.

## Alerts, sound and glow

Only fresh drops trigger notifications and sounds. The client keeps up to four alerts for five seconds and queues up to four sound requests per update. Repeated keys in the same batch play once. A hidden drop can still request an alert or sound.

**Glow** marks a visible item with a pillar of light while it stays on the ground and matches the filter. When a matching item first drops, the arrival flash/burst and the persistent light pillar start together immediately on drop flight and continue seamlessly through landing until the item is picked up. This happens automatically with `"glow": true`, PlugY `Glow True` or BH `%GLOW%`. Both effects require a ground item the client can render.

Joining a game, reloading filters or switching profiles can reveal a pillar on an existing item. The same applies if its quality or other details arrive late. None of these events triggers an arrival burst, filter alert or filter sound. Dropping a held item or retrying a refused pickup also skips these cues.

To highlight unique items, use this complete example in `advanced.json`. It keeps matching items visible even if a native rule hides them.

```json
{
  "rules": [
    {"when": {"quality": "unique"}, "show": true, "glow": true}
  ]
}
```

If you already have JSON rules, insert the rule before any broader match in the existing `rules` array. Check **advanced.json** in the footer and **Save** any panel edits before choosing **Reload**. Confirm and look for **Reloaded**. To see the arrival burst, look for a fresh drop that the client can immediately identify as unique.

### Built-in sound keys

Use any of these installed one-shot `sounds.txt` keys in `advanced.json`, PlugY `item.filter` or BH `item.filter`. Playback ignores case.

- `item_gold`, `item_rune`, `item_gem`, `item_ring`, `item_amulet`, `item_charm`, `item_potion`, `item_scroll`
- `cursor_select`, `cursor_identify_item`, `cursor_questdone`

An unlisted bare identifier can pass syntax checks but produces no cue. If a listed sound is silent, check that UI sounds and game audio are enabled and test with a new matching drop.

### Custom sound files

You can also play your own `.wav` (PCM RIFF/WAVE) or `.flac` audio files on matching drops. Place the audio files directly inside the **same folder as your loot filter config files** (`%USERPROFILE%\.d2r-client`, or your `D2R_SETTINGS_DIR` override) — next to `loot.fltr`, `item.filter` and `advanced.json`.

Filename rules:

- Plain filename only, 1–128 ASCII characters using letters, digits, `.`, `_` and `-` (for example `high_rune.wav` or `drop-alert.flac`).
- Allowed extensions: `.wav` and `.flac` (case-insensitive).
- Subdirectories, path separators (`/` or `\`), `..`, drive letters (`:`), leading dots, Windows reserved device names, symlinks/junctions and files over 16 MiB are rejected.
- Decoded clips are cached in memory and refreshed automatically if the file changes on disk. Missing or corrupt files log once and are skipped safely without crashing or hitching the renderer.

Examples across all three external formats:

- `advanced.json`:

```json
{
  "rules": [
    {"when": {"code": "r30"}, "show": true, "glow": true, "sound": "high_rune.wav"}
  ]
}
```

- PlugY `item.filter`:

```text
Show
    Code r30
    Glow True
    Sound high_rune.wav
```

- BH `item.filter`:

```text
ItemDisplay[r30]: %RED%%NAME%%GLOW%%SOUND-high_rune.wav%
```

## 1.14d vs D2R 3.4 item codes

All classic Diablo II 1.14d three-letter item codes are preserved unchanged in Diablo II: Resurrected 3.4 (build `95032`): zero codes were renamed or removed across `weapons.txt` (306 codes), `armor.txt` (202 classic codes) and `misc.txt` (151 classic codes). Existing 1.14d PlugY and BH filters therefore match classic bases identically in both 1.14d and 3.4 sessions.

D2R 3.4 adds new three-letter codes (no new weapons):

- **`armor.txt` (+15):** Warlock grimoires `wa1`–`waf` (item type `grim`, Normal/Exceptional/Elite tiers).
- **`misc.txt` (+18):** Worldstone Shards `xa1`–`xa5`, Uber Ancient Summon Materials `ua1`–`ua5`, Uber Ancient Upgrade Materials `um1`–`um6`, Colossal Jewel `cjw` (item type `cjwl`), and Crafted Sunder Charm `cs2` (item type `csch`; the six original Sunder Charms reuse the classic Grand Charm code `cm3`).

The client resolves item codes, item types and UI categories dynamically from the active session's tables, so both 1.14d and D2R 3.4 codes work in native `.fltr`, `advanced.json`, PlugY `item.filter` and BH `item.filter`.

## File limits

| Format | Maximum size | Other limits |
| --- | --- | --- |
| Native `loot.fltr` | 1 MiB | 1,024 rules and 16,384 selection values |
| `loot-settings.json` | 1 MiB | Includes all alternate profiles |
| PlugY-style | 256 KiB | 1,024 blocks, 8,192 directives, 2,048 bytes per directive, 64 conditions and 16 actions per rule, 1,024 Weight actions after style expansion |
| BH | 512 KiB | 4,096 rules, 4,096 bytes per rule line |
| JSON extensions | 128 KiB | 256 rules, 32 stat conditions per rule |
| Custom sound files | 16 MiB | Plain `.wav` / `.flac` filename in the loot config folder (up to 60 s decoded at 48 kHz) |

These readers interpret data only. They do not run plugin code. Unsupported directives can reject the entire file. When adapting a larger filter, start with one matching rule and reload after each addition.

## Credits & Thanks

A huge thank you to **dschu012**, author of the PlugY LootFilter plugin ([d2lootfilter](https://github.com/dschu012/d2lootfilter), MIT), whose clear, expressive filter syntax and documentation inspired our PlugY `item.filter` support and made decades of community loot filters usable here.

Thank you as well to the **BH / slashdiablo-maphack** contributors for documenting the `ItemDisplay` format, and to the wider **Diablo II modding community** (including The Phrozen Keep) for keeping item tables, filter conventions and game knowledge open and well documented.
