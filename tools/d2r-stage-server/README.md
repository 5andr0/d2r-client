# d2r-stage-server (dev tool)

The stand-in 1.14d game server of the offline effect stage (`tools/stage/README.md`). It plays a stage scene to
`d2r-client stage` over loopback, as the 1.14d server messages a real server would send (encoded with d2-gs), and
drives the client's recording through a second loopback connection, the control channel.

It is a development tool. It is not part of the playtest ZIPs (`scripts/package_playtest.py` ships only the client,
the realm, the translator and their manifest), and d2r-client.exe contains none of it.

## Why a separate workspace

The tool needs d2-gs's server direction (S->C encoders). d2r-client depends on d2-gs with `client` only, so the
release client holds no server code. Cargo unifies the features of a package across everything one invocation
builds, so a tool inside the client workspace would turn on `server` for the client whenever both are built
together (`--workspace`, `-p d2r-client -p d2r-stage-server`). This directory is therefore its own workspace,
excluded from d2r-client's (`exclude` in the client's Cargo.toml), with its own `Cargo.lock`. No cargo invocation
can build the two together.

Shared code is the crate `scene/` (`d2r-stage-scene`, serde_json only): the scene format (`scene`), the table names
(`tables`) and the control protocol (`control`). It is a member of this workspace and a path dependency of the
client.

The client's `.cargo/config.toml` (one level up) patches d2-proto and d2r-engine to the sibling checkouts here too.
The engine patches are unused and recorded as `[[patch.unused]]` in this lock. After a d2-proto pin bump or an
engine crate version change, refresh this lock as well (`cargo metadata` in this directory, or `cargo update -p
d2-gs`).

## Build and test

```
cargo build --release --manifest-path tools/d2r-stage-server/Cargo.toml
cargo test --manifest-path tools/d2r-stage-server/Cargo.toml --workspace     (the tool's and the scene crate's tests)
```

Build it for the client's target and profile and put `d2r-stage-server.exe` next to `d2r-client.exe`.

## How the client starts it

`d2r-client stage SCENE.json --out DIR` (`src/offline_stage/link.rs`):

1. Finds the tool: `--stage-server EXE`, else `D2R_STAGE_SERVER`, else `d2r-stage-server.exe` next to the client.
2. Writes the names it reads from the installed tables to `DIR/stage-names.json` and computes the hero's anchor from
   the generated level (both need the game files; the tool reads neither).
3. Spawns `d2r-stage-server --scene SCENE --out DIR --names DIR/stage-names.json --anchor X,Y --seed N --port P
   --lifeline` with no console window, stdin and stdout piped. `--port 0` (the default) takes a free port; the
   control port is always a free one.
4. Relays every tool line to its own output and waits up to 60 s for
   `STAGE-SERVER listening game 127.0.0.1:A control 127.0.0.1:B`.
5. Connects the control channel, then its normal game session to the game port.
6. At the end: sends `bye`, closes the tool's stdin, waits up to 10 s for it to exit, and kills it only then.

`--lifeline` makes the tool exit (code 3) 5 s after its stdin closes, so a crashed client never leaves it behind.

`d2r-client stage SCENE.json --out DIR --server 127.0.0.1:A --control 127.0.0.1:B` connects to a tool that was
started by hand instead.

## Running it by hand

```
d2r-stage-server --scene tools/stage/scenes/town-portal.json --out <dir> --tables <game files or extracted excel>
                 --anchor 5120,4890 [--seed 0x1234] [--port 4000] [--control-port 4001] [--accept-timeout 120]
d2r-stage-server --check tools/stage/scenes/town-portal.json [--tables DIR]
```

- `--names FILE` (the client's `stage-names.json`) or `--tables DIR` (a folder with monstats, objects, skills and
  levels `.txt`, flat or in the game layout `data/global/excel/`) resolve names in the scene. Without either, the
  scene must use numeric ids.
- `--anchor X,Y` is required to serve (the hero's world position); `--seed` and `--anchor` override the scene's.
- `--out` must be the client's `--out`: the tool checks the client's hello and waits for the frames there.
- `--check` parses the scene and prints its timeline without serving.

Output lines: `STAGE-SERVER listening ...`, then `STAGE-SERVER done: N frames ...` or `STAGE-SERVER failed: ...`.
Exit codes: 0 done, 1 failed, 2 bad arguments, 3 lifeline (stdin closed).

## Control channel (`scene/src/control.rs`, protocol 1)

One text line per message, both directions.

| Direction | Line | Meaning |
| --- | --- | --- |
| client -> tool | `hello 1 <out dir>` | protocol version and the client's output folder |
| client -> tool | `ready` | the world is ready (first `ready` frame) |
| client -> tool | `frame N` | N frames recorded |
| client -> tool | `bye` | the client is leaving |
| tool -> client | `scene <fps> <frames> <ui> <name>` | the scene the tool serves (the client checks fps, frames and ui) |
| tool -> client | `arm <total>` | start recording `total` frames |
| tool -> client | `hero ...` | a hero step for the play loop (cast, move, hover) |
| tool -> client | `disarm` | stop recording |
| tool -> client | `done <text>` / `fail <text>` | the verdict |
| tool -> client | `close` | close the window (the normal teardown) |

The tool writes `stage.json` after the last frame file exists, then sends the verdict and `close` (repeated every 2 s
until the game connection closes).
