//! Positions belong to one connected redraw.
use d2r_render::world_frame::unit_overlay::StagedOverlayOwner;
use d2_gs::monsters::ServerUnitId;

use crate::monster_view::ActorKey;
use crate::presentation::world_view::actor_of_supplier;
use crate::wire::{chat_view::Overhead, unit_overlay_visual::OverlayRecipient};
use crate::world::SkillOwner;

/// Project local & peer player overhead text in addition to monsters.
/// `D2R_PLAYER_OVERHEAD=0` restores the monster-only overhead projection path.
fn player_overhead_on() -> bool {
    std::env::var("D2R_PLAYER_OVERHEAD").map_or(true, |v| v.trim() != "0")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverheadTarget {
    Local,
    OtherPlayer(u32),
    Monster(ActorKey),
    /// A server object by guid; placed at its drawn root pixel (no world root).
    Object(u32),
}

pub(super) fn staged_roots(
    rows: &[(OverlayRecipient, Overhead)],
    local_assignment: Option<SkillOwner>,
    mut root: impl FnMut(StagedOverlayOwner) -> Option<[f32; 3]>,
) -> Vec<(usize, OverheadTarget, [f32; 3])> {
    let players_on = player_overhead_on();
    rows.iter().enumerate().filter_map(|(i, (owner, _))| {
        let (target, staged) = match *owner {
            OverlayRecipient::Monster { id, spawn } => (
                OverheadTarget::Monster(ActorKey { id: ServerUnitId(id), spawn }),
                StagedOverlayOwner::Monster { id, spawn },
            ),
            OverlayRecipient::Local { id, assignment } if players_on && Some(assignment) == local_assignment => (
                OverheadTarget::Local,
                StagedOverlayOwner::Local(id),
            ),
            OverlayRecipient::OtherPlayer { id, generation } if players_on => (
                OverheadTarget::OtherPlayer(id),
                StagedOverlayOwner::Other { id, generation },
            ),
            OverlayRecipient::Object { id } => return Some((i, OverheadTarget::Object(id), [f32::NAN; 3])),
            _ => return None,
        };
        Some((i, target, root(staged)?))
    }).collect()
}

fn rect_on_screen(r: [f32; 4], extent: [u32; 2]) -> bool {
    r.iter().all(|v| v.is_finite())
        && r[2] > 0. && r[3] > 0.
        && r[0] < extent[0] as f32 && r[1] < extent[1] as f32
        && r[0] + r[2] > 0. && r[1] + r[3] > 0.
}

/// `object_roots`: the drawn objects' root pixels of the same frame (supplier key `(generation << 32) | guid`).
pub(super) fn frame_points(
    roots: &[(usize, OverheadTarget, [f32; 3])],
    monster_bounds: &[(u64, [f32; 4])],
    player_bounds: &[(u32, [f32; 4])],
    object_roots: &[(u64, [f32; 2])],
    vp: &[f32; 16],
    extent: [u32; 2],
) -> Vec<(usize, [f32; 2])> {
    if extent.contains(&0) { return Vec::new(); }
    roots.iter().filter_map(|&(i, target, root)| {
        if let OverheadTarget::Object(guid) = target {
            // Lift the label by its height above the object's projected root.
            let &(_, pixel) = object_roots.iter().find(|(key, _)| *key as u32 == guid)?;
            let inside = pixel.iter().all(|v| v.is_finite())
                && pixel[0] >= 0. && pixel[1] >= 0. && pixel[0] < extent[0] as f32 && pixel[1] < extent[1] as f32;
            return inside.then_some((i, pixel));
        }
        let drawn = match target {
            OverheadTarget::Local => true,
            OverheadTarget::OtherPlayer(id) => {
                player_bounds.iter().any(|&(pid, r)| pid == id && rect_on_screen(r, extent))
            }
            OverheadTarget::Object(_) => false,
            OverheadTarget::Monster(key) => {
                monster_bounds.iter().any(|&(supplier, r)| {
                    actor_of_supplier(supplier) == Some(key) && rect_on_screen(r, extent)
                })
            }
        };
        if !drawn { return None; }
        let [x, y, z, w] = d2r_render::map_viewer::transform([root[0], root[1], root[2], 1.], vp);
        if ![x, y, z, w].into_iter().all(f32::is_finite) || w <= 0. || z < 0. || z > w { return None; }
        let pixel = [(1. + x / w) * 0.5 * extent[0] as f32, (1. - y / w) * 0.5 * extent[1] as f32];
        pixel.into_iter().all(f32::is_finite).then_some((i, pixel))
    }).collect()
}

pub(super) fn visible_labels<'a>(
    rows: &'a [(OverlayRecipient, Overhead)], points: &'a [(usize, [f32; 2])], now: u64,
) -> impl Iterator<Item = (&'a Overhead, [f32; 2])> {
    points.iter().filter_map(move |&(i, point)| {
        let (_, row) = rows.get(i)?;
        (row.at_ms <= now && now < row.until_ms).then_some((row, point))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_overhead(unit_type: u8, unit_id: u32, text: &str) -> Overhead {
        Overhead {
            unit_type,
            unit_id,
            text: text.to_string(),
            at_ms: 0,
            until_ms: 5_000,
        }
    }

    #[test]
    fn player_and_other_player_overheads_project_cleanly() {
        let own = SkillOwner::for_test(7, 1);
        let stale = SkillOwner::for_test(7, 2);
        let rows = vec![
            (OverlayRecipient::Local { id: 7, assignment: own }, sample_overhead(0, 7, "Round 50 Overhead OK")),
            (OverlayRecipient::Local { id: 7, assignment: stale }, sample_overhead(0, 7, "Stale assignment")),
            (OverlayRecipient::OtherPlayer { id: 9, generation: 1 }, sample_overhead(0, 9, "Peer overhead")),
            (OverlayRecipient::OtherPlayer { id: 10, generation: 1 }, sample_overhead(0, 10, "Offscreen peer")),
        ];
        let roots = staged_roots(&rows, Some(own), |owner| match owner {
            StagedOverlayOwner::Local(7) => Some([0.0, 0.0, 0.5]),
            StagedOverlayOwner::Other { id: 9, generation: 1 } => Some([0.2, 0.0, 0.5]),
            StagedOverlayOwner::Other { id: 10, generation: 1 } => Some([0.4, 0.0, 0.5]),
            _ => None,
        });
        assert_eq!(roots.len(), 3, "stale local assignment must be rejected");
        assert_eq!(roots[0].0, 0);
        assert_eq!(roots[0].1, OverheadTarget::Local);
        assert_eq!(roots[1].1, OverheadTarget::OtherPlayer(9));
        assert_eq!(roots[2].1, OverheadTarget::OtherPlayer(10));

        // Identity view-projection matrix maps [0, 0, 0.5] to centre of 1920x1080.
        let id_vp = [
            1., 0., 0., 0.,
            0., 1., 0., 0.,
            0., 0., 1., 0.,
            0., 0., 0., 1.,
        ];
        let player_bounds = vec![
            (9, [800., 400., 60., 120.]),
            (10, [2000., 400., 60., 120.]), // offscreen
        ];
        let pts = frame_points(&roots, &[], &player_bounds, &[], &id_vp, [1920, 1080]);
        assert_eq!(pts.len(), 2, "local player and onscreen peer project; offscreen peer culled");
        assert_eq!(pts[0].0, 0);
        assert!((pts[0].1[0] - 960.0).abs() < 1e-3 && (pts[0].1[1] - 540.0).abs() < 1e-3);
        assert_eq!(pts[1].0, 2);
    }
}
