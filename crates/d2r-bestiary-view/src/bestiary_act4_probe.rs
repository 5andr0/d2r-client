//! Diagnostic probe of the Act IV preview stage: foot support on the visible scene geometry,
//! near plane and foreground occlusion of the placed actor (prints only).
use super::*;

struct Part { source: String, triangles: Vec<[Vec3; 3]> }

fn ray_hit(eye: Vec3, ray: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let ab = b - a;
    let ac = c - a;
    let normal = ray.cross(ac);
    let det = ab.dot(normal);
    if det.abs() < 1e-9 { return None; }
    let offset = eye - a;
    let u = offset.dot(normal) / det;
    let across = offset.cross(ab);
    let v = ray.dot(across) / det;
    let t = ac.dot(across) / det;
    (u >= 0. && v >= 0. && u + v <= 1.).then_some(t)
}

#[test]
#[ignore = "requires the installed Act IV scene and monster rigs"]
fn installed_act4_contact_probe() {
    d2r_assets::gamefiles::require();
    let acts = std::env::var("D2R_ACT_PROBE_ACTS").unwrap_or_else(|_| "4,5".into());
    for act in acts.split(',').map(|a| a.trim().parse::<u8>().unwrap()) {
        probe_act(act);
    }
}

fn probe_act(act: u8) {
    use super::super::{cinematic_model, load_preview_actor, model_stance, raw20_position};
    let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
    let source = SceneSource::load(&root, act).unwrap();
    let roots = ModelRoots::endless(&root);
    let catalog = Arc::new(SourceCatalog::import_only(&root, [0.; 3], roots.clone()));
    let scene = WindowScene::from_pieces(catalog, &[&source.scene]).unwrap();
    let key = [source.key.x as i32, source.key.z as i32];
    let terrain = scene.try_terrain(key).unwrap();
    let base = bank_template::base_packet(&mut |path| self::source::read(&root, path).map_err(bank_template::Error),
        &source.biome, &source.viewpoint.profile).unwrap();
    let base = BasePacket::from_parts(base.cb, base.globals, base.count).unwrap();
    let header = |size: u32| {
        let mut bytes = b"D2TCGPU8".to_vec();
        bytes.extend(size.to_le_bytes());
        bytes.extend(size.to_le_bytes());
        Arc::<[u8]>::from(bytes)
    };
    let ring = packets::RingOutputs::resident(header(2304), header(2304), header(1152), header(1152), [[7; 32], [8; 32]]).unwrap();
    let (_, stats) = packets::packet::build_shared(packets::Family::Bank, &scene, &packets::Camera::source_fixture(),
        &base, &ring, key, &terrain).unwrap();
    let started = std::time::Instant::now();
    let floor = ActorFloor::load(act, &roots, &stats.receipts, false, Some(source.viewpoint.player_bounds)).unwrap();
    let with_visible = started.elapsed();
    let started = std::time::Instant::now();
    let _ = ActorFloor::load(act, &roots, &stats.receipts, false, None).unwrap();
    println!("ACT{act} floor load ms: with visible support {:.1}, without {:.1}; visible triangles {} models {}",
        with_visible.as_secs_f64() * 1e3, started.elapsed().as_secs_f64() * 1e3, floor.visible.len(), floor.visible_models.len());
    let view = &source.viewpoint;
    let anchor0 = Vec3::from_array(previous_anchor(act, view.player, &floor).unwrap());
    let eye = Vec3::from_array(view.eye);
    println!("ACT{act} viewpoint eye={:?} forward={:?} fov_deg={:.3} player={:?} player_yaw_deg={:.2} player_bounds={:?}",
        view.eye, view.forward(), view.fov.to_degrees(), view.player, view.player_yaw.to_degrees(), view.player_bounds);
    println!("ACT{act} floor triangles terrain={} rubble={}", floor.terrain.len(), floor.rubble.len());
    // Every StandardMaterial draw: the visible scene geometry.
    let mut meshes = BTreeMap::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut techniques = BTreeMap::<String, usize>::new();
    let mut grunge: Vec<Part> = Vec::new();
    for draw in &stats.receipts {
        *techniques.entry(draw.technique.to_string()).or_default() += 1;
        let is_grunge = draw.technique.contains("Grunge");
        if draw.technique != "StandardMaterial" && !is_grunge { continue; }
        if !meshes.contains_key(draw.source.as_str()) {
            let bytes = roots.read(&draw.source).unwrap();
            let mut reader = Reader::new(&bytes).unwrap();
            meshes.insert(draw.source.clone(), model::read_model(&mut reader).unwrap());
        }
        let Some(mesh) = meshes[&draw.source].meshes.iter().find(|mesh| mesh.name == draw.part) else { continue };
        let world = Mat4::from_cols_array_2d(&draw.world.map(|row| row.map(|value| value as f32)));
        let mut triangles = Vec::new();
        for group in mesh.groups.iter().filter(|group| draw.material.is_none_or(|material| group.material == material)) {
            let start = group.first_index as usize;
            for t in mesh.indices[start..start + group.index_count as usize].chunks_exact(3) {
                triangles.push(std::array::from_fn(|i| world.transform_point3(Vec3::from_array(mesh.vertices[t[i] as usize].position))));
            }
        }
        let [lo, hi] = triangles.iter().flatten().fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[lo, hi], &p: &Vec3| [lo.min(p), hi.max(p)]);
        if (lo.x - 12. ..hi.x + 12.).contains(&anchor0.x) && (lo.z - 12. ..hi.z + 12.).contains(&anchor0.z) {
            println!("ACT{act} near draw {} / {} tris={} lo={lo:?} hi={hi:?}", draw.source, draw.part, triangles.len());
        }
        let part = Part { source: format!("{}#{}", draw.source.rsplit('/').next().unwrap_or(""), draw.part), triangles };
        if is_grunge { grunge.push(part) } else { parts.push(part) }
    }
    println!("ACT{act} techniques {techniques:?} grunge parts {}", grunge.len());
    let default = if act == 4 { "frogdemon1,councilmember1,foulcrow1,megademon1,fallen1" } else { "larzuk,qual-kehk,frogdemon1,councilmember1" };
    let ids = std::env::var(format!("D2R_ACT{act}_PROBE")).unwrap_or_else(|_| default.into());
    for id in ids.split(',') {
        let unit = match load_preview_actor(&root, id, None, None, &crate::scene::limits_dev()) { Ok(u) => u, Err(e) => { println!("ACT{act} {id}: {e}"); continue } };
        let flying = id.starts_with("foulcrow");
        let stance = model_stance(unit.stance, flying);
        let neutral = unit.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        let bounds = &unit.clouds[neutral];
        let framed = Mat4::from_cols_array(&cinematic_model(&unit.world0, stance, [0.; 3], view.player_yaw).unwrap());
        let to_world = framed * Mat4::from_cols_array(&unit.world0).inverse();
        let feet: Vec<Vec2> = if flying { vec![] } else { bounds.feet.iter().map(|o| {
            let p = to_world.transform_vector3(Vec3::new(o[0], 0., o[1])); Vec2::new(p.x, p.z) }).collect() };
        let support = floor.contacts(anchor0, &feet, flying);
        let mut anchor = anchor0;
        if act == 4 && let Some(s) = support { anchor.y = s.median; }
        println!("ACT{act} {id} feet={} current support={:?} anchor={anchor:?}", feet.len(),
            support.map(|s| (s.min, s.median, s.max, s.supported, s.expected)));
        let report = |label: &str, site: Vec3, contacts: &[ContactSupport]| {
            let (mut float, mut sink) = (0_f32, 0_f32);
            for (i, contact) in contacts.iter().enumerate() {
                let gap = site.y - contact.height;
                float = float.max(gap);
                sink = sink.max(-gap);
                println!("ACT{act} {id} {label} contact{i} at {:?}: support {:.4} on {} gap {:+.4} ({})", contact.point, contact.height,
                    contact.model.rsplit('/').next().unwrap_or(""), gap, if gap >= 0. { "floating" } else { "penetrating" });
            }
            println!("ACT{act} {id} {label} site={site:?} shift={:.3} max_float={float:.4} max_penetration={sink:.4}",
                Vec2::new(site.x - anchor0.x, site.z - anchor0.z).length());
        };
        if !flying && let Some(contacts) = floor.visible_contacts(Vec2::new(anchor0.x, anchor0.z), &feet) {
            report("before", anchor, &contacts);
        }
        if visible_footing_act(act) && !flying {
            // Site table: every 0.125 HD offset within 1.5 HD, by highest contact (lift).
            let mut table = Vec::new();
            for x in -12..=12 { for z in -12..=12 {
                let offset = Vec2::new(x as f32, z as f32) * 0.125;
                if offset.length() > 1.5001 { continue; }
                let Some(c) = floor.visible_contacts(Vec2::new(anchor0.x, anchor0.z) + offset, &feet) else { continue };
                let mut h: Vec<f32> = c.iter().map(|c| c.height).collect();
                h.sort_by(f32::total_cmp);
                table.push((offset, h));
            }}
            table.sort_by(|a, b| a.1.last().unwrap().total_cmp(b.1.last().unwrap()));
            for (offset, h) in table.iter().take(6) {
                println!("ACT{act} {id} site-table offset={offset:?} dist={:.3} heights={h:.3?}", offset.length());
            }
            for r in [1_f32, 1.5] {
                let inside: Vec<_> = table.iter().filter(|(o, _)| o.length() <= r + 1e-4).collect();
                let stat = |h: &Vec<f32>| { let top = *h.last().unwrap(); (top, top - h[0], top - h.iter().sum::<f32>() / h.len() as f32) };
                let crit: [(&str, fn((f32, f32, f32)) -> f32); 3] = [("top", |s| s.0), ("spread", |s| s.1), ("meanfloat", |s| s.2)];
                for (name, key) in crit {
                    let best = inside.iter().map(|(_, h)| key(stat(h))).fold(f32::INFINITY, f32::min);
                    let (o, h) = inside.iter().filter(|(_, h)| key(stat(h)) <= best + 0.02).min_by(|a, b| a.0.length().total_cmp(&b.0.length())).unwrap();
                    let (top, spread, mean) = stat(h);
                    println!("ACT{act} {id} crit {name} r={r}: offset={o:?} dist={:.3} top={top:.3} max_float={spread:.3} mean_float={mean:.3}", o.length());
                }
            }
            for r in [0.5_f32, 1., 1.5] {
                let best = table.iter().filter(|(o, _)| o.length() <= r + 1e-4).next();
                if let Some((o, h)) = best { println!("ACT{act} {id} lowest-top within {r}: offset={o:?} top={:.3} spread={:.3} second={:.3}", h.last().unwrap(), h.last().unwrap() - h[0], h[h.len() - 2]); }
            }
        }
        if visible_footing_act(act) && !flying && let Some((site, contacts)) = floor.visible_footing(anchor0, &feet, view.player_bounds) {
            report("after", site, &contacts);
            // D2R_PROBE_ORIGINAL keeps the previous anchor for the posed checks below.
            if std::env::var_os("D2R_PROBE_ORIGINAL").is_none() { anchor = site; }
        }
        for (i, foot) in feet.iter().enumerate() {
            let p = Vec2::new(anchor.x, anchor.z) + *foot;
            let tr = floor.terrain.iter().filter_map(|&t| support_at(p, t)).fold(f32::NEG_INFINITY, f32::max);
            let ru = floor.rubble.iter().filter_map(|&t| support_at(p, t)).fold(f32::NEG_INFINITY, f32::max);
            let all = parts.iter().filter_map(|part| part.triangles.iter().filter_map(|&t| support_at(p, t))
                .fold(None, |a: Option<f32>, h| Some(a.map_or(h, |a| a.max(h)))).map(|h| (h, part.source.as_str())))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            let decal = grunge.iter().filter_map(|part| part.triangles.iter().filter_map(|&t| support_at(p, t))
                .fold(None, |a: Option<f32>, h| Some(a.map_or(h, |a| a.max(h)))).map(|h| (h, part.source.as_str())))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            println!("ACT{act} {id} foot{i} at {p:?}: terrain {tr:.4} rubble {ru:.4} visible max {all:?} grunge max {decal:?} anchor_y {:.4}", anchor.y);
        }
        // Posed neutral at 0.25 in the scene: vertices below the visible surfaces, near plane, occlusion.
        let raw_to_world = Mat4::from_translation(anchor) * Mat4::from_cols_array(&cinematic_model(&unit.world0, stance, [0.; 3], view.player_yaw).unwrap());
        let duration = unit.set.duration(neutral).unwrap();
        // The whole neutral cycle at this anchor: lowest vertices under the visible stage.
        {
            let near_parts: Vec<&Part> = parts.iter().filter(|part| part.triangles.iter().any(|t| {
                let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
                hi.x >= anchor.x - 6. && lo.x <= anchor.x + 6. && hi.z >= anchor.z - 6. && lo.z <= anchor.z + 6.
            })).collect();
            let mut worst = (0_usize, 0_f32, 0_f32);
            let mut low_gap = f32::INFINITY;
            for k in 0..8 {
                let (rows, _) = unit.set.skin(neutral, duration * k as f32 / 8.).unwrap();
                let verts: Vec<Vec3> = rows.iter().flat_map(|r| r.chunks_exact(20)).map(|v| raw_to_world.transform_point3(Vec3::from_array(raw20_position(v))))
                    .filter(|v| v.y < anchor.y + 0.4).collect();
                let (mut below, mut deepest) = (0, 0_f32);
                for &v in &verts {
                    let surface = near_parts.iter().flat_map(|part| part.triangles.iter()).filter(|t| {
                        let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
                        v.x >= lo.x && v.x <= hi.x && v.z >= lo.z && v.z <= hi.z && lo.y < v.y + 3.
                    }).filter_map(|&t| support_at(Vec2::new(v.x, v.z), t)).filter(|&h| h < v.y + 3.).fold(f32::NEG_INFINITY, f32::max);
                    if surface > v.y { below += 1; deepest = deepest.max(surface - v.y); }
                    low_gap = low_gap.min(v.y - surface);
                }
                if below > worst.0 { worst = (below, deepest, k as f32 / 8.); }
            }
            println!("ACT{act} {id} neutral cycle (8 poses, verts within 0.4 of the anchor): worst below_visible={} deepest={:.4} at phase {:.3}; smallest vertex-to-surface gap {low_gap:+.4}",
                worst.0, worst.1, worst.2);
        }
        let (rows, _) = unit.set.skin(neutral, duration * 0.25).unwrap();
        let verts: Vec<Vec3> = rows.iter().flat_map(|r| r.chunks_exact(20)).map(|v| raw_to_world.transform_point3(Vec3::from_array(raw20_position(v)))).collect();
        let forward = view.forward();
        let min_depth = verts.iter().map(|&v| (v - eye).dot(forward)).fold(f32::INFINITY, f32::min);
        let step = (verts.len() / 1500).max(1);
        // Keep only scene triangles that overlap the box spanned by the eye and the posed body.
        let [alo, ahi] = verts.iter().fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[lo, hi], &p| [lo.min(p), hi.max(p)]);
        let (rlo, rhi) = (alo.min(eye) - Vec3::splat(0.5), ahi.max(eye) + Vec3::splat(0.5));
        let overlaps = |t: &[Vec3; 3]| {
            let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
            lo.cmple(rhi).all() && hi.cmpge(rlo).all()
        };
        let near = |list: &[Part]| -> Vec<Part> { list.iter().map(|part| Part { source: part.source.clone(),
            triangles: part.triangles.iter().copied().filter(|t| overlaps(t)).collect() })
            .filter(|part| !part.triangles.is_empty()).collect() };
        let (parts, grunge) = (near(&parts), near(&grunge));
        let (mut below, mut deepest, mut blocked, mut checked) = (0, 0_f32, BTreeMap::<String, usize>::new(), 0);
        let mut decal_front = BTreeMap::<String, (usize, f32)>::new();
        for &v in verts.iter().step_by(step) {
            checked += 1;
            let surface = parts.iter().flat_map(|part| part.triangles.iter()).filter_map(|&t| support_at(Vec2::new(v.x, v.z), t))
                .filter(|&h| h < v.y + 3.).fold(f32::NEG_INFINITY, f32::max);
            if surface > v.y { below += 1; deepest = deepest.max(surface - v.y); }
            let ray = v - eye;
            for part in &grunge {
                if let Some(t) = part.triangles.iter().filter_map(|&t| ray_hit(eye, ray, t)).filter(|t| *t > 0.01 && *t < 1.).reduce(f32::min) {
                    let e = decal_front.entry(part.source.clone()).or_default();
                    e.0 += 1;
                    e.1 = e.1.max((1. - t) * ray.length());
                }
            }
            for part in &parts {
                if part.triangles.iter().any(|&t| ray_hit(eye, ray, t).is_some_and(|t| t > 0.01 && t < 0.995)) {
                    *blocked.entry(part.source.clone()).or_default() += 1;
                    break;
                }
            }
        }
        println!("ACT{act} {id} posed: verts={} sampled={checked} below_visible={below} deepest={deepest:.4} min_depth={min_depth:.3} near=10 occluded_by={blocked:?} grunge_in_front(count,max_gap)={decal_front:?} lowest_y={:.4}",
            verts.len(), verts.iter().map(|v| v.y).fold(f32::INFINITY, f32::min));
    }
}
