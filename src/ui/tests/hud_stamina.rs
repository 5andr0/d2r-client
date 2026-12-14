//! One draw per row. Each receipt publishes independently. Holds reuse the last consumed snapshot.
//! This exercises the latest-only slot without assuming a network cadence or a retail response time.

use crate::presentation::model::{BeltParts, OpenPanels, lower_hud};
use crate::presentation::{Snapshot, channel, tables::Tables};
use crate::world::ClientWorld;
use d2_gs::d2gs::{Position, WorldEvent, decode_world};
use d2_gs::d2gs_send;
use d2r_ui::assets::GameReader;
use d2r_ui::draw::{DrawList, Quad, Tex};
use d2r_ui::overlay::Overlay;
use d2r_ui::text::Atlas;

const MAX_Q8: u32 = 84 << 8;

fn receive(world: &mut ClientWorld, bytes: &[u8]) {
    let (event, len) = decode_world(bytes).unwrap().expect("whole message");
    assert_eq!(len, bytes.len());
    world.apply(&event);
    // Also check the first of two receipts, whose snapshot the next publish will replace.
    match (bytes[0], event) {
        (0x95, WorldEvent::Vitals { stamina, .. }) | (0x96, WorldEvent::WalkVerified { stamina, .. }) => {
            assert_eq!(world.hud.stamina_q8[0], Some(u32::from(stamina) << 8));
        }
        (_, WorldEvent::Attribute { .. }) => {}
        _ => panic!("unexpected HUD message {bytes:02x?}"),
    }
}

fn fill<'a>(list: &'a DrawList, file: &str) -> Option<&'a Quad> {
    let mut quads = list.quads.iter().filter(|q| matches!(&q.tex, Tex::Sheet(s) if s.name.ends_with(file)));
    let first = quads.next();
    assert!(quads.next().is_none(), "duplicate fill for {file}");
    first
}

fn replay(overlay: &mut Overlay, low: bool, mut observe: impl FnMut(&str, &DrawList, &Atlas, f32, Option<f32>)) {
    let tables = Tables::load(&GameReader::new().expect("installed tables"));
    let belt = BeltParts::new(None, &tables);
    let keys = Default::default();
    let p = Position { x: 5646, y: 5524 };
    let mut world = ClientWorld::new("Sage");
    world.apply(&WorldEvent::PlayerAssigned { id: 7, class: 1, name: b"Sage".to_vec(), position: p });
    for (id, value) in [(12, 1), (13, 250), (11, MAX_Q8)] {
        receive(&mut world, &d2gs_send::set_attribute(id, value).unwrap());
    }

    let medium = |s| d2gs_send::vitals_medium(50, 20, s, p.x, p.y, 0, 0);
    let small = |s| d2gs_send::vitals_small(s, p.x, p.y, 0, 0);
    let half_unit = (42 << 8) + 128;
    // Separate opt-in fixture. State 180 is staminapot in the installed table.
    // These are sample values, not a threshold or a model of server drain.
    let frames = if low {
        vec![
            ("low_empty", vec![medium(0), vec![0xaa, 0, 7, 0, 0, 0, 8, 0xff]], 0),
            ("low_eight", vec![small(8)], 8 << 8),
            ("low_four", vec![medium(4)], 4 << 8),
            ("low_hold", vec![], 4 << 8),
            ("low_one", vec![small(1)], 1 << 8),
            ("low_zero", vec![medium(0)], 0),
            ("low_recover", vec![small(4)], 4 << 8),
            ("low_potion", vec![vec![0xa7, 0, 7, 0, 0, 0, 180]], 4 << 8),
            ("low_clear", vec![vec![0xa9, 0, 7, 0, 0, 0, 180]], 4 << 8),
            ("low_rise", vec![medium(21)], 21 << 8),
        ]
    } else {
        vec![
            ("empty", vec![medium(0)], 0),
            ("full", vec![small(84)], MAX_Q8),
            ("step", vec![medium(21)], 21 << 8),
            ("hold_1", vec![], 21 << 8),
            ("hold_2", vec![], 21 << 8),
            ("reverse", vec![small(63)], 63 << 8),
            ("95_96", vec![medium(42), small(84)], MAX_Q8),
            ("fractional", vec![d2gs_send::set_attribute(10, half_unit).unwrap()], half_unit),
            ("96_95", vec![small(84), medium(42)], 42 << 8),
        ]
    };
    let (publisher, presenter, _actions) = channel();
    let mut displayed = Snapshot::default();
    // Same UI tick as hud_bars. The two holds advance the UI without any new input from the server.
    let input = d2r_ui::ui::Input { dt: 1. / 60., cursor: [-1., -1.], ..Default::default() };
    for (name, receipts, expected) in frames {
        for bytes in &receipts {
            if low && matches!(bytes[0], 0xaa | 0xa7 | 0xa9) {
                let (event, used) = d2_gs::d2gs::decode_world_typed(bytes).unwrap().unwrap();
                assert_eq!(used, bytes.len());
                assert!(matches!(&event, WorldEvent::UnitState(_)));
                world.apply(&event);
                assert_eq!(world.resistance.player_state(180), Some(bytes[0] == 0xa7));
            } else {
                receive(&mut world, bytes);
            }
            if low {
                world.hud.stamina_potion = world.resistance.stamina_potion();
            }
            eprintln!("{name}: received {:#04x}, stamina Q8 {:?}", bytes[0], world.hud.stamina_q8);
            publisher.publish(Snapshot { hud: world.hud.clone(), ..Default::default() });
        }
        let latest = presenter.shared.take_latest();
        assert_eq!(latest.is_some(), !receipts.is_empty(), "{name}");
        if let Some(snapshot) = latest {
            displayed = snapshot;
        }
        assert!(presenter.shared.take_latest().is_none(), "{name}: queued an intermediate value");
        assert_eq!(displayed.hud.stamina_q8, [Some(expected), Some(MAX_Q8)], "{name}");
        let lower = lower_hud(&displayed, &tables, &belt, &keys, OpenPanels::default());
        assert_eq!(lower.experience_points, Some([250, 500]), "{name}");
        assert_eq!(lower.experience, Some(0.5), "{name}");
        assert_eq!(lower.stamina.current, Some(expected >> 8), "{name}");
        assert_eq!(lower.stamina.maximum.unwrap().get(), 84, "{name}");
        assert_eq!(lower.stamina_potion, name == "low_potion", "{name}");
        let fraction = lower.stamina_fill.expect("confirmed stamina ratio");
        assert_eq!(fraction, expected as f32 / MAX_Q8 as f32, "{name}");
        let out = overlay.custom(&input, 1920, 1080, |ui| {
            d2r_ui::playtest_hud::draw_lower(ui, &lower);
        });

        // Installed hudpanelhd.json offsets and sprite dimensions at half native layout scale.
        let xp = fill(&out.list, "/experience_bar.sprite").expect("fixed half XP");
        assert_eq!(xp.src, [0., 0., 764., 20.], "{name}");
        assert_eq!(xp.dst, [580., 991., 382., 10.], "{name}");
        let stamina = fill(&out.list, "/stamina_bar.sprite");
        assert_eq!(stamina.is_some(), expected != 0, "{name}");
        let edge = stamina.map(|q| {
            let Tex::Sheet(sheet) = &q.tex else { unreachable!() };
            let frame = if lower.stamina_potion { 2 } else { 0 };
            let left = if frame == 0 { 0. } else { sheet.frame_rect(frame)[0] as f32 };
            assert_eq!(q.src, [left, 0., 433. * fraction, 17.], "{name}");
            assert_eq!(q.dst, [615.5, 1020., 216.5 * fraction, 8.5], "{name}");
            q.dst[0] + q.dst[2]
        });
        eprintln!("{name}: consumed {expected}/{MAX_Q8} Q8, fraction {fraction}, quad right {edge:?}");
        observe(name, &out.list, overlay.glyphs(), fraction, edge);
    }
}

