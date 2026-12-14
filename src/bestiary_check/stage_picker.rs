//! Drive the fullscreen Preview Stage field. The separate cinematic capture
//! mode has an Act-only menu, so entering it would remove Stone and Chaos.
use super::{H, W};
use d2r_ui::bestiary::{CinematicAct, CinematicBackdrop, LAYOUT};
use d2r_ui::draw::{DrawList, Rect, Tex};
use d2r_ui::overlay::Overlay;
use d2r_ui::ui::Input;

pub(super) const STAGES: [(&str, CinematicBackdrop); 7] = [
    ("stone", CinematicBackdrop::Stone),
    ("chaos", CinematicBackdrop::Chaos),
    ("act1", CinematicBackdrop::Act(CinematicAct::I)),
    ("act2", CinematicBackdrop::Act(CinematicAct::II)),
    ("act3", CinematicBackdrop::Act(CinematicAct::III)),
    ("act4", CinematicBackdrop::Act(CinematicAct::IV)),
    ("act5", CinematicBackdrop::Act(CinematicAct::V)),
];

pub(super) struct Page {
    backdrop: CinematicBackdrop,
    tiles: Vec<Rect>,
}

impl Page {
    // The engine keeps Layout::act_picker private. Ui::growable paints a
    // center tile inside each hit rect, with the exact same top and height.
    // Preview Stage is the first dropdown drawn on the right rail. Ui::finish
    // appends the open menu's rows on top of the other controls.
    pub(super) fn read(overlay: &Overlay, list: &DrawList) -> Result<Self, String> {
        let view = overlay
            .bestiary
            .cinematic_viewport()
            .ok_or("no Bestiary viewport")?;
        let look = overlay.assets.fields(LAYOUT, "FilterDropdown");
        let center = look["center"]
            .as_str()
            .and_then(|name| overlay.assets.sheet(name))
            .ok_or("missing Bestiary dropdown center tile")?;
        let tiles = list
            .quads
            .iter()
            .filter_map(|q| {
                let [x, y, w, h] = q.dst;
                // A long label can widen popup rows to the left of the rail.
                (x + w > view.safe_scene.right()
                    && matches!(&q.tex, Tex::Sheet(s) if std::sync::Arc::ptr_eq(s, &center)))
                .then_some(Rect::new(x, y, w, h))
            })
            .collect();
        Ok(Self {
            backdrop: view.backdrop,
            tiles,
        })
    }

    fn rows(&self, field: Rect) -> Result<&[Rect; STAGES.len()], String> {
        let rows = self
            .tiles
            .last_chunk::<{ STAGES.len() }>()
            .ok_or("missing Preview Stage rows")?;
        let mut top = field.bottom();
        for row in rows {
            if (row.y - top).abs() > 0.01
                || row.h != rows[0].h
                || !row.contains([field.center()[0], row.center()[1]])
            {
                return Err(format!(
                    "expected the seven Preview Stage rows below {field:?}, got {rows:?}"
                ));
            }
            top = row.bottom();
        }
        Ok(rows)
    }
}

fn click_point(rect: Rect) -> Result<[f32; 2], String> {
    let point = rect.center();
    if !rect.contains(point) || !Rect::new(0., 0., W as f32, H as f32).contains(point) {
        return Err(format!(
            "invalid Preview Stage click at {point:?} for {rect:?}"
        ));
    }
    Ok(point)
}

