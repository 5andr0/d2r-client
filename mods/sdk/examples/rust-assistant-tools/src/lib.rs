//! Gives the Assistant mod two tools and two prompts. `mod.toml` describes them.
//!
//! Build (with the `wasm32-unknown-unknown` target installed), then copy the module to `mod.wasm`:
//! ```text
//! cargo build --manifest-path mods/sdk/examples/rust-assistant-tools/Cargo.toml \
//!     --target wasm32-unknown-unknown --release
//! ```

use std::sync::Mutex;

use d2r_mod_sdk::assistant::{self, Call, Json};
use d2r_mod_sdk::{ModApp, PacketVerdict, decode_utf8_nul, export_assistant_tools, export_wasm_mod, log_warn};

const ID: &str = "kill-counter";
/// The state message of a monster that begins to die. Its life byte holds the direction then.
const DIES: u8 = 8;

struct Count {
    kills: u32,
    goal: u32,
}

static COUNT: Mutex<Count> = Mutex::new(Count { kills: 0, goal: 0 });

fn init(app: &mut ModApp) {
    if !assistant::listen(ID) {
        log_warn("the assistant gets no tools");
    }
    app.on_npc_state(|_, state| {
        if state.message == DIES {
            COUNT.lock().unwrap().kills += 1;
        }
        PacketVerdict::Allow
    });
    // `.hunt` in the game chat opens the talk, as the button in the assistant does. The client sends no unknown
    // commands that start with `/` to the game, so those never get here.
    app.on_chat(|_, chat| {
        if decode_utf8_nul(&chat.message).trim() != ".hunt" {
            return PacketVerdict::Allow;
        }
        if let Err(e) = assistant::ask(ID, "progress", &[]) {
            log_warn(&e);
        }
        PacketVerdict::Block
    });
}

fn run(call: &Call) -> Result<Json, String> {
    let mut c = COUNT.lock().unwrap();
    match call.tool.as_str() {
        "kills" => {}
        "set_goal" => {
            c.goal = call.number("goal").filter(|g| (0.0..=1e6).contains(g)).ok_or("the goal must be 0 to 1000000")? as u32;
            if call.flag("restart") == Some(true) {
                c.kills = 0;
            }
        }
        other => return Err(format!("unknown tool {other}")),
    }
    Ok(Json::object([("kills", c.kills.into()), ("goal", c.goal.into()), ("left", c.goal.saturating_sub(c.kills).into())]))
}

export_wasm_mod!(init);
export_assistant_tools!(run);
