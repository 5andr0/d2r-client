//! Preview-local adapters for installed monster skills. Nothing here casts into the live map.

use std::collections::BTreeMap;

use d2r_render::map_actor::{ActorSet, StepLength};
use d2r_render::map_avatar::{
    DIABLO_TIMELINES, DIAB_RUN, DiabRunStrike, HD_PER_S_PER_VELOCITY, MONSEQ_TXT, MONSTATS2_TXT,
    SKILLS_TXT, diab_run_on, diablo_run_strike, diab_run_strike_on, diablo_run_velocity,
    skill_clip, skill_sequence,
};
use d2r_render::map_particles::cast::{Read, json_of, tsv_rows};

#[cfg(test)]
#[path = "bestiary_skill_census.rs"]
mod census;
#[path = "bestiary_skull.rs"]
pub(super) mod skull;
#[path = "bestiary_diablo.rs"]
pub(super) mod diablo;
#[path = "bestiary_channel_loop.rs"]
pub(super) mod channel_loop;
#[path = "bestiary_cast_repeat.rs"]
mod cast_repeat;
pub(super) use cast_repeat::CastPose;
#[path = "bestiary_inferno.rs"]
pub(super) mod inferno;
#[path = "bestiary_andariel.rs"]
pub(super) mod andariel;
#[path = "bestiary_overlay_clock.rs"]
mod overlay_clock;
#[path = "bestiary_duriel.rs"]
pub(super) mod duriel;
#[path = "bestiary_mephisto.rs"]
pub(super) mod mephisto;
#[path = "bestiary_arrow.rs"]
pub(super) mod arrow;
#[path = "bestiary_shaman.rs"]
pub(super) mod shaman;
#[path = "bestiary_effect_preview.rs"]
mod effect_preview;
#[path = "bestiary_glacial.rs"]
pub(super) mod glacial;
#[path = "bestiary_succubus.rs"]
pub(super) mod succubus;
#[path = "bestiary_frost_nova.rs"]
pub(super) mod frost_nova;
#[path = "bestiary_curse.rs"]
pub(super) mod curse;
#[path = "bestiary_reuse.rs"]
pub(super) mod reuse;
#[path = "bestiary_mode_missile.rs"]
pub(super) mod mode_missile;
#[cfg(test)]
#[path = "bestiary_flight_fidelity.rs"]
mod flight_fidelity;

pub(super) const DIAB_RUN_MODE: &str = "seq_diablorun";
/// Preview target placement follows the existing 30 HD default in the gameplay cast script.
pub(super) const DEFAULT_TARGET_HD: f32 = 30.0;
const DIABLO_STATES: &str = "data/hd/character/enemy/diablo/diablo_state_machine.json";
const MONSTATS: &str = "data/global/excel/monstats.txt";

/// Candidates whose source adapters this build supplies. Runtime preparation can still report a
/// specific missing source dependency for a selected entry.
pub(super) fn supports(monster: &str, name: &str, mode: &str) -> bool {
    (matches!(monster, "diablo" | "diabloclone" | "uberdiablo") && name == "DiabRun" && mode == DIAB_RUN_MODE && diab_run_on())
        || (matches!(monster, "doomknight2" | "doomknight3" | "dkmag1" | "dkmag2" | "dkmag3") && name == "DoomKnightMissile" && mode == "S1")
}

type Row = BTreeMap<String, String>;

fn cell<'a>(row: &'a Row, col: &str) -> &'a str {
    row.get(col).map_or("", String::as_str)
}

fn find<'a>(rows: &'a [Row], col: &str, key: &str) -> Option<&'a Row> {
    rows.iter().find(|row| cell(row, col).eq_ignore_ascii_case(key))
}

fn installed_state_machine(read: Read<'_>, entity: &str) -> Result<String, String> {
    let definition = json_of(read, entity)?;
    definition["entities"].as_array().into_iter().flatten()
        .flat_map(|entity| entity["components"].as_array().into_iter().flatten())
        .find(|component| component["type"] == "UnitRootComponent")
        .and_then(|component| component["state_machine_filename"].as_str())
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("{entity}: no installed skill state machine"))
}

fn installed_skill_clip(read: Read<'_>, entity: &str, id: u16, mode: &str) -> Result<String, String> {
    skill_clip(&json_of(read, &installed_state_machine(read, entity)?)?, u32::from(id), mode).map(|(_, clip)| clip)
}

struct Step {
    clip: String,
    cycle_s: f32,
    span_s: f32,
}

impl Step {
    fn pose_s(&self, seconds: f32) -> f32 {
        seconds.rem_euclid(self.cycle_s)
    }
}

/// Target distance is a preview-stage input, in HD world units. The dispatcher comes from the
/// gameplay sequence and velocity readers. The open preview floor has a straight path to its goal.
pub(super) struct DiabRun {
    steps: [Step; 3],
    pub(super) speed: f32,
    pub(super) start_sound: Option<String>,
    pub(super) strike: Option<DiabRunStrike>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RunPose<'a> {
    pub(super) clip: &'a str,
    pub(super) seconds: f32,
    pub(super) duration: f32,
    pub(super) distance: f32,
    pub(super) cycle: u64,
}

