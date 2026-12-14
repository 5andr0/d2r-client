//! Duriel's slot-two melee sequence. Classic events determine contact and the HD skill state supplies its own pose and swing sounds.
use super::{
    ActorSet, Attack, D2Seed, MONSEQ_TXT, MONSTATS, MONSTATS2_TXT, Melee,
    PreviewTarget, Read, SKILLS_TXT, cell, find, impact_names, installed_skill_clip, int,
    tsv_rows,
};

pub(in crate::bestiary_view) fn supports(monster: &str, id: u16, slot: u8) -> bool {
    matches!(monster, "duriel" | "uberduriel") && (id, slot) == (10, 2)
}

pub(in crate::bestiary_view) struct Cast {
    pub clip: String,
    duration: f32,
    idle: f32,
    period: f64,
    contacts: Vec<f64>,
    melee: Melee,
    crit: i32,
    impacts: [Vec<String>; 2],
}
impl Cast {
    pub(in crate::bestiary_view) fn load(
        read: Read<'_>,
        monster: &str,
        slot: u8,
        entity: &str,
        actor: &ActorSet,
    ) -> Result<Self, String> {
        let monsters = read(MONSTATS)?;
        let rows = tsv_rows(&monsters);
        let m = find(&rows, "Id", monster).ok_or("missing Duriel row")?;
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "skill", cell(m, "Skill2")).ok_or("missing Duriel Jab")?;
        if !supports(monster, 10, slot)
            || int(skill, "*Id") != Some(10)
            || cell(m, "Sk2mode") != "seq_durieljab"
            || (int(skill, "srvstfunc"), int(skill, "srvdofunc")) != (Some(5), Some(7))
            || !cell(skill, "ToHitCalc").is_empty()
            || cell(skill, "range") != "h2h"
        {
            return Err("unsupported Duriel Jab source".into());
        }
        let rank = int(m, "Sk2lvl")
            .filter(|&v| v > 0)
            .ok_or("missing Jab rank")?;
        let bonus = int(skill, "ToHit").ok_or("missing Jab attack bonus")?
            + (rank - 1) * int(skill, "LevToHit").ok_or("missing Jab level bonus")?;
        let melee = Melee::load(read, &monsters, m, monster, Attack::Jab(bonus))?;
        let seq = tsv_rows(&read(MONSEQ_TXT)?);
        let animdata = read(super::ANIMDATA)?;
        let speed = |mode: &str| {
            super::read_animdata(&animdata, &format!("{}{mode}HTH", cell(m, "Code")))
                .map(|a| a.speed)
        };
        let rate = speed("A1")?;
        if rate == 0 || speed("A2")? != rate {
            return Err("unsupported mixed Duriel Jab sequence rates".into());
        }
        // The sequence clock indexes rows. The frame field within each row indexes a pose in A1 or A2.
        let contacts: Vec<_> = seq
            .iter()
            .filter(|r| cell(r, "sequence") == cell(m, "Sk2mode"))
            .enumerate()
            .filter(|(_, r)| int(r, "event") == Some(1))
            .map(|(tick, _)| {
                f64::from(super::event_tick(tick as u32, rate).expect("nonzero sequence rate"))
                    / 25.
            })
            .collect();
        let clip = installed_skill_clip(read, entity, 10, "SQ")?;
        let duration = actor.duration(&clip).map_err(|e| e.to_string())?;
        let idle = actor.duration("neutral").map_err(|e| e.to_string())?;
        if clip != "jab"
            || contacts.is_empty()
            || contacts.last().copied().unwrap_or_default() >= f64::from(duration)
            || idle <= 0.
        {
            return Err("incomplete Duriel Jab sequence or clip".into());
        }
        let ext = tsv_rows(&read(MONSTATS2_TXT)?);
        let body = find(&ext, "Id", cell(m, "MonStatsEx")).ok_or("missing Duriel body")?;
        let class = int(body, "HitClass").ok_or("missing Duriel melee hit class")?;
        let crit = int(m, "Crit").ok_or("missing Duriel critical chance")?;
        let impacts = [
            impact_names(read, i64::from(class))?,
            impact_names(read, i64::from(class | 0x10))?,
        ];
        Ok(Self {
            clip,
            duration,
            idle,
            period: f64::from(duration) + f64::from(idle),
            contacts,
            melee,
            crit,
            impacts,
        })
    }
    pub(in crate::bestiary_view) fn distance(&self) -> f32 {
        self.melee.distance()
    }
    pub(in crate::bestiary_view) fn pose(&self, elapsed: f64) -> (&str, f32) {
        let phase = elapsed.rem_euclid(self.period);
        if phase < f64::from(self.duration) {
            (&self.clip, phase as f32)
        } else {
            (
                "neutral",
                ((phase - f64::from(self.duration)) as f32) % self.idle,
            )
        }
    }
}
pub(in crate::bestiary_view) struct Playback {
    serial: u64,
    prev: f64,
    seed: D2Seed,
}
impl Playback {
    pub(in crate::bestiary_view) fn new(serial: u64) -> Self {
        Self {
            serial,
            prev: -1.,
            seed: D2Seed::for_unit(serial, 10),
        }
    }
    pub(in crate::bestiary_view) fn advance(
        &mut self,
        cast: &Cast,
        serial: u64,
        elapsed: f64,
        caster: [f32; 3],
        target: PreviewTarget,
        mut hit: impl FnMut(f64, &[String]),
    ) -> Result<(), String> {
        if serial != self.serial {
            *self = Self::new(serial);
        }
        if !elapsed.is_finite() || elapsed < 0. || elapsed < self.prev {
            return Err("invalid Duriel Jab clock".into());
        }
        for cycle in (self.prev.max(0.) / cast.period) as u64..=(elapsed / cast.period) as u64 {
            for &contact in &cast.contacts {
                let at = cycle as f64 * cast.period + contact;
                if self.prev < at && at <= elapsed && cast.melee.hit(&mut self.seed, caster, target)
                {
                    let critical =
                        d2r_render::map_player_hit::roll_crit(&mut self.seed, cast.crit);
                    hit(at, &cast.impacts[usize::from(critical)]);
                }
            }
        }
        self.prev = elapsed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_ui::bestiary::Bestiary;
    use std::sync::Arc;

    #[test]
    #[ignore = "uses installed stock and Uber Duriel rows and ordinary Bestiary picker"]
    fn installed_duriel_jab_markers_and_contacts() {
        let repo = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut picker = Bestiary::default();
        picker.reader = Some(Arc::new(move |path| {
            game.read(path).map_err(|e| e.to_string())
        }));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let read = picker.reader.clone().unwrap();
        for monster in ["duriel", "uberduriel"] {
            assert!(picker.select_by_name(monster));
            assert!(picker.pick_skill(1));
            assert!(picker.pick_skill(2));
            let dir = &picker.catalogue().unwrap().tables.hd_dirs[monster];
            let actor = crate::bestiary_view::load_preview_actor(
                &repo,
                dir,
                None,
                None,
                &wgpu::Limits::default(),
            )
            .unwrap();
            let cast = Cast::load(&*read, monster, 2, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(cast.contacts, vec![3. / 25., 9. / 25., 12. / 25.]);
            let timelines: serde_json::Value = serde_json::from_slice(
                &read("data/hd/character/enemy/duriel/animation/combined.timelines").unwrap(),
            )
            .unwrap();
            let swings: Vec<_> = timelines["timelines"][&cast.clip]["animationEvents"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|event| event["type"] == "PlaySoundById")
                .map(|event| {
                    let params = event["eventParams"].as_array().unwrap();
                    let cue = params.iter().find(|p| p["parameterName"] == "id").unwrap()["value"]
                        .as_str()
                        .unwrap();
                    (event["eventTimestamp"].as_f64().unwrap() as f32, cue)
                })
                .collect();
            assert_eq!(
                swings,
                [(0., "duriel_swing_hd1"), (0.200000033, "duriel_swing_hd1")]
            );
            assert_eq!(cast.distance(), 6.);
            assert_eq!(cast.pose(0.).0, "jab");
            assert_eq!(cast.pose(f64::from(cast.duration)).0, "neutral");
            assert_eq!(cast.pose(cast.period).0, "jab");
            let target = PreviewTarget {
                position_hd: [0., 0., cast.distance()],
                size: 2,
                alive: true,
                hostile: true,
                attackable: true,
            };
            let end = cast.period * 2. + f64::from(cast.duration);
            let sample = |times: Vec<f64>| {
                let mut play = Playback::new(1);
                let mut hits = Vec::new();
                for time in times {
                    play.advance(&cast, 1, time, [0.; 3], target, |at, _| hits.push(at))
                        .unwrap();
                }
                hits
            };
            let coarse = sample(vec![end, end]);
            let mut oracle = D2Seed::for_unit(1, 10);
            let mut expected = Vec::new();
            for cycle in 0..3 {
                for &at in &cast.contacts {
                    if cast.melee.hit(&mut oracle, [0.; 3], target) {
                        d2r_render::map_player_hit::roll_crit(&mut oracle, cast.crit);
                        expected.push(cycle as f64 * cast.period + at);
                    }
                }
            }
            assert!(!expected.is_empty());
            assert_eq!(coarse, expected);
            for hz in [12., 25., 60., 144.] {
                let mut times: Vec<_> =
                    (0..=(end * hz) as u32).map(|n| f64::from(n) / hz).collect();
                times.push(end);
                assert_eq!(sample(times), expected);
            }
            let mut play = Playback::new(1);
            for invalid in [
                PreviewTarget {
                    position_hd: [0., 0., 100.],
                    ..target
                },
                PreviewTarget {
                    attackable: false,
                    ..target
                },
                PreviewTarget {
                    alive: false,
                    ..target
                },
                PreviewTarget {
                    hostile: false,
                    ..target
                },
            ] {
                play.advance(
                    &cast,
                    1,
                    play.prev.max(0.) + cast.period,
                    [0.; 3],
                    invalid,
                    |_, _| panic!("invalid contact"),
                )
                .unwrap();
            }
            play.advance(&cast, 2, 0., [0.; 3], target, |_, _| {
                panic!("stale contact")
            })
            .unwrap();
            assert_eq!(play.seed.lo, D2Seed::for_unit(2, 10).lo);
            assert!(picker.pick_anim("NU"));
            assert!(picker.pick_skill(3));
            println!(
                "BE5 {monster} Jab slot2 rank15: {:?}, clip {}s, hit chance {}%, accepted {:?}",
                cast.contacts, cast.duration, cast.melee.chance, expected
            );
        }
    }
}
