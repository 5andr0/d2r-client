use super::timed_fx::Visibility;
use d2r_assets::actor::ActorDefinition;
use serde_json::Value;

pub(super) const HD: &str = "arach1";

/// The Arachnid's intact torso and its ruptured abdomen share one source part.
/// Admit both at preparation, then let the selected clip set the visible mask.
pub(super) fn load(source: &Value, definition: &mut ActorDefinition) -> Result<Visibility, String> {
    let [torso] = definition.models.as_mut_slice() else {
        return Err("expected a single Arachnid torso model".into());
    };
    if torso.part != "torso" {
        return Err(format!("expected Arachnid torso, found {}", torso.part));
    }
    let visibility = Visibility::with_base_mask(source, torso.visible_layers)?;
    torso.visible_layers |= visibility.admitted_layers();
    Ok(visibility)
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_assets::actor::read_actor_definition;
    use serde_json::json;

    #[test]
    fn arachnid_visibility_restores_authored_torso_on_rewind_and_clip_change() {
        let event = |layer: u32, visible: bool| json!({
            "type":"SetSingleMeshLayerVisibility", "eventTimestamp":0.0333333351,
            "eventParams":[{"parameterName":"meshRenderLayer","value":layer},
                {"parameterName":"visible","value":visible},{"parameterName":"applyToSelf","value":true},
                {"parameterName":"applyToAttachments","value":false}]
        });
        let switch = json!({"animationEvents":[event(8, false), event(16, true)]});
        let timelines = json!({"timelines":{"death":switch, "dead":switch}});
        let actor = json!({"entities":[{"type":"Entity","name":"root","components":[
            {"type":"SkeletonDefinitionComponent","filename":"data/test/skeleton/arach.skeleton"}]},
            {"type":"Entity","name":"torso","components":[{"type":"UnitPartComponent","part":"torso","variant":"lit"},
                {"type":"ModelDefinitionComponent","name":"torso_model","filename":"data/test/torso.model","visibleLayers":9}]}]});
        let mut definition = read_actor_definition(&serde_json::to_vec(&actor).unwrap(), "lit").unwrap();
        let visibility = load(&timelines, &mut definition).unwrap();
        assert_eq!(definition.models[0].visible_layers, 25);
        let switch_at = 0.0333333351_f32;
        for clip in ["death", "dead"] {
            assert_eq!(visibility.mask(clip, switch_at.next_down()), 9);
            assert_eq!(visibility.mask(clip, switch_at), 17);
            assert_eq!(visibility.mask(clip, 1.5), 17);
            assert_eq!(visibility.mask(clip, 0.), 9);
        }
        assert_eq!(visibility.mask("neutral", 1.), 9);
        assert_eq!(visibility.mask("attack1", 1.), 9);
    }
}
