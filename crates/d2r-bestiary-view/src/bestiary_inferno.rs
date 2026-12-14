//! The installed Sorceress Inferno cast owned by a hero preview, with no live input state.
use std::sync::Arc;

use d2r_assets::source::AssetSource;
use d2r_render::map_actor::{ActorSet, SORCERESS_ENTITY, StepLength};
use d2r_render::map_avatar::{SORCERESS_TIMELINES, skill_clip, skill_sequence};
use d2r_render::map_particles::{
    cast::{
        Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, Read,
        int, json_of, clip_release, tsv_rows, missile_unit_plan,
    },
    castapi::inferno::{Channel, INFERNO, inferno_plan},
    diablo::CLASSIC_HZ,
};

use super::channel_loop::{ChannelEdge, ChannelLoop};

#[path = "bestiary_inferno_fx.rs"]
mod fx;
pub(in crate::bestiary_view) use fx::{InfernoCue, InfernoPreview, InfernoResources};

const NEUTRAL: &str = "hth_neutral";
const SOUND: &str = "sorceress_inferno";

const HZ: f64 = CLASSIC_HZ as f64;
const STATES: &str = "data/hd/character/player/sorceress/sorceress_state_machine.json";

pub(in crate::bestiary_view) struct InfernoCast {
    pub actor: Arc<ActorSet>,
    plan: MissilePlan,
    opening: String,
    opening_s: f64,
    looping: String,
    loop_s: f64,
    neutral_s: f64,
    release_offset: [f32; 3],
    travel: String,
}

impl InfernoCast {
    pub(in crate::bestiary_view) fn load(
        source: &mut dyn AssetSource,
        read: Read<'_>,
    ) -> Result<Self, String> {
        let (plan, skill) = inferno_plan(read, INFERNO, "Inferno")?;
        for (key, value) in [
            ("charclass", "sor"), ("anim", "SQ"), ("repeat", "1"), ("srvstfunc", "11"),
            ("cltstfunc", "15"), ("cltdofunc", "24"), ("castoverlay", ""), ("stsound", ""),
        ] {
            if skill.get(key).map_or("", String::as_str) != value {
                return Err(format!("Inferno has an unsupported source field {key}"));
            }
        }
        let states = json_of(read, STATES)?;
        let timelines = json_of(read, SORCERESS_TIMELINES)?;
        let (_, clip) = skill_clip(&states, INFERNO, "SQ")?;
        let (sequence, _) = skill_sequence(&states, &timelines, &skill, INFERNO, &clip)?
            .ok_or("Inferno has no installed two-step cast")?;
        let [open, hold] = sequence.as_slice() else {
            return Err("Inferno has an unexpected cast sequence".into());
        };
        let StepLength::Seconds(cut) = open.length else {
            return Err("Inferno opening has no transition event".into());
        };
        if !matches!(hold.length, StepLength::Held) || open.clip != clip {
            return Err("Inferno has no installed held clip".into());
        }
        let release = clip_release(&timelines, &hold.clip)?;
        // The generic release in hth_cast is after the sequence has cut to hth_skill2.
        let uses_current_position = timelines["timelines"][&hold.clip]["animationEvents"]
            .as_array().into_iter().flatten().filter(|event| event["type"] == "AnimationReleasePoint")
            .flat_map(|event| event["eventParams"].as_array().into_iter().flatten())
            .any(|param| param["parameterName"] == "useCurrentPosition" && param["value"] == true);
        if release.time != 0. || !release.bone.is_empty() || !uses_current_position
            || !(cut.is_finite() && cut > 0.)
            || plan.track_transition.is_none_or(|seconds| !seconds.is_finite() || seconds <= 0.)
        {
            return Err("Inferno's played release or original track is unresolved".into());
        }
        let travel = flight_sound(read, &plan)?;
        let actor = Arc::new(ActorSet::load(
            source, SORCERESS_ENTITY, "lit", &[NEUTRAL, &open.clip, &hold.clip], 0,
        ).map_err(|error| error.to_string())?);
        let duration = |key| actor.duration(key).map(f64::from).map_err(|error| error.to_string());
        let (open_s, loop_s, neutral_s) = (duration(&open.clip)?, duration(&hold.clip)?, duration(NEUTRAL)?);
        if f64::from(cut) > open_s || loop_s <= 0. || neutral_s <= 0. {
            return Err("Inferno source clip durations are invalid".into());
        }
        Ok(Self {
            actor, plan, opening: open.clip.clone(), opening_s: f64::from(cut),
            looping: hold.clip.clone(), loop_s, neutral_s, release_offset: release.offset, travel,
        })
    }

    fn timeline(&self) -> Timeline {
        Timeline::new(self.opening_s)
    }

    pub(in crate::bestiary_view) fn pose(&self, timeline: &Timeline, elapsed: f64) -> (&str, f32) {
        match timeline.pose_time(elapsed) {
            PoseTime::Opening(age) => (&self.opening, age as f32),
            PoseTime::Looping(age) => (&self.looping, age.rem_euclid(self.loop_s) as f32),
            PoseTime::Neutral(age) => (NEUTRAL, age.rem_euclid(self.neutral_s) as f32),
        }
    }

    pub(in crate::bestiary_view) fn receiver_distance(&self) -> f32 {
        // Place the showcase receiver inside the original flame path.
        (self.plan.range_s() * self.plan.speed_world_per_s * 0.8)
            .min(super::DEFAULT_TARGET_HD)
    }
}

