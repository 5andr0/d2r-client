//! Probe of the solo preview focus sources on installed rigs (diagnostic test, prints only).
use super::*;

#[test]
#[ignore = "requires installed monster rigs"]
fn installed_focus_probe() {
    let _game = d2r_assets::gamefiles::require();
    let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
    let limits = crate::scene::limits_dev();
    let list = std::env::var("D2R_FOCUS_PROBE").unwrap_or_else(|_| "foulcrow1,councilmember1,fallen1,megademon1".into());
    for dir in list.split(',') {
        let actor = match load_preview_actor(&root, dir, None, None, &limits) {
            Ok(actor) => actor,
            Err(e) => { println!("PROBE {dir}: load failed {e}"); continue; }
        };
        let set = &actor.set;
        let names = set.bone_names();
        let socket = preview_head_socket(&names);
        println!("PROBE {dir}: {} bones, head socket {:?}, stance {:?}", names.len(), socket.map(|i| names[i]), actor.stance);
        let parents: Vec<i32> = set.skeleton().bones.iter().map(|b| b.parent).collect();
        println!("PROBE {dir} bones: {}", names.iter().enumerate().map(|(i, n)| format!("{i}:{n}<{}", parents[i])).collect::<Vec<_>>().join(" "));
        let neutral = actor.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        for clip in [neutral, "walk", "attack1"] {
            let Some(b) = actor.clouds.get(clip) else { continue };
            let aabb = |pts: &[[f32; 3]]| pts.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |a, p| union(a, (*p, *p)));
            let (rl, rh) = aabb(&b.reference);
            let (el, eh) = aabb(&b.envelope);
            println!("PROBE {dir} {clip}: focus {:?} head_joint {} ref lo {rl:?} hi {rh:?} env lo {el:?} hi {eh:?}", b.focus, b.head_joint);
            if let Ok(pose) = set.pose_matrices(clip, 0.) {
                for (i, n) in names.iter().enumerate() {
                    let l = n.to_ascii_lowercase();
                    if ["head", "neck", "spine", "pelvis", "hip", "root", "tail", "chest", "torso", "body", "cog"].iter().any(|k| l.contains(k)) {
                        let m = pose.world[i];
                        println!("PROBE {dir} {clip} joint {i}:{n} at {:?}", transform_point([m[12], m[13], m[14]], &actor.world0));
                    }
                }
            }
        }
    }
}
