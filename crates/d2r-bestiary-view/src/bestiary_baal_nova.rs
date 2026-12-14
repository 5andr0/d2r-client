//! Baal Nova shares the original do22/client25 radial dispatch with DiabFire.
use super::*;
use d2r_game::missile_collision::{EndKind, hit_result};
use d2r_render::map_particles::cast::{CasterPlan, explosion_plan, missile_unit_plan};

pub(super) fn supports(monster: &str, id: u16) -> bool {
    id == 316 && matches!(monster, "baalcrab" | "baalclone" | "uberbaal")
}

pub(super) struct Nova {
    pub(super) overlay_plan: MissilePlan,
    overlay: CasterPlan,
    pub(super) impact: MissilePlan,
}
impl Nova {
    pub(super) fn overlay(&self, cast: &CastInput) -> EffectUnit {
        let mut unit = EffectUnit::ground(&self.overlay_plan, cast, cast.origin, 0., self.overlay_plan.range_s());
        unit.delay_s = 0.;
        unit.missile_frames = None;
        unit.hide_at_end = self.overlay.hard_kill_on_destroy;
        unit
    }

    pub(super) fn contact(&self, row: &MissileRow, ray: &EffectUnit, at: [f32; 3], tick: u32) -> Option<EffectUnit> {
        let child = hit_result(row, EndKind::Unit).explosion?;
        if child.name != self.impact.missile { return None; }
        let mut unit = ray.clone();
        unit.program = self.impact.program.clone();
        unit.anchor = at;
        unit.delay_s = tick as f32 / CLASSIC_HZ;
        unit.life_s = self.impact.range_s();
        unit.offset = self.impact.offset;
        unit.track = None;
        unit.missile_frames = Some((self.impact.range_frames, CLASSIC_HZ));
        unit.motion = Arc::new(api::Fixed { dir: ray.motion.path(0.).1 });
        unit.running_for_life = true;
        Some(unit)
    }
}

pub(super) fn load(read: Read<'_>, monster: &str, entity: &str, rig: &ActorSet) -> Result<DiabloCast, String> {
    let monsters = tsv_rows(&read(MONSTATS)?);
    let m = find(&monsters, "Id", monster).ok_or("missing Baal row")?;
    let expected_entity = if monster == "baalclone" { "baalclone" } else { "baalcrab" };
    let name = cell(m, "Skill1");
    let mode = cell(m, "Sk1mode");
    if entity != format!("data/hd/character/enemy/{expected_entity}.json")
        || name != "Baal Nova" || mode != "S3" || int(m,"Sk1lvl") != Some(1) {
        return Err(format!("{monster} has an unexpected slot or entity for Baal Nova"));
    }
    let skills = tsv_rows(&read(SKILLS_TXT)?);
    let skill = find(&skills,"skill",name).ok_or("missing Baal Nova")?;
    if int(skill,"*Id") != Some(316) || int(skill,"srvdofunc") != Some(22)
        || int(skill,"cltdofunc") != Some(25) || int(skill,"calc1") != Some(0) || int(skill,"cltcalc1") != Some(0)
        || cell(skill,"cltmissilea") != cell(skill,"srvmissilea") {
        return Err("unsupported Baal Nova dispatch".into());
    }
    let states = json_of(read, &installed_state_machine(read,entity)?)?;
    let (_,clip) = skill_clip(&states,316,mode)?;
    let duration = rig.duration(&clip).map_err(|e| e.to_string())?;
    let cof = format!("{}{}HTH",cell(m,"Code"),mode);
    let anim = classic::read_animdata(&read(classic::ANIMDATA)?,&cof)?;
    let release = anim.events.iter().find(|(_,kind)| *kind==1).and_then(|(f,_)| classic::event_tick(*f,anim.speed))
        .ok_or_else(||format!("{cof} lacks its action marker"))?;
    let bytes = read(MISSILES_TXT)?;
    let rows = tsv_rows(&bytes);
    let missile = cell(skill,"cltmissilea");
    let m = find(&rows,"Missile",missile).ok_or("missing Baal Nova missile")?;
    let row = MissileRow::find(&Tsv::parse(&bytes),missile).ok_or("missing Baal Nova collision")?;
    let map = json_of(read,MISSILES_JSON)?;
    let mut plan = missile_unit_plan(read,&map,m,316,name,Creation::Ring,0)?;
    if row.id != 555 || row.clt_do_func != 1 || !row.collide_kill || row.always_explode || row.accel != 0 {
        return Err("unsupported Baal Nova missile rules".into());
    }
    let impact = explosion_plan(read,&map,&rows,&row.explosion_missile,316,name)?;
    let overlays = tsv_rows(&read("data/global/excel/overlay.txt")?);
    let overlay = d2r_render::classfx::named_overlay(read,cell(skill,"castoverlay"),&overlays)?;
    let clock = super::super::overlay_clock::overlay_clock(read,&overlay.overlay)?;
    let mut overlay_plan = clips::clip_plan(316,name,&overlay.program,clock.owner_seconds());
    overlay_plan.offset = overlay.offset;
    plan.subs = vec![api::unit_sub(overlay_plan.clone()),api::unit_sub(impact.clone())];
    let sounds = tsv_rows(&read("data/global/excel/sounds.txt")?);
    let voice = find(&sounds,"Sound",&row.travel_sound).ok_or("missing Baal Nova travel sound")?;
    let compounds = BTreeMap::from([(row.travel_sound.clone(), int(voice,"Compound").unwrap_or(0))]);
    let period = (duration * CLASSIC_HZ).ceil() as u32;
    let period = period.max(release + row.range as u32 + 1);
    let placement_reach_hd = plan.range_s() * plan.speed_world_per_s;
    Ok(DiabloCast {
        route: Route::BaalNova(Nova { impact, overlay, overlay_plan }),
        steps: vec![clips::Step { clip, start:0.,length:duration,clip_s:duration }],
        // The installed S3 animation has a pose and no HD timeline event track.
        timelines: BTreeMap::new(), rows:BTreeMap::from([(plan.program.clone(),row)]),
        plan, compounds, release, period, placement_reach_hd, placement:Default::default(),
        start_sound: cell(skill,"stsound").into(), neutral_s:rig.duration("neutral").map_err(|e|e.to_string())?,
    })
}
