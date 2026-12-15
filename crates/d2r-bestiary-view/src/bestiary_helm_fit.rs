//! CPU control for the headless check. Supply both switches per load so tests never
//! mutate process-wide equipment settings or reuse a previous actor's lens.
use super::*;

#[derive(Debug, PartialEq)]
pub struct Fit {
    bounds: Bounds,
    stance: [f32; 3],
    pub view: [f32; 16],
    projection: [f32; 16],
}

#[derive(Debug, PartialEq)]
pub struct Equipment {
    pub extras: Vec<(String, String)>,
    pub layers: Option<u32>,
    body_hidden: bool,
    resident_hidden: Option<Vec<bool>>,
    weapon: Option<(String, String)>,
    shield: Option<String>,
}

pub fn walk(
    root: &Path,
    hd: &str,
    enabled: bool,
    fit_default_helm: bool,
) -> Result<(Fit, Equipment), String> {
    let mut actor = load_parts_with_helm(
        root,
        hd,
        None,
        None,
        None,
        &PartRequest::default(),
        &wgpu::Limits::default(),
        DefaultHelm::resolve(enabled, fit_default_helm),
    )?;
    let clip = actor
        .clip_aliases
        .get("walk")
        .map_or("walk", String::as_str);
    let bounds = actor
        .clouds
        .remove(clip)
        .ok_or_else(|| format!("{hd}: no {clip} bounds"))?;
    let layers = actor.attach_layers.mask(
        actor
            .layer_visibility
            .as_ref()
            .map(|visibility| visibility.mask(clip, 0.)),
        actor
            .extras
            .iter()
            .map(|(part, code, _)| (part.as_str(), code.as_str())),
    );
    let equipment = Equipment {
        extras: actor
            .extras
            .into_iter()
            .map(|(part, code, _)| (part, code))
            .collect(),
        layers,
        body_hidden: actor.body_hidden,
        resident_hidden: actor.resident.map(|pool| pool.hidden.meshes),
        weapon: actor.mounted_weapon,
        shield: actor.shield.map(|(code, _)| code),
    };
    // Same solo Stone lens at a common world origin and full 1920x1080 viewport.
    let origin = actor.stance.map(|v| -v);
    let stance = add(origin, actor.stance);
    let (pivot, composition) =
        preview_composition(origin, bounds.focus, None, &bounds.reference);
    let fit = OrbitFit {
        envelope: &bounds.envelope,
        origin,
        stance,
        focus: std::array::from_fn(|i| pivot[i] - stance[i]),
        strip: 1.,
        fill: FILL,
        target_h: 1080,
        floor_only: true,
    };
    let lens = OrbitLens::new(&fit, composition, 1920, 1080, bounds.body, bounds.head_joint)
        .ok_or_else(|| format!("{hd}: no Walk lens"))?;
    let (view, projection) = lens.camera(0., 0., 1.);
    Ok((
        Fit {
            bounds,
            stance: actor.stance,
            view,
            projection,
        },
        equipment,
    ))
}