fn flight_sound(read: Read<'_>, plan: &MissilePlan) -> Result<String, String> {
    let missiles = tsv_rows(&read(MISSILES_TXT)?);
    let map = json_of(read, MISSILES_JSON)?;
    for (id, name) in [(60, "infernoflame1"), (61, "infernoflame2")] {
        let row = missiles.iter().find(|row| int(row, "*ID") == Some(id)
            && row.get("Missile").is_some_and(|missile| missile == name))
            .ok_or("original Inferno flame row missing")?;
        let variant = missile_unit_plan(read, &map, row, INFERNO, "Inferno", Creation::Single, 0)?;
        if variant.program != plan.program || variant.offset != plan.offset
            || variant.track_transition != plan.track_transition || variant.vel != plan.vel
            || row.get("TravelSound").is_none_or(|sound| sound != SOUND)
        {
            return Err(format!("Inferno flame {id} has a different program, track, or travel sound"));
        }
    }
    let sounds = tsv_rows(&read("data/global/excel/sounds.txt")?);
    let find = |name| sounds.iter().find(|row| row.get("Sound").is_some_and(|sound| sound == name));
    let redirect = find(SOUND).and_then(|row| row.get("Redirect"))
        .filter(|name| name.as_str() == "sorceress_inferno_hd")
        .ok_or("Inferno original HD sound redirect missing")?;
    if find(redirect.as_str()).is_none_or(|row| int(row, "Loop") != Some(1) || int(row, "Tracking") != Some(1)) {
        return Err("Inferno HD travel sound is not an original tracking loop".into());
    }
    Ok(SOUND.into())
}

#[derive(Clone, Copy)]
pub(in crate::bestiary_view) struct Timeline {
    channel: ChannelLoop,
    opening_s: f64,
    hold_ticks: u64,
    period: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PoseTime {
    Opening(f64),
    Looping(f64),
    Neutral(f64),
}

impl Timeline {
    fn new(opening_s: f64) -> Self {
        let channel = ChannelLoop::new();
        let mut transitions = channel.transitions(Some(0), u64::MAX);
        let (hold_ticks, ChannelEdge::Release) = transitions.next().expect("channel release") else {
            unreachable!("first channel transition after its start is a release");
        };
        let (period, ChannelEdge::Start) = transitions.next().expect("next channel cycle") else {
            unreachable!("the next channel transition starts its following cycle");
        };
        Self { channel, opening_s, hold_ticks, period }
    }

    fn tick_at(self, elapsed: f64) -> Option<u64> {
        let channel_age = elapsed - self.opening_s;
        (channel_age >= 0.).then(|| (channel_age * HZ + 1e-8).floor() as u64)
    }

    fn start_of(self, tick: u64) -> f64 {
        self.opening_s + tick as f64 / HZ
    }

    fn emissions(self, previous: Option<u64>, now: u64) -> impl Iterator<Item = u64> {
        let first = previous.map_or(0, |tick| tick.saturating_add(1));
        (first..=now).filter(move |&tick| {
            let sample = self.channel.sample(tick);
            previous != Some(tick) && (sample.local_tick == 0 || Channel { release_frame: 0 }
                .frame(sample.local_tick, sample.emitting, true).0)
        })
    }

    fn pose_time(self, elapsed: f64) -> PoseTime {
        let Some(tick) = self.tick_at(elapsed) else {
            return PoseTime::Opening(elapsed.max(0.));
        };
        let sample = self.channel.sample(tick);
        let since_release = elapsed - self.start_of(sample.cycle * self.period);
        if sample.emitting {
            return PoseTime::Looping(since_release.max(0.));
        }
        let until_release = self.period as f64 / HZ - since_release;
        if until_release <= self.opening_s {
            return PoseTime::Opening((self.opening_s - until_release).max(0.));
        }
        PoseTime::Neutral(since_release - self.hold_ticks as f64 / HZ)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inferno_showcase_uses_one_shared_channel_and_source_cadence() {
        let timeline = Timeline::new(0.266666681);
        assert_eq!((timeline.hold_ticks, timeline.period), (125, 175));
        let expected: Vec<_> = (0..=124).step_by(2).chain((175..=299).step_by(2)).collect();
        for fps in [12, 25, 60, 144] {
            let mut previous = None;
            let mut births = Vec::new();
            for frame in 0..=13 * fps {
                let elapsed = f64::from(frame) / f64::from(fps);
                if let Some(tick) = timeline.tick_at(elapsed) {
                    births.extend(timeline.emissions(previous, tick));
                    previous = Some(tick);
                }
            }
            assert_eq!(births, expected, "fps {fps}");
        }
        assert_eq!(timeline.emissions(None, 174).count(), 63);
        assert_eq!(timeline.emissions(Some(123), 175).collect::<Vec<_>>(), [124, 175]);
        assert_eq!(timeline.emissions(Some(175), 175).count(), 0);
        assert_eq!(timeline.pose_time(0.), PoseTime::Opening(0.));
        assert_eq!(timeline.pose_time(timeline.start_of(0)), PoseTime::Looping(0.));
        assert!(matches!(timeline.pose_time(timeline.start_of(126)), PoseTime::Neutral(_)));
        assert!(matches!(timeline.pose_time(timeline.start_of(172)), PoseTime::Opening(_)));
        assert_eq!(timeline.pose_time(timeline.start_of(175)), PoseTime::Looping(0.));
    }
}
