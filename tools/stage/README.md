# Offline effect stage (fx-stage)

Records monsters, objects, players and their modes and skills **without a login and without a game server**, through
the connected client's own path, as a labelled video (1920x1080 unless the scene sets `resolution`).

How it works: `d2r-client stage SCENE.json --out DIR` starts the stand-in 1.14d game server, the separate dev tool
`d2r-stage-server` (`tools/d2r-stage-server/`, its own workspace; see its README), on free loopback ports and waits
for its listening line. The client connects a control channel to it (ready, recorded frames, arm, hero steps,
verdict, close) and then its normal game session. The tool writes the scene as 1.14d server messages, encoded with
the d2-gs crate (`tools/d2r-stage-server/src/wire.rs`). d2r-client.exe holds only the client side
(`src/offline_stage.rs`, `src/offline_stage/link.rs`) and no d2-gs server code:

| Scene item | Server message |
| --- | --- |
| level, seed, hero | 0x03 load act, 0x07 one room of the level, 0x59 the hero, 0x04 load complete |
| monster | 0xAC (spawn mode DT, NU, S1, S2 or DD in the bitstream; other modes follow as 0x69) |
| monster `mode` step | 0x69 with the 1.14d action code of the mode (DT and DD carry `dir`) |
| object, `object_mode` step | 0x51 (mode, interaction byte), 0x0E (message 3) |
| other player | 0x59, then 0x20 level (a 1.14d server sends other players' stats; the client keeps their states only then) |
| `skill` step of a monster or player | 0x4C on a unit (`target`), 0x4D at a point (`point`, else the caster's own point) |
| `skill` step of the hero | 0x94 skill list at the join, 0x23 right hand 8 frames ahead, then the window's own right-hand cast |
| `walk` / `run` step | 0x67 (monster), 0x0F (player); the hero: the window's own move request |
| `teleport` step | 0x15 reassign (monster, player or hero) |
| `state` step (`"on": false` ends it) | 0xA8 with an empty stat list, 0xA9 |
| `portal_owner`, `remove` steps | 0x82 (owner = the hero), 0x0A |

The window, world host, unit feed and cast presentation are the ones a game uses. The stage changes only three
things, inside `offline_stage` hooks: the world runs on a fixed frame time of 1/fps, every recorded frame is dumped, and
the play loop runs the hero's steps as the window's own actions (a cast through the `casts` guard and local
presentation, as a mouse press; a walk through the movement lane). Because of the fixed frame time, the video plays
at real speed however long a frame takes to draw.

## Run

Build the client with the feature `world` and the stand-in server (`tools/d2r-stage-server`, see its README). Put
`d2r-stage-server.exe` next to `d2r-client.exe` or pass `--stage-server EXE`, then run one scene:

```
d2r-client stage tools/stage/scenes/nihlathak-death.json --out <dir> [--hud]
```

A run writes the following:

- `<dir>/frames/f00000.png ...`: the raw frames;
- `<dir>/stage.json`: the index (labels, timeline, notes), written by the tool;
- `<dir>/stage-names.json`: the table names the client hands to the tool;
- `<dir>/sound.wav`: the sound of the recorded frames (48 kHz stereo).

Encode the frames and the sound into a video with any encoder (for example ffmpeg), using the labels of `stage.json`.

Sound: a stage run opens no audio device (`D2R_AUDIO_OFFLINE=48000`). Each world frame renders 1/fps of the
client's own mixer (the device callback's render), so the sound runs on the video's clock and every voice the client
starts (skills, monsters, objects, ambience, music) is in `sound.wav` where its frame is.

The `stage` verb needs the feature `world`. It sets `D2R_WINDOW_SIZE` (1920x1080, or the scene's `resolution`),
`D2R_CLIENT_FRAME_DUMP_DIR` (a borderless window at exactly that size) and `D2R_CLIENT_HUD=0`, unless they are already set. Use `--hud` or
`"hud": true` to keep the text HUD.

## Scene format (`"stage": 1`)

```json
{
  "stage": 1,
  "name": "nihlathak-death",
  "title": "Nihlathak death",
  "level": 111, "act": 4, "seed": 318832641, "difficulty": 0,
  "anchor": [x, y],
  "fps": 30, "resolution": [1920, 1080], "duration_ms": 8000, "preroll_ms": 4000, "lead_frames": 2, "hud": false, "ui": false,
  "hero": {"class": "barbarian", "name": "Stage", "at": [-4, 3]},
  "units": [
    {"id": "nihlathak", "monster": 526, "at": [3, -1], "mode": "NU", "dir": 8},
    {"id": "portal", "object": 59, "at": [3, -2], "mode": "OP", "interact": 1, "spawn_ms": 1000},
    {"id": "necro", "player": "necromancer", "name": "Necro", "at": [-5, 3]}
  ],
  "timeline": [
    {"at_ms": 1500, "unit": "nihlathak", "mode": "DT"},
    {"at_ms": 1000, "unit": "portal", "portal_owner": true},
    {"at_ms": 3500, "unit": "necro", "skill": 74, "level": 20, "target": "corpse"},
    {"at_ms": 6000, "unit": "hero", "skill": 149, "level": 20},
    {"at_ms": 6400, "unit": "hero", "state": 32},
    {"at_ms": 7000, "unit": "hero", "run": [4, 2]},
    {"at_ms": 7000, "unit": "necro", "teleport": [-8, 0]},
    {"at_ms": 7500, "unit": "hero", "state": 32, "on": false}
  ],
  "labels": [{"text": "shown the whole video"}, {"from_ms": 1500, "to_ms": 3000, "text": "shown 1.5-3.0 s"}]
}
```

- `level` is the levels.txt Id. `act` (0..4) defaults to the level's installed levels.txt row. `seed` defaults to
  0x13110001.
- `anchor` is the absolute subtile that unit offsets count from. By default it is the centre of the level
  rectangle that the installed generator gives for the seed. Every `at` is a subtile offset from the anchor.
- `monster`, `object` and `skill` take a table row number (monstats `*hcIdx`, objects `*ID`, skills `*Id`) or a
  name (monstats `Id`, objects `Class`, else the first row of a `Name`, skills `skill`). The shipped scenes use numbers so that the CPU test can check
  them without the game tables.
- Monster modes are DT NU WL GH A1 A2 BL SC S1 S2 S3 S4 DD KB SQ RN. Object modes are NU OP ON S1 S2 S3 S4 S5.
- A unit with `spawn_ms` > 0 appears at that time. Monster kinds that appear later are loaded during the preroll:
  a copy stands out of view and is removed before frame 0.
- `resolution` is `[width, height]`, even numbers from 320x240 to 7680x4320.
- `ui: true` takes each frame from the swap image after the UI pass (`frame_dump` `-ui` dumps), so object labels,
  hover titles and the game panels are in the video; `false` (default) records the world image alone. `hud` is the
  client's diagnostic text HUD, not the game UI: keep it off in approval videos.
- A timeline step names its `unit` (or `hero`) and exactly one of `mode`, `object_mode`, `skill`, `walk`, `run`,
  `teleport`, `state`, `hover`, `portal_owner` or `remove`. `walk`, `run` and `teleport` take a point (an offset from the
  anchor). `state` takes a states.txt row number; `"on": false` ends the state.
- `"hover": true` on an object rests the scripted pointer on it (label, highlight, tooltip), as the shrine and
  dungeon test drivers do; `false` clears it. Portals, shrines, wells, Cairn Stones and quest objects are keyed by the
  portal pick layer, doors and containers by the door layer. An object is only offered while objects.txt marks it
  `Selectable` in its current mode, and its label needs its name: a shrine needs its `interact` byte (the shrines.txt
  row), a portal its owner. `Fountain5` and the other SubClass 32 pools are not offered. The label is UI: give the
  scene `"ui": true`.
- Each server step is sent `lead_frames` before its frame, because the window shows server state one or two frames
  late. The hero's casts and walks are the window's own input and happen at their frame.
- The hero's casts need 400 ms between them (each needs its right hand confirmed first). The scene's hero skills are
  sent as its skill list (0x94) at the hero's highest scene level.
- Keys that start with `#` are comments. Any other unknown key is an error.
- `"#env": {"D2R_NAME": "value"}` (a comment to the client) names the D2R_* switches (string values) the runner
  sets for this scene's client only. Two copies of a scene, one with the off switch, give a before/after pair from
  one build.

## Limits

- No stats or items are sent: the hero and other players wear nothing, and the HUD has no confirmed values. Hero
  skills that need a weapon are refused by the client's own guard (`casts: ... not sent: WeaponEquipment`).
- The hero's casts go through the window's cast path. The client draws the local hero's casts from its own input,
  never from the server's echo (GPU result of fx-stage run 2), so the stage sends no echo; what the server would send
  as a consequence (the BO state, missiles, hits, the aura state) is a separate scene step (`state`, another unit's
  `skill`).
- Nothing answers the client's commands. A hero walk is drawn by the movement prediction alone; the confirmed
  position stays at the start until a `teleport` step. There is no free camera: the camera follows the hero.
- The world draws on the fixed frame time. Client logic that runs on the wall clock (network-thread timers) runs at
  wall speed while frames are dumped. Effects that depend on it can look slower or faster in the video than in a game.
- The stage shows what the client presents for these messages, exactly as in a game. A message that a real server
  sends alongside them, but that the scene does not give, is missing.
- Each scene is its own client process and GPU hold.
- Sound voices start when the client starts them (network and window threads on the wall clock); the mixer advances
  on the video's clock. A voice can land up to a frame or two from its picture.