pub(super) fn pick(
    target: usize,
    mut step: impl FnMut(Input) -> Result<Page, String>,
) -> Result<String, String> {
    let &(name, expected) = STAGES
        .get(target)
        .ok_or_else(|| format!("invalid Preview Stage entry {target}"))?;
    let idle = Input {
        cursor: [-1., -1.],
        dt: 1. / 60.,
        ..Default::default()
    };
    let before = step(idle.clone())?;
    let mut click = |cursor| {
        step(Input {
            cursor,
            down: true,
            pressed: true,
            ..idle.clone()
        })?;
        step(Input {
            cursor,
            released: true,
            ..idle.clone()
        })?;
        step(Input {
            cursor,
            ..idle.clone()
        })
    };
    let field = *before.tiles.first().ok_or("missing Preview Stage field")?;
    let open = click(click_point(field)?)?;
    let point = click_point(open.rows(field)?[target])?;
    let after = click(point)?;
    if after.rows(field).is_ok() {
        return Err(format!(
            "Preview Stage stayed open after clicking {name} at {point:?}"
        ));
    }
    let selected = after.backdrop;
    if selected != expected {
        return Err(format!(
            "Preview Stage {name} at {point:?} selected {selected:?} from {:?}",
            before.backdrop
        ));
    }
    Ok(format!("page stage pick {name} at {point:?}: {selected:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::bestiary_input::PreviewPointer;
    use d2r_ui::assets::GameReader;
    use d2r_ui::overlay::Screen;

    #[test]
    fn installed_stage_sequence_returns_to_stone() {
        d2r_assets::gamefiles::require();
        let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
        overlay.open(Screen::Bestiary);
        overlay.bestiary.wait_loaded().unwrap();
        assert!(overlay.bestiary.select_by_name("duriel"));
        assert!(overlay.bestiary.pick_anim("DT"));
        let serial = overlay.bestiary.preview_serial();
        let mut pointer = PreviewPointer::default();
        for name in [
            "act2", "act1", "act4", "act5", "act3", "stone", "chaos", "stone", "stone",
        ] {
            let target = super::super::parse_stage_name(name).unwrap();
            let mut presses = Vec::new();
            pick(target, |mut input| {
                if input.pressed {
                    assert!(Rect::new(0., 0., W as f32, H as f32).contains(input.cursor));
                    presses.push(input.cursor);
                }
                pointer.route(&mut overlay, &mut input, [W, H], std::time::Instant::now());
                let out = overlay.frame(&input, W, H);
                Page::read(&overlay, &out.list)
            })
            .unwrap();
            assert_eq!(presses.len(), 2);
            assert!(presses[0][1] < presses[1][1]);
            let view = overlay.bestiary.view().unwrap();
            assert!(view.monstats_id.eq_ignore_ascii_case("duriel"));
            assert_eq!(view.serial, serial);
            assert_eq!(view.mode, "DT");
            let expected = STAGES[target].1;
            assert_eq!(view.cinematic_scene, expected.act());
            if let Some(local) = expected.local_stage() {
                assert_eq!(view.stage, local);
            }
        }
    }

    #[test]
    fn refuses_truncated_or_displaced_popup() {
        let field = Rect::new(100., 40., 80., 25.);
        let mut page = Page {
            backdrop: CinematicBackdrop::Stone,
            tiles: (0..STAGES.len())
                .map(|i| Rect::new(90., field.bottom() + i as f32 * 20., 90., 20.))
                .collect(),
        };
        assert!(page.rows(field).is_ok());
        page.tiles[2].y += 1.;
        assert!(page.rows(field).is_err());
        page.tiles[2].y -= 1.;
        page.tiles.truncate(5);
        assert!(page.rows(field).is_err());
    }

    #[test]
    fn rejects_invalid_entries_and_out_of_bounds_clicks() {
        for i in [STAGES.len(), usize::MAX] {
            assert!(pick(i, |_| panic!("invalid entry generated input")).is_err());
        }
        for (x, y) in [
            (-1., 0.),
            (0., -13.1),
            (W as f32, 0.),
            (0., H as f32),
            (0., f32::NAN),
        ] {
            assert!(click_point(Rect::new(x - 1., y - 1., 2., 2.)).is_err());
        }
        assert!(click_point(Rect::new(0., 0., 0., 1.)).is_err());
        assert_eq!(
            click_point(Rect::new(W as f32 - 1., H as f32 - 1., 1., 1.)).unwrap(),
            [W as f32 - 0.5, H as f32 - 0.5]
        );
    }
}
