//! Use 282 through the stage's CPU receiver, including zero-time holds and replay.
//! Device submission, model coverage and visible appearance are separate checks.
use super::{root, seam::{DURIEL_DEATH, DurielProjection}, check_program};
use d2r_particles::{decal_slots::DecalTextures, decal::{DecalSlots, NO_SLOT, write_record}};
use d2r_render::{map_lights, map_particle_decals as pd, terrain_decals::{FrameDecals, prepend}};
use std::{collections::BTreeMap, time::Duration};

/// The check rounds each absolute capture instant to nanoseconds. The view then
/// samples the actor pose as f32. Rounding just the interval changes VM ticks.
fn pose(start: u32, index: u32, duration: f64) -> (u64, f64) {
    let at = |n| Duration::from_secs_f64(f64::from(n) / 60.);
    let elapsed = (at(start + index) - at(start)).as_secs_f64();
    ((elapsed / duration) as u64, f64::from((elapsed % duration) as f32))
}

#[derive(Default)]
struct Receiver {
    packed: FrameDecals,
    // Tick identity is independent of which fixed-clock sample reached it.
    by_tick: BTreeMap<u64, Vec<[u8; 112]>>,
}

impl Receiver {
    fn submit(&mut self, run: &mut DurielProjection, slots: &DecalSlots,
        clock: Option<((u64, u64), f64)>) -> Option<u64>
    {
        self.packed.begin();
        let base = map_lights::pack(&[], None, &run.view).unwrap();
        let Some(frame) = run.frame(clock).unwrap() else {
            assert!(self.packed.records().is_empty());
            assert_eq!(prepend(&base, self.packed.records()).unwrap(), base);
            return None;
        };
        let tick = frame.tick;
        let expected = if tick == 1 { 0 } else { 3 };
        let receipt = self.packed.add_traced(DURIEL_DEATH, &run.renderers, &frame.samples, &frame.world, &run.view);
        assert_eq!((receipt.projected_records, receipt.accepted.len(), receipt.withheld, self.packed.withheld),
            (expected, expected, 0, 0), "tick {tick}");
        assert_eq!((frame.enabled.len(), frame.samples.len()), (expected, expected));
        let attachment = pd::attachment(&frame.world, &run.view);
        let records = self.packed.records();
        assert_eq!(records.len(), expected);
        for (i, accepted) in receipt.accepted.iter().enumerate() {
            let sample = &frame.samples[i];
            assert_eq!((accepted.record, accepted.layer, accepted.renderer, accepted.particle), (i, 3, 0, sample.particle));
            assert_eq!((accepted.uid, accepted.slot), (i as i32, i as i32));
            assert!(frame.enabled.contains(&(accepted.uid, accepted.slot)));
            assert_eq!(accepted.texture_indices, slots.indices);
            // Preserve all source fields, including the changing dimensions,
            // direction and threshold. No pixel or size override in this check.
            assert_eq!(records[i], write_record(&sample.inputs, slots, &attachment));
        }
        let grid = prepend(&base, records).unwrap();
        assert_eq!(grid.decals() as usize, expected);
        for (i, record) in records.iter().enumerate() {
            assert_eq!(&grid.grid[i * 4..][..4], &(7 * i as u32).to_le_bytes());
            assert_eq!(&grid.data[i * 112..][..112], record);
        }
        assert_eq!(&grid.data[expected * 112..], base.data.as_slice());
        let reference = self.by_tick.entry(tick).or_insert_with(|| records.to_vec());
        assert_eq!(records, reference.as_slice(), "changed projection at VM tick {tick}");
        Some(tick)
    }
}

#[test]
fn installed_duriel_time_zero_projection() {
    let game = d2r_assets::gamefiles::require();
    check_program(game, DURIEL_DEATH,
        "ead471e5a83ab536b4496e91ffd4e0d1e1839adc5693e61f997aafdcb3579e3f", check_duriel_time_zero_projection);
}

fn check_duriel_time_zero_projection() {
    let mut run = DurielProjection::load(&root()).unwrap();
    let duration = run.duration;
    assert_eq!(duration, 1.633333444595337);
    assert_eq!(run.renderers.iter().map(|r| (r.layer, r.renderer)).collect::<Vec<_>>(), [(3, 0), (5, 0)]);
    let cache = &run.renderers[0].cache;
    assert_eq!(cache, &run.renderers[1].cache);
    assert_eq!(cache.channels, [true, true, false, true, false]);
    assert!(!cache.reads_emissive());
    let mut textures = DecalTextures::default();
    let bindings = pd::bind_slots(&run.renderers, &mut textures);
    let slots = &bindings[0];
    assert_eq!(slots.indices, bindings[1].indices);
    assert_eq!(slots.indices.map(|s| s != NO_SLOT), [true, true, true, true, false, true, false, false]);
    let mut receiver = Receiver::default();
    for phase in 0..3 {
        let serial = 1 + u64::from(phase) * 4;
        let mut ticks = Vec::new();
        for index in 0..110 {
            let (cycle, time) = pose(phase, index, duration);
            let tick = receiver.submit(&mut run, slots, Some(((serial, cycle), time))).unwrap();
            assert_eq!(tick, (time * 60.).floor() as u64 + 1);
            ticks.push(tick);
        }
        assert_eq!(&ticks[..4], &[[1, 2, 2, 4], [1, 1, 2, 4], [1, 2, 3, 4]][phase as usize]);
        assert_eq!(&ticks[97..102], &[98, 98, 1, 2, 3]);
        let active = ticks.iter().filter(|&&t| t > 1).count();
        assert_eq!(active, [108, 107, 108][phase as usize]);
        // The view passes no clock during NU and with no cinematic receiver.
        // Re-enter DT on the continuing capture clock after three NU draws.
        for _ in 0..3 { assert_eq!(receiver.submit(&mut run, slots, None), None); }
        let mut replay = Vec::new();
        for index in 0..4 {
            let (cycle, time) = pose(phase + 113, index, duration);
            replay.push(receiver.submit(&mut run, slots, Some(((serial + 2, cycle), time))).unwrap());
        }
        assert_eq!(replay, [[1, 2, 3, 4], [1, 2, 2, 4], [1, 1, 2, 4]][phase as usize]);
        for _ in 0..3 { assert_eq!(receiver.submit(&mut run, slots, None), None); }
        println!("DURIEL_ZERO phase={phase} opening={:?} active={active} wrap={:?} replay={replay:?}",
            &ticks[..4], &ticks[97..102]);
    }
    // A cold seek, held pose, rewind and re-entry must reproduce original records.
    for (time, tick) in [(1., 61), (1., 61), (0., 1), (0., 1), (1., 61), (duration, 99)] {
        assert_eq!(receiver.submit(&mut run, slots, Some(((20, 0), time))), Some(tick));
    }
    for time in [duration + 0.001, -0.001, f64::NAN] {
        assert_eq!(receiver.submit(&mut run, slots, Some(((20, 0), time))), None);
    }
    assert_ne!(receiver.by_tick[&2], receiver.by_tick[&98]);
}