impl RunPose<'_> {
    /// Under one selection serial, each completed charge contributes a full target distance.
    pub(super) fn displacement_hd(&self, direction_xz: [f32; 2], target_distance_hd: f32) -> [f64; 2] {
        let traveled = self.cycle as f64 * f64::from(target_distance_hd) + f64::from(self.distance);
        direction_xz.map(|axis| f64::from(axis) * traveled)
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum RunEvent<'a> {
    Start { sound: Option<&'a str> },
    Strike { sequence_frame: i32 },
}

impl DiabRun {
    pub(super) fn load(read: Read<'_>, monster: &str, actor: &ActorSet) -> Result<Self, String> {
        Self::from_source(read, monster, |clip| actor.duration(clip).map_err(|e| e.to_string()))
    }

    fn from_source(read: Read<'_>, monster: &str, duration: impl Fn(&str) -> Result<f32, String>) -> Result<Self, String> {
        if !diab_run_on() {
            return Err("DiabRun is disabled by D2R_DIABRUN".into());
        }
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "*Id", &DIAB_RUN.to_string()).ok_or("skills.txt has no DiabRun (198)")?;
        let monstats = tsv_rows(&read(MONSTATS)?);
        let row = find(&monstats, "Id", monster).ok_or_else(|| format!("monstats.txt has no {monster}"))?;
        if !(1..=8).any(|i| cell(row, &format!("Skill{i}")) == cell(skill, "skill") && cell(row, &format!("Sk{i}mode")) == DIAB_RUN_MODE) {
            return Err(format!("{monster} has no installed DiabRun sequence slot"));
        }
        let states = json_of(read, DIABLO_STATES)?;
        let timelines = json_of(read, DIABLO_TIMELINES)?;
        let (_, first) = skill_clip(&states, DIAB_RUN, DIAB_RUN_MODE)?;
        let (sequence, _) = skill_sequence(&states, &timelines, skill, DIAB_RUN, &first)?
            .ok_or("DiabRun has no installed HD skill sequence")?;
        let sequence: [_; 3] = sequence.try_into().map_err(|_| "DiabRun requires start, run and stop steps")?;
        if !matches!([&sequence[0].length, &sequence[1].length, &sequence[2].length], [StepLength::Plays(_) | StepLength::Seconds(_), StepLength::Held, StepLength::Plays(_) | StepLength::Seconds(_)]) {
            return Err("DiabRun has no held middle step with bounded start and stop".into());
        }
        let [start, run, stop] = sequence.map(|step| -> Result<Step, String> {
            let cycle_s = duration(&step.clip)?;
            let span_s = match step.length {
                StepLength::Plays(count) => cycle_s * count as f32,
                StepLength::Seconds(seconds) | StepLength::Stretched(seconds) => seconds,
                StepLength::Held => cycle_s,
            };
            if !cycle_s.is_finite() || cycle_s <= 0.0 || !span_s.is_finite() || span_s <= 0.0 {
                return Err(format!("DiabRun invalid duration for {}", step.clip));
            }
            Ok(Step { clip: step.clip, cycle_s, span_s })
        });
        let speed = diablo_run_velocity(skill)? * HD_PER_S_PER_VELOCITY;
        let strike = if diab_run_strike_on() {
            let monseq = tsv_rows(&read(MONSEQ_TXT)?);
            let monstats2 = tsv_rows(&read(MONSTATS2_TXT)?);
            let monster = find(&monstats2, "Id", cell(row, "MonStatsEx")).ok_or("monstats2.txt has no linked Diablo profile")?;
            Some(diablo_run_strike(skill, &monseq, DIAB_RUN_MODE, monster)?)
        } else {
            None
        };
        let sound = cell(skill, "stsound");
        Ok(Self { steps: [start?, run?, stop?], speed, start_sound: (!sound.is_empty()).then(|| sound.into()), strike })
    }

    pub(super) fn first_clip(&self) -> &str {
        &self.steps[0].clip
    }

    pub(super) fn cycle_s(&self, distance: f32) -> f32 {
        self.steps[0].span_s + distance / self.speed + self.steps[2].span_s
    }

    pub(super) fn strike_s(&self, distance: f32) -> Option<f32> {
        let stop = &self.steps[2];
        self.strike.map(|strike| self.steps[0].span_s + distance / self.speed + strike.fraction() * stop.span_s)
    }

    /// Report only events from the execution being displayed. Obsolete cycles after a delay are
    /// discarded so reopening or catching up cannot dump earlier skill audio into the preview.
    pub(super) fn events(&self, previous_s: Option<f32>, elapsed_s: f32, distance: f32) -> Vec<RunEvent<'_>> {
        let cycle_s = self.cycle_s(distance);
        let cycle_start = (elapsed_s / cycle_s).floor() * cycle_s;
        let crossed = |at: f32| previous_s.is_none_or(|previous| previous < at) && elapsed_s >= at;
        let mut events = Vec::new();
        if crossed(cycle_start) {
            events.push(RunEvent::Start { sound: self.start_sound.as_deref() });
        }
        if let Some((strike_s, strike)) = self.strike_s(distance).zip(self.strike)
            && crossed(cycle_start + strike_s)
        {
            events.push(RunEvent::Strike { sequence_frame: strike.event_frame });
        }
        events
    }

    pub(super) fn sample(&self, elapsed: f32, distance: f32) -> RunPose<'_> {
        let [start, run, stop] = &self.steps;
        let charged_s = distance / self.speed;
        let cycle_s = self.cycle_s(distance);
        let cycle = (elapsed / cycle_s).floor() as u64;
        let phase = elapsed.rem_euclid(cycle_s);
        let (step, seconds, moved) = if phase < start.span_s {
            (start, phase, 0.0)
        } else if phase < start.span_s + charged_s {
            let run_s = phase - start.span_s;
            (run, run_s, run_s * self.speed)
        } else {
            (stop, phase - start.span_s - charged_s, distance)
        };
        RunPose { clip: &step.clip, seconds: step.pose_s(seconds), duration: step.cycle_s, distance: moved, cycle }
    }
}
