//! Compare monster movement intervals with the player's walk and run request timing in
//! the headless `hold:` and `bloodmoor:` checks.
//!
//! Every `0x67` / `0x68` step update (MonsterPacket `Move` / `MoveToTarget`) is logged with the time since the same
//! monster's previous one, its action, its velocity percent and its step / distance byte, and the monster's class
//! from its `0xAC` assignment. The summary groups the intervals by action and velocity percent.
//!
//! This is a measurement only; nothing here changes what the client sends.

use std::collections::BTreeMap;

use d2_gs::d2gs::WorldEvent;
use d2_gs::monsters::MonsterPacket;

#[derive(Default)]
pub struct MonsterPacing {
    class: BTreeMap<u32, u16>,
    last: BTreeMap<u32, (u64, [u16; 2])>,
    /// (action, velocity percent) -> intervals (ms) and destination moves (subtiles)
    groups: BTreeMap<(u8, i16), Vec<(u64, f32)>>,
    pub packets: u32,
}

impl MonsterPacing {
    pub fn observe(&mut self, event: &WorldEvent, now: u64) {
        let WorldEvent::Monster(m) = event else { return };
        let (id, kind, action, position, steps, velocity, path_type) = match m {
            MonsterPacket::Assign(a) => {
                self.class.insert(a.id.0, a.class.0);
                return;
            }
            MonsterPacket::Removed { unit } => {
                self.last.remove(&unit.id.0);
                return;
            }
            MonsterPacket::Move { id, action, position, steps_or_distance, path_type, velocity_percent, .. } => {
                (id.0, "0x67", *action, *position, *steps_or_distance, *velocity_percent, *path_type)
            }
            MonsterPacket::MoveToTarget { id, action, position, steps_or_distance, path_type, velocity_percent, .. } => {
                (id.0, "0x68", *action, *position, *steps_or_distance, *velocity_percent, *path_type)
            }
            _ => return,
        };
        self.packets += 1;
        let p = [position.x, position.y];
        let previous = self.last.insert(id, (now, p));
        let (dt, moved) = previous.map_or((None, 0.), |(t, q)| {
            (Some(now - t), f32::from(p[0].abs_diff(q[0])).hypot(f32::from(p[1].abs_diff(q[1]))))
        });
        if let Some(dt) = dt {
            self.groups.entry((action, velocity)).or_default().push((dt, moved));
        }
        if self.packets <= 400 {
            println!(
                "move: mon {now} {kind} id {id} class {:?} action {action} at {p:?} steps {steps} path {path_type} velocity {velocity}% since {dt:?} ms moved {moved:.1}",
                self.class.get(&id)
            );
        }
    }

    pub fn summary(&self) {
        for ((action, velocity), v) in &self.groups {
            let mut dts: Vec<u64> = v.iter().map(|x| x.0).collect();
            dts.sort_unstable();
            let moved: f32 = v.iter().map(|x| x.1).sum();
            let time: u64 = dts.iter().sum();
            println!(
                "move: mon pacing action {action} velocity {velocity}%: {} intervals, min {} ms, median {} ms, max {} ms, destination moved {:.2} subtiles/s",
                dts.len(),
                dts[0],
                dts[dts.len() / 2],
                dts[dts.len() - 1],
                moved / (time.max(1) as f32 / 1000.)
            );
        }
        println!("move: mon packets {}, classes {:?}", self.packets, self.class.values().collect::<std::collections::BTreeSet<_>>());
    }
}
