//! Client shim of the viewer's `scene` module: the engine Scene core (the viewer's Scene derefs to it) and the
//! Bestiary stage inputs the viewer's scene.rs builds, here from the core's fields.
pub use d2r_render::world_host::scene::*;

/// The viewer's `Scene::bestiary_stage_inputs` on the core scene. The display programs are the core's live kit
/// inputs (`kit_inputs`; the viewer moves them into its live Video kit, the client keeps them on the core).
pub(crate) fn stage_inputs(scene: &Scene) -> Option<crate::bestiary_chaos::StageInputs<'_>> {
    let display_programs = &scene.kit_inputs.as_ref()?.0;
    Some(crate::bestiary_chaos::StageInputs {
        terrain: &scene.pipeline,
        standard: &scene.standard_pipeline,
        uploads: scene.uploads.queue(),
        world_windows: scene.bound.len(),
        display_programs,
        alpha: scene.preview_alpha.as_ref(),
        casters: &scene.caster_pipe,
        caster_owner: &scene.dev.owner,
        foliage: scene.foliage_shared.as_ref(),
        foliage_enabled: scene.args.foliage,
        foliage_refused: scene.foliage_kind_refused.each_ref().map(Option::is_some),
    })
}