#[test]
fn installed_latest_stamina_reaches_hud_geometry() {
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().expect("installed game files");
    let mut overlay = Overlay::new(Box::new(reader), None).expect("overlay");
    replay(&mut overlay, false, |_, _, _, _, _| {});
}

pub(super) fn dump(
    overlay: &mut Overlay,
    low: bool,
    dir: &std::path::Path,
    written: &mut Vec<(String, usize)>,
    mut composite: impl FnMut(&DrawList, &Atlas) -> Vec<u8>,
) {
    let mut empty = None;
    let mut previous = None;
    let mut yellow = None;
    replay(overlay, low, |name, list, glyphs, fraction, edge| {
        let rgba = composite(list, glyphs);
        let stem = format!("hud_stamina_{name}");
        std::fs::write(dir.join(format!("ui_{stem}_1920x1080.rgba")), &rgba).expect("write stamina dump");
        let inked = rgba.chunks_exact(4).filter(|p| p[..3] != [40, 40, 40]).count();
        written.push((stem, inked));
        if low {
            let strip: Vec<_> = (1020..1029).flat_map(|y| {
                let start = (y * 1920 + 615) * 4;
                rgba[start..start + 217 * 4].chunks_exact(4).map(|p| [p[0], p[1], p[2]])
            }).collect();
            match name {
                "low_four" => yellow = Some(strip),
                "low_hold" | "low_recover" | "low_clear" => assert_eq!(yellow.as_ref(), Some(&strip), "{name}"),
                "low_potion" => {
                    let ordinary = yellow.as_ref().unwrap();
                    assert!(ordinary.iter().zip(&strip).any(|(a, b)| a[0] > a[2] && b[2] > b[0] && b[2] > b[1]));
                }
                _ => {}
            }
        }
        if name == "low_zero" {
            let baseline: &Vec<u8> = empty.as_ref().expect("initial zero");
            for (x, y, width, height) in [(580, 991, 764, 10), (615, 1020, 217, 9)] {
                for row in y..y + height {
                    let start = (row * 1920 + x) * 4;
                    assert_eq!(rgba[start..start + width * 4], baseline[start..start + width * 4], "{name}");
                }
            }
        }
        let Some(target) = edge else {
            empty = Some(rgba);
            return;
        };
        let control = empty.as_ref().expect("empty stamina control");
        let changed = |x: usize, y: usize| {
            let i = (y * 1920 + x) * 4;
            rgba[i..i + 3] != control[i..i + 3]
        };
        assert!(!(991..1001).any(|y| (580..1344).any(|x| changed(x, y))), "{name}: XP pixels moved");
        // Bound all changed RGB columns, including gaps. The right edge is exclusive.
        let mut columns = (615..832).filter(|&x| (1020..1029).any(|y| changed(x, y)));
        let right = columns.next_back().expect("visible stamina") + 1;
        assert_eq!(columns.next(), Some(615), "{name}: left edge");
        eprintln!("ui_gpu_dump: hud_stamina_{name}: fraction {fraction}, quad right {target}, RGB right {right}");
        assert!((right as f32 - target).abs() <= 1., "{name}: {right} vs {target}");
        if let Some((last_target, last_right)) = previous
            && last_target == target
        {
            assert_eq!(last_right, right, "{name}: edge moved during hold");
        }
        previous = Some((target, right));
    });
}
