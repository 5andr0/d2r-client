//! Source palette selection for the Bestiary actor. The scene environment has its own palettes.
use d2r_ui::bestiary::{Catalogue, Rank, View};

pub(super) const RANDOM_TRANSFORMS: &str = "data/hd/global/palette/randtransforms.json";
pub(super) use d2r_bestiary::palette::{choices, raw_faces, Selection, RAW_FACES};

pub(super) fn select(catalogue: &Catalogue, view: &View) -> Option<Selection> {
    select_encounter(
        catalogue,
        &view.monstats_id,
        view.rank,
        view.difficulty,
        view.superunique_row,
        view.elite_appearance,
    )
}

fn select_encounter(
    catalogue: &Catalogue,
    monster: &str,
    rank: Rank,
    difficulty: usize,
    named_row: Option<usize>,
    requested: Option<u8>,
) -> Option<Selection> {
    d2r_bestiary::palette::select_encounter(&catalogue.tables, monster, rank, difficulty, named_row, requested)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "reads installed Zombie family models, encounter tables and shader containers"]
    fn installed_zombie_family_palettes() {
        use super::super::{boss_appearance::Encounter, load_monster_preview};

        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut catalogue = d2r_ui::bestiary::load_catalogue(
            &|path| game.read(path).map_err(|e| e.to_string()), None,
        ).unwrap();
        let expected_choices: Vec<_> = choices().collect();
        for (id, local) in [("zombie1", 2), ("zombie2", 3), ("zombie3", 4), ("zombie4", 5), ("zombie5", 6)] {
            assert_eq!(catalogue.tables.hd_dirs[id], "zombie1");
            let select = |rank, named, choice| select_encounter(&catalogue, id, rank, 0, named, choice).unwrap();
            assert_eq!(select(Rank::Normal, None, Some(29)), Selection { selector: local, random_default: None });
            let mut actor = load_monster_preview(&root, "zombie1", None, None,
                Some(Encounter::SourceVariant(local)), matches!(id, "zombie1" | "zombie2"), &wgpu::Limits::default()).unwrap();
            let appearance = actor.appearance.as_ref().unwrap();
            assert_eq!(appearance.entry, usize::from(local));
            assert_eq!(appearance.choice_selectors, expected_choices);
            let groups = appearance.swatches.as_ref().unwrap().groups();
            assert_eq!(groups.iter().map(|choice| choice.selector).collect::<Vec<_>>(), expected_choices);
            assert_eq!(groups.iter().map(|choice| u32::from(choice.roll_weight)).sum::<u32>(), 30);
            assert!(appearance.unmasked_groups.is_empty());
            assert_eq!(appearance.masked_groups.len(), 10);
            for rank in [Rank::Champion, Rank::Unique] {
                let selected = select(rank, None, Some(29));
                assert!(selected.random_default.is_some());
                assert_eq!(selected.selector, 29);
                assert!(actor.update_source_palette(selected.selector, false));
                let appearance = actor.appearance.as_ref().unwrap();
                assert_eq!((appearance.table.as_str(), appearance.entry), (RANDOM_TRANSFORMS, 21));
                assert!(actor.update_source_palette(local, false));
                assert_eq!(actor.appearance.as_ref().unwrap().entry, usize::from(local));
            }
        }
        let corpsefire = catalogue.tables.superuniques.find("Superunique", "Corpsefire").unwrap();
        for difficulty in 0..3 {
            assert_eq!(select_encounter(&catalogue, "zombie1", Rank::Unique, difficulty, Some(corpsefire), Some(29)),
                Some(Selection { selector: 25, random_default: None }));
        }
        for (difficulty, selector) in [2, 3, 4].into_iter().enumerate() {
            assert_eq!(select_encounter(&catalogue, "andariel", Rank::Normal, difficulty, None, Some(29)),
                Some(Selection { selector, random_default: None }));
        }
        // Installed named rows currently keep one Utrans in all difficulties. A modded
        // named row must still resolve the actual selected difficulty column.
        for (difficulty, (column, selector)) in [("Utrans", 11), ("Utrans(N)", 17), ("Utrans(H)", 24)].into_iter().enumerate() {
            let table = &mut catalogue.tables.superuniques;
            let col = table.col(column).unwrap();
            table.rows[corpsefire][col] = selector.to_string();
            assert_eq!(select_encounter(&catalogue, "zombie1", Rank::Unique, difficulty, Some(corpsefire), Some(29)),
                Some(Selection { selector, random_default: None }));
        }
    }

    #[test]
    #[ignore = "reads the installed catalogue, stock palette and actor materials"]
    fn installed_bestiary_elite_appearance() {
        use super::super::{
            boss_appearance::Encounter, load_monster_preview, preview_history_id,
        };
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let source = d2r_assets::gamefiles::require();
        let catalogue = d2r_ui::bestiary::load_catalogue(
            &|path| source.read(path).map_err(|e| e.to_string()),
            None,
        )
        .unwrap();
        let select = |id, rank, difficulty, row, choice| {
            select_encounter(&catalogue, id, rank, difficulty, row, choice).unwrap()
        };
        for (id, selector) in [
            ("wraith1", 2),
            ("wraith2", 3),
            ("wraith3", 4),
            ("wraith4", 5),
            ("wraith5", 6),
            ("wraith6", 2),
            ("wraith7", 2),
            ("wraith8", 2),
            ("wraith9", 2),
        ] {
            assert_eq!(
                select(id, Rank::Normal, 2, None, None),
                Selection {
                    selector,
                    random_default: None
                },
                "{id}"
            );
            assert_eq!(catalogue.tables.hd_dirs[id], "wraith1");
        }
        let ghost = select("wraith1", Rank::Champion, 2, None, None);
        assert_eq!(
            ghost,
            Selection {
                selector: 15,
                random_default: Some(15)
            }
        );
        assert_eq!(select("wraith1", Rank::Unique, 2, None, None), ghost);
        let defiler = select("putriddefiler3", Rank::Champion, 2, None, Some(21));
        assert_eq!(
            defiler,
            Selection {
                selector: 4,
                random_default: None
            }
        );
        let su = catalogue
            .tables
            .superuniques
            .find("Superunique", "Rakanishu")
            .unwrap();
        assert_eq!(
            select("fallen2", Rank::Normal, 2, None, None),
            Selection {
                selector: 3,
                random_default: None
            }
        );
        let rak = select("fallen2", Rank::Unique, 2, Some(su), Some(21));
        assert_eq!(
            rak,
            Selection {
                selector: 29,
                random_default: None
            }
        );

        let load = |dir, selector| {
            load_monster_preview(
                &root,
                dir,
                None,
                None,
                Some(Encounter::SourceVariant(selector)),
                false,
                &wgpu::Limits::default(),
            )
            .unwrap()
        };
        let mut actor = load("wraith1", 2);
        let mut before = vec![0; 17 * 1536];
        actor
            .appearance
            .as_ref()
            .unwrap()
            .write_palette(&mut before);
        assert_eq!(
            actor.appearance.as_ref().unwrap().choice_selectors,
            choices().collect::<Vec<_>>()
        );
        let swatches = actor.appearance.as_ref().unwrap().swatches.as_ref().unwrap().sample_now().groups.clone();
        assert_eq!(swatches.len(), 22, "Wraith effects read the raw selector: no stop merges");
        assert!(swatches.iter().all(|choice| choice.aliases.is_empty()));
        assert!(actor.update_source_palette(15, true));
        let look = actor.appearance.as_ref().unwrap();
        assert_eq!((look.table.as_str(), look.entry), (RANDOM_TRANSFORMS, 7));
        assert_eq!(actor.effects.as_ref().unwrap().color_variant, Some(15));
        let mut after = before.clone();
        look.write_palette(&mut after);
        assert_ne!(before, after);
        let start = 16 * 1536;
        assert_eq!(&after[start..start + 96], &after[start + 96..start + 192]);
        assert_eq!(&after[start..start + 96], &after[start + 192..start + 288]);
        assert_eq!(&before[..start], &after[..start]);
        assert_eq!(&before[start + 288..], &after[start + 288..]);
        assert_ne!(
            preview_history_id(80, 0, Some(2)),
            preview_history_id(80, 0, Some(15))
        );
        assert!(actor.update_source_palette(2, true));
        assert_eq!(actor.effects.as_ref().unwrap().color_variant, Some(2));
        actor.appearance.unwrap().write_palette(&mut after);
        assert_eq!(before, after);
        let rakanishu = load("fallen1", rak.selector);
        let appearance = rakanishu.appearance.as_ref().unwrap();
        assert_eq!(
            (appearance.table.as_str(), appearance.entry),
            (RANDOM_TRANSFORMS, 21)
        );
        assert!(!appearance.masked_groups.is_empty());
        assert!(!appearance.unmasked_groups.is_empty());
        let pose = rakanishu.set.pose("neutral", 0.).unwrap();
        for (mesh_index, mesh) in pose.meshes.iter().enumerate() {
            for group in &mesh.groups {
                let draw = (mesh_index, group.first_index);
                let masked = group
                    .maps
                    .get("MaskTexture")
                    .is_some_and(|mask| !mask.is_empty());
                assert_eq!(appearance.masked_groups.contains(&draw), masked);
                assert_eq!(appearance.unmasked_groups.contains(&draw), !masked);
            }
        }
    }

    /// Every installed class with the random elite branch, one load per HD body, one launch.
    #[test]
    #[ignore = "loads every random-elite HD body from the installed game"]
    fn installed_elite_palette_swatch_census() {
        use super::super::{boss_appearance::{Encounter, swatch::UNSAMPLED}, load_monster_preview};
        use std::collections::BTreeMap;
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let catalogue = d2r_ui::bestiary::load_catalogue(&|path| game.read(path).map_err(|e| e.to_string()), None).unwrap();
        let mut bodies: BTreeMap<String, (String, u8)> = BTreeMap::new();
        let ms = &catalogue.tables.monstats;
        for row in 0..ms.rows.len() {
            let id = ms.get(row, "Id");
            let Some(dir) = catalogue.tables.hd_dirs.get(id) else { continue };
            for difficulty in 0..3 {
                if let Some(Selection { random_default: Some(default), .. }) = select_encounter(&catalogue, id, Rank::Champion, difficulty, None, None) {
                    bodies.entry(dir.clone()).or_insert_with(|| (id.to_owned(), default));
                }
            }
        }
        println!("SWATCH_CENSUS bodies {}", bodies.len());
        let expected: Vec<u8> = choices().collect();
        let (mut published, mut unmasked, mut failed, mut merged, mut no_body) = (0, 0, Vec::new(), 0, Vec::new());
        for (dir, (id, default)) in &bodies {
            let zombie = matches!(dir.as_str(), "zombie1" | "zombie2");
            let actor = match load_monster_preview(&root, dir, None, None, Some(Encounter::SourceVariant(*default)), zombie, &wgpu::Limits::default()) {
                Ok(actor) => actor,
                // Catalogue rows without an installed HD body have nothing to color.
                Err(error) if error.contains("missing this actor's HD model") || error.contains("no visible body") => {
                    no_body.push(dir.clone());
                    continue;
                }
                Err(error) => { failed.push(format!("{dir} ({id}): load {error}")); continue; }
            };
            let Some(appearance) = actor.appearance.as_ref() else {
                unmasked += 1;
                println!("SWATCH_CENSUS {dir} ({id}) no masked source variant");
                continue;
            };
            let Some(job) = appearance.swatches.as_deref() else {
                failed.push(format!("{dir} ({id}): no swatches"));
                continue;
            };
            published += 1;
            let sampled = job.sample_now();
            let groups = &sampled.groups;
            let mut covered: Vec<u8> = groups.iter().flat_map(|c| std::iter::once(c.selector).chain(c.aliases.iter().copied())).collect();
            covered.sort_unstable();
            let mut sorted = expected.clone();
            sorted.sort_unstable();
            assert_eq!(covered, sorted, "{dir}: every reachable selector exactly once");
            for choice in groups {
                let faces: u8 = std::iter::once(choice.selector).chain(choice.aliases.iter().copied()).map(raw_faces).sum();
                assert_eq!(choice.roll_weight, faces, "{dir} {}", choice.selector);
            }
            assert_eq!(groups.iter().map(|c| u32::from(c.roll_weight)).sum::<u32>(), 30, "{dir}");
            assert_eq!(appearance.distinct_choice(*default).map(|s| groups.iter().any(|c| c.selector == s)), Some(true), "{dir}");
            let ui = &sampled.choices;
            assert!(std::ptr::eq(job.choices(), ui.as_slice()), "{dir}: published list is the cached sampled list");
            assert_eq!(ui.len(), groups.len());
            assert!(ui.iter().zip(groups).all(|(u, c)| u.selector == c.selector && u.roll_weight == c.roll_weight));
            if ui.iter().any(|u| u.colors == UNSAMPLED) { failed.push(format!("{dir} ({id}): colors not sampled")); }
            if groups.len() < 22 { merged += 1; }
            if sampled.covered == [false; 3] { assert_eq!(groups.len(), 1, "{dir}: no mask coverage, one body result"); }
            let summary: Vec<String> = groups.iter().zip(ui).map(|(c, u)| {
                let hex = u.colors.map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}")).join("/");
                if c.aliases.is_empty() { format!("{}:{}w{}", c.selector, hex, c.roll_weight) } else { format!("{}{:?}:{}w{}", c.selector, c.aliases, hex, c.roll_weight) }
            }).collect();
            println!("SWATCH_CENSUS {dir} ({id}) default {default} covered {:?} stops {} {}", sampled.covered, groups.len(), summary.join(" "));
        }
        println!("SWATCH_CENSUS published {published} merged {merged} unmasked {unmasked} no_hd_body {} {no_body:?} failed {}", no_body.len(), failed.len());
        for line in &failed { println!("SWATCH_CENSUS FAIL {line}"); }
        assert!(failed.is_empty());
    }
}
