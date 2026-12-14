//! Bestiary palette swatches: one stop per distinct source result of the elite color roll.
//!
//! The colors come from the actor's installed albedo and colour masks, transformed by the
//! selected material channels with the VariantMaterial body pixel program's colour math
//! (`ps_models_p` key 8). Grouping is cheap and
//! happens at load. Texture sampling runs once per loaded actor on its own thread, only when
//! a random elite picker is first published; ordinary and fixed palettes never pay for it.
//! Sampling also finds which mask channels any texel can show. Stops whose channels differ
//! only on blocks no mask texel reaches render the same body and merge, unless an attached
//! effect reads the raw selector. The published choice list is immutable and reused every
//! frame. No GPU readback.
use std::collections::BTreeSet;
use std::sync::{Arc, Once, OnceLock};

use d2r_assets::texture::{Format, SourceViewFormat, Texture, read_texture};
use d2r_render::map_cold::{BLOCK_BYTES, TRANSFORMS_BYTES};
use d2r_ui::bestiary::EliteAppearanceChoice;

pub(crate) type Channels = [u8; TRANSFORMS_BYTES];
pub(crate) type SwatchReader = Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>;

/// Texel grid sampled per (albedo, mask) pair, in normalized UV.
const GRID: u32 = 64;
/// Shown until the colors are sampled, and kept if sampling fails: the stop stays selectable.
pub(crate) const UNSAMPLED: [[u8; 3]; 3] = [[128; 3]; 3];

/// One slider stop: a distinct source result and every reachable raw roll face that yields it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SwatchGroup {
    /// The first reachable selector in slider order with this result.
    pub selector: u8,
    /// Other reachable selectors that produce the identical body and effect result.
    pub aliases: Vec<u8>,
    /// Raw roll faces (out of 30) that land on this result, aliases included.
    pub roll_weight: u8,
    pub channels: Channels,
}

impl SwatchGroup {
    pub(crate) fn covers(&self, selector: u8) -> bool {
        self.selector == selector || self.aliases.contains(&selector)
    }
}

/// The sampled result: stops regrouped by visible effect and their published choices.
pub(crate) struct Sampled {
    pub groups: Vec<SwatchGroup>,
    pub choices: Vec<EliteAppearanceChoice>,
    /// Mask channels any mip-0 texel can show.
    pub covered: [bool; 3],
}

/// The distinct stops of one loaded actor and their lazily sampled colors.
pub(crate) struct SwatchJob {
    /// Stops by exact source channels, known at load.
    loaded: Vec<SwatchGroup>,
    selector_fx: bool,
    pairs: BTreeSet<(String, String)>,
    reader: SwatchReader,
    started: Once,
    placeholder: OnceLock<Vec<EliteAppearanceChoice>>,
    sampled: Arc<OnceLock<Sampled>>,
}

impl SwatchJob {
    pub(crate) fn new(loaded: Vec<SwatchGroup>, selector_fx: bool, pairs: BTreeSet<(String, String)>, reader: SwatchReader) -> Self {
        Self { loaded, selector_fx, pairs, reader, started: Once::new(), placeholder: OnceLock::new(), sampled: Arc::new(OnceLock::new()) }
    }

    /// The current stops: regrouped by visible effect once sampled, exact channel groups before.
    pub(crate) fn groups(&self) -> &[SwatchGroup] {
        self.sampled.get().map_or(&self.loaded, |sampled| &sampled.groups)
    }

    /// The choices to publish this frame. The first call starts the sampling thread and
    /// returns the selectable, unsampled stops; later calls return a cached list.
    pub(crate) fn choices(&self) -> &[EliteAppearanceChoice] {
        if let Some(sampled) = self.sampled.get() { return &sampled.choices; }
        self.started.call_once(|| {
            let (loaded, fx, pairs, reader, sampled) =
                (self.loaded.clone(), self.selector_fx, self.pairs.clone(), self.reader.clone(), self.sampled.clone());
            if let Err(error) = std::thread::Builder::new().name("bestiary swatches".into()).spawn(move || {
                if let Some(result) = sample(&loaded, fx, &pairs, &reader) { let _ = sampled.set(result); }
            }) {
                println!("906 Bestiary elite palette swatches: sampling thread not started ({error})");
            }
        });
        self.placeholder.get_or_init(|| publish(&self.loaded, |_| UNSAMPLED))
    }

    /// Sample on the calling thread (tests and receipts).
    pub(crate) fn sample_now(&self) -> &Sampled {
        self.sampled.get_or_init(|| sample(&self.loaded, self.selector_fx, &self.pairs, &self.reader)
            .unwrap_or_else(|| Sampled { groups: self.loaded.clone(), choices: publish(&self.loaded, |_| UNSAMPLED), covered: [true; 3] }))
    }
}

fn sample(loaded: &[SwatchGroup], selector_fx: bool, pairs: &BTreeSet<(String, String)>, reader: &SwatchReader) -> Option<Sampled> {
    let started = std::time::Instant::now();
    match SwatchSamples::from_pairs(pairs, &**reader) {
        Ok(samples) => {
            let groups = regroup(loaded, samples.covered, selector_fx);
            let choices = publish(&groups, |group| samples.colors(&group.channels));
            println!("906 Bestiary elite palette swatches: {} stops from {} material pairs, {} samples, covered channels {:?} in {:.1} ms off the frame thread",
                choices.len(), pairs.len(), samples.samples.len(), samples.covered, started.elapsed().as_secs_f64() * 1e3);
            Some(Sampled { groups, choices, covered: samples.covered })
        }
        Err(error) => {
            println!("906 Bestiary elite palette swatches: {error}; stops stay selectable without sampled colors");
            None
        }
    }
}

/// Merge stops whose channels agree on every block a mask texel can show. Faces and aliases
/// carry over; the first stop in slider order keeps its selector. Selector-reading effects
/// keep every stop.
pub(crate) fn regroup(loaded: &[SwatchGroup], covered: [bool; 3], selector_fx: bool) -> Vec<SwatchGroup> {
    let visible = |channels: &Channels| -> Channels {
        let mut out = *channels;
        for (channel, &shown) in covered.iter().enumerate() {
            if !shown { out[channel * BLOCK_BYTES..(channel + 1) * BLOCK_BYTES].fill(0); }
        }
        out
    };
    let mut groups: Vec<SwatchGroup> = Vec::new();
    for group in loaded {
        match groups.iter_mut().find(|merged| !selector_fx && visible(&merged.channels) == visible(&group.channels)) {
            Some(merged) => {
                merged.aliases.push(group.selector);
                merged.aliases.extend_from_slice(&group.aliases);
                merged.roll_weight += group.roll_weight;
            }
            None => groups.push(group.clone()),
        }
    }
    groups
}

fn publish(groups: &[SwatchGroup], colors: impl Fn(&SwatchGroup) -> [[u8; 3]; 3]) -> Vec<EliteAppearanceChoice> {
    groups.iter().enumerate().map(|(index, group)| EliteAppearanceChoice {
        colors: colors(group),
        roll_weight: group.roll_weight,
        selector: group.selector,
        label: format!("Appearance {}", index + 1),
    }).collect()
}

/// Group the reachable selectors into distinct results.
///
/// `order` lists the reachable selectors in slider order with their raw faces. Two selectors
/// merge only if their authored channels are identical and, when attached effects read the
/// raw selector (`selector_fx`), never. A reachable selector without a source row makes the
/// whole publication fail: its faces must not silently disappear from the probabilities.
pub(crate) fn group_choices(
    order: &[(u8, u8)],
    rows: &[(u8, Channels)],
    selector_fx: bool,
) -> Result<Vec<SwatchGroup>, String> {
    let missing: Vec<u8> = order.iter().map(|&(selector, _)| selector)
        .filter(|selector| !rows.iter().any(|(id, _)| id == selector)).collect();
    if !missing.is_empty() {
        let faces: u32 = order.iter().filter(|(s, _)| missing.contains(s)).map(|&(_, f)| u32::from(f)).sum();
        return Err(format!("reachable selectors {missing:?} ({faces} raw faces) have no source palette row"));
    }
    let mut groups: Vec<SwatchGroup> = Vec::new();
    for &(selector, faces) in order {
        let channels = rows.iter().find(|(id, _)| *id == selector).map(|(_, c)| *c).expect("checked above");
        match groups.iter_mut().find(|group| !selector_fx && group.channels == channels) {
            Some(group) => {
                group.aliases.push(selector);
                group.roll_weight = group.roll_weight.checked_add(faces).ok_or("roll weight overflow")?;
            }
            None => groups.push(SwatchGroup { selector, aliases: Vec::new(), roll_weight: faces, channels }),
        }
    }
    Ok(groups)
}

/// Mask-weighted samples of the actor's masked materials, linear RGB.
#[derive(Clone, Debug, Default)]
pub(crate) struct SwatchSamples {
    /// (linear albedo, normalized mask weights) for texels with any mask coverage.
    samples: Vec<([f32; 3], [f32; 3])>,
    /// Untransformed mean albedo of every sampled masked texel, for a model without coverage.
    base: Option<[f32; 3]>,
    /// Mask channels with any nonzero texel in the full-resolution mip.
    covered: [bool; 3],
}

impl SwatchSamples {
    /// Sample each distinct (AlbedoTexture, MaskTexture) pair of the masked material groups.
    pub(crate) fn from_pairs(
        pairs: &BTreeSet<(String, String)>,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let mut out = Self::default();
        let mut base = ([0f64; 3], 0usize);
        let mut decoded: Vec<(String, Arc<Decoded>)> = Vec::new();
        let mut texture = |path: &str| -> Result<Arc<Decoded>, String> {
            if let Some((_, texture)) = decoded.iter().find(|(p, _)| p == path) { return Ok(texture.clone()); }
            let texture = Arc::new(Decoded::new(&read_texture(&read(path)?).map_err(|e| format!("{path}: {e}"))?)
                .map_err(|e| format!("{path}: {e}"))?);
            decoded.push((path.to_owned(), texture.clone()));
            Ok(texture)
        };
        let mut scanned = BTreeSet::new();
        for (albedo_path, mask_path) in pairs {
            let albedo = texture(albedo_path)?;
            let mask = texture(mask_path)?;
            if scanned.insert(mask_path.clone()) {
                let coverage = mask_coverage(&read_texture(&read(mask_path)?).map_err(|e| format!("{mask_path}: {e}"))?)
                    .map_err(|e| format!("{mask_path}: {e}"))?;
                out.covered.iter_mut().zip(coverage).for_each(|(seen, any)| *seen |= any);
            }
            for y in 0..GRID {
                for x in 0..GRID {
                    let uv = ((x as f32 + 0.5) / GRID as f32, (y as f32 + 0.5) / GRID as f32);
                    let color = albedo.at(uv);
                    base.0.iter_mut().zip(color).for_each(|(sum, c)| *sum += f64::from(c));
                    base.1 += 1;
                    if let Some(weights) = mask_weights(mask.at(uv), 0.) {
                        out.samples.push((color, weights));
                    }
                }
            }
        }
        if base.1 > 0 {
            out.base = Some(base.0.map(|sum| (sum / base.1 as f64) as f32));
        }
        Ok(out)
    }

    /// Representative sRGB colors of one channel set on this actor.
    pub(crate) fn colors(&self, channels: &Channels) -> [[u8; 3]; 3] {
        let blocks = [0, 1, 2].map(|channel| channel_block(channels, channel));
        let mut sums = [([0f64; 3], 0f64); 3];
        for (albedo, weights) in &self.samples {
            for (channel, (sum, total)) in sums.iter_mut().enumerate() {
                let weight = weights[channel];
                if weight <= 0. { continue; }
                let Some(color) = transform(*albedo, &blocks[channel]) else { continue };
                sum.iter_mut().zip(color).for_each(|(s, c)| *s += f64::from(weight * c));
                *total += f64::from(weight);
            }
        }
        let means: [Option<[f32; 3]>; 3] = sums.map(|(sum, total)| (total > 0.).then(|| sum.map(|s| (s / total) as f32)));
        // A channel without mask coverage changes nothing on this actor: show a covered one.
        let fallback = means.iter().flatten().next().copied().or(self.base).unwrap_or([0.; 3]);
        means.map(|mean| encode_srgb(mean.unwrap_or(fallback)))
    }
}

struct Decoded {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    srgb: bool,
    single: bool,
}

impl Decoded {
    fn new(texture: &Texture) -> Result<Self, String> {
        let view = texture.source_view_format().map_err(|e| e.to_string())?;
        // The smallest authored mip still at least GRID texels wide (or mip 0).
        let index = texture.mips.iter().rposition(|mip| mip.width.max(mip.height) >= GRID).unwrap_or(0);
        let mip = texture.mips.get(index).ok_or("texture without mips")?;
        let rgba = if texture.format == Format::Bc4 {
            d2r_assets::terrain_arrays::decode_bc4(&mip.bytes, mip.width, mip.height).map_err(|e| e.to_string())?
        } else {
            texture.rgba8(index).map_err(|e| e.to_string())?
        };
        Ok(Self {
            width: mip.width,
            height: mip.height,
            rgba,
            srgb: matches!(view, SourceViewFormat::Bc1RgbaUnormSrgb | SourceViewFormat::Bc3RgbaUnormSrgb),
            single: view == SourceViewFormat::Bc4RUnorm,
        })
    }

    /// Nearest texel as the shader reads it (sRGB views decode to linear).
    fn at(&self, (u, v): (f32, f32)) -> [f32; 3] {
        let x = ((u * self.width as f32) as u32).min(self.width - 1);
        let y = ((v * self.height as f32) as u32).min(self.height - 1);
        let at = ((y * self.width + x) * 4) as usize;
        let mut texel = [0f32; 3];
        for (out, &byte) in texel.iter_mut().zip(&self.rgba[at..at + 3]) {
            let value = f32::from(byte) / 255.;
            *out = if self.srgb { srgb_to_linear(value) } else { value };
        }
        if self.single { texel[1] = 0.; texel[2] = 0.; }
        texel
    }
}

/// Which mask channels have any nonzero texel in mip 0 (the full-resolution source).
fn mask_coverage(texture: &Texture) -> Result<[bool; 3], String> {
    let mip = texture.mips.first().ok_or("texture without mips")?;
    if texture.format == Format::Bc4 {
        let red = d2r_assets::terrain_arrays::decode_bc4(&mip.bytes, mip.width, mip.height).map_err(|e| e.to_string())?;
        return Ok([red.chunks_exact(4).any(|texel| texel[0] > 0), false, false]);
    }
    let rgba = texture.rgba8(0).map_err(|e| e.to_string())?;
    let mut covered = [false; 3];
    for texel in rgba.chunks_exact(4) {
        for (seen, &value) in covered.iter_mut().zip(&texel[..3]) { *seen |= value > 0; }
        if covered == [true; 3] { break; }
    }
    Ok(covered)
}

/// The body program's mask: `max(mask, floor)`, normalized when the three weights exceed 1.
fn mask_weights(mask: [f32; 3], floor: f32) -> Option<[f32; 3]> {
    let weights = mask.map(|m| m.max(floor));
    let sum: f32 = weights.iter().sum();
    if sum <= 0. { return None; }
    Some(if sum > 1. { weights.map(|w| w / sum) } else { weights })
}

/// The six vec4 of one channel: colorAdjustment, hue0, hue1, sat0, sat1, colorTint.
fn channel_block(channels: &Channels, channel: usize) -> [[f32; 4]; 6] {
    let block = &channels[channel * BLOCK_BYTES..(channel + 1) * BLOCK_BYTES];
    std::array::from_fn(|row| std::array::from_fn(|axis| {
        let at = (row * 4 + axis) * 4;
        f32::from_le_bytes(block[at..at + 4].try_into().unwrap())
    }))
}

fn sat(x: f32) -> f32 { x.clamp(0., 1.) }
fn frc(x: f32) -> f32 { x - x.floor() }

/// One channel of the VariantMaterial body colour transform, applied to linear albedo.
/// None when the program would produce a non-finite colour (for example 0^0 gamma).
pub(crate) fn transform(rgb: [f32; 3], block: &[[f32; 4]; 6]) -> Option<[f32; 3]> {
    let [adjust, hue0, hue1, sat0, sat1, tint] = block;
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let (hue, saturation) = if delta != 0. {
        let d = [g, b, r].map(|c| ((max - c) / 6. + delta * 0.5) / delta);
        let mut h = if r == max {
            d[1] - d[0]
        } else if g == max {
            d[2] + 1. / 3. - d[1]
        } else if b == max {
            d[0] + 2. / 3. - d[2]
        } else {
            0.
        };
        if h < 0. { h += 1.; }
        if h > 1. { h -= 1.; }
        (h, delta / max)
    } else {
        (0., 0.)
    };
    let mut h = frc(hue + adjust[0]);
    let mut s = saturation * adjust[1] + saturation;
    let v = max * adjust[2] + max;
    // Six hue bands, weighted by the original hue.
    let first = frc(hue + 0.125);
    let band = |low: f32, high: f32| sat(hue * 12. + low) * sat(hue * -12. + high);
    let weights = [
        (first * 12.).min(1.) * sat(first * -12. + 3.),
        band(-0.5, 3.5),
        band(-2.5, 5.5),
        band(-4.5, 7.5),
        band(-6.5, 9.5),
        band(-8.499_999, 11.499_999),
    ];
    for (k, weight) in weights.into_iter().enumerate() {
        let (hue_shift, sat_shift) = if k < 3 { (hue0[k], sat0[k]) } else { (hue1[k - 3], sat1[k - 3]) };
        h = frc(hue_shift * weight + h);
        s = s * sat_shift * weight + s;
    }
    let rgb = if s != 0. {
        let sector = (h * 6.).floor();
        let f = h * 6. - sector;
        let p = v * (1. - s);
        let q = v * (1. - s * f);
        let t = v * (1. - s * (1. - f));
        match sector as i32 {
            0 => [v, t, p],
            1 => [q, v, p],
            2 => [p, v, t],
            3 => [p, q, v],
            4 => [t, p, v],
            _ => [v, p, q],
        }
    } else {
        [v; 3]
    }
    .map(sat);
    let rgb = rgb.map(|c| (c.log2() * adjust[3]).exp2());
    let rgb: [f32; 3] = std::array::from_fn(|i| tint[3] * (rgb[i] * tint[i] - rgb[i]) + rgb[i]);
    rgb.iter().all(|c| c.is_finite()).then_some(rgb)
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn encode_srgb(rgb: [f32; 3]) -> [u8; 3] {
    rgb.map(|c| {
        let c = sat(c);
        let e = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 };
        (e * 255.).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [[f32; 4]; 6] = [[0., 0., 0., 1.], [0.; 4], [0.; 4], [0.; 4], [0.; 4], [1., 1., 1., 0.]];

    fn pack(blocks: [[[f32; 4]; 6]; 3]) -> Channels {
        let mut out = [0; TRANSFORMS_BYTES];
        for (bytes, value) in out.chunks_exact_mut(4).zip(blocks.iter().flatten().flatten()) {
            bytes.copy_from_slice(&value.to_le_bytes());
        }
        out
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool { a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4) }

    #[test]
    fn identity_transform_preserves_albedo() {
        for rgb in [[0.8, 0.2, 0.1], [0.1, 0.7, 0.3], [0.2, 0.3, 0.9], [0.5, 0.5, 0.5], [0.0, 0.0, 0.0]] {
            assert!(close(transform(rgb, &IDENTITY).unwrap(), rgb), "{rgb:?}");
        }
    }

    #[test]
    fn hue_only_shift_with_zero_tint_strength_changes_color() {
        let mut block = IDENTITY;
        block[0][0] = 1. / 3.; // colorAdjustment.x: a third of a turn
        block[5] = [0., 0., 0., 0.]; // tint colour black at zero strength: no effect
        assert!(close(transform([0.8, 0.1, 0.1], &block).unwrap(), [0.1, 0.8, 0.1]));
        // A gray texel has no hue to shift.
        assert!(close(transform([0.4; 3], &block).unwrap(), [0.4; 3]));
        // Band shift: hue0.x acts on red-band texels only.
        let mut band = IDENTITY;
        band[1][0] = 0.5;
        assert!(close(transform([0.8, 0.1, 0.1], &band).unwrap(), [0.1, 0.8, 0.8]));
        assert!(close(transform([0.1, 0.1, 0.8], &band).unwrap(), [0.1, 0.1, 0.8]));
    }

    #[test]
    fn brightness_gamma_and_tint_follow_the_program() {
        let mut block = IDENTITY;
        block[0] = [0., -1., -0.5, 2.]; // desaturate, half value, square
        block[5] = [0.5, 1., 1., 0.5]; // half-strength tint halving red
        let out = transform([0.8, 0.4, 0.2], &block).unwrap();
        let v = 0.4f32 * 0.4;
        assert!(close(out, [v * 0.75, v, v]), "{out:?}");
    }

    #[test]
    fn grouping_merges_identical_results_and_keeps_every_face() {
        let a = pack([IDENTITY; 3]);
        let mut shifted = IDENTITY;
        shifted[0][0] = 0.25;
        let b = pack([shifted; 3]);
        let order: Vec<(u8, u8)> = std::iter::once((2, 9)).chain((9..30).map(|s| (s, 1))).collect();
        let rows: Vec<(u8, Channels)> = order.iter().map(|&(s, _)| (s, if s % 2 == 0 { a } else { b })).collect();
        let groups = group_choices(&order, &rows, false).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].selector, groups[0].roll_weight), (2, 9 + 10));
        assert_eq!(groups[0].aliases, (10..30).step_by(2).collect::<Vec<_>>());
        assert_eq!((groups[1].selector, groups[1].roll_weight), (9, 11));
        assert!(groups[0].covers(28) && !groups[0].covers(9));
        assert_eq!(groups.iter().map(|g| u32::from(g.roll_weight)).sum::<u32>(), 30);
        // Effects reading the raw selector keep every stop.
        let fx = group_choices(&order, &rows, true).unwrap();
        assert_eq!(fx.len(), 22);
        assert_eq!(fx.iter().map(|g| u32::from(g.roll_weight)).sum::<u32>(), 30);
        // Coverage: blocks no mask texel shows cannot separate two stops.
        let mut blue_only = IDENTITY;
        blue_only[5] = [0., 0., 1., 0.5];
        let c = pack([shifted, shifted, blue_only]);
        let mixed = vec![
            SwatchGroup { selector: 2, aliases: vec![], roll_weight: 9, channels: a },
            SwatchGroup { selector: 9, aliases: vec![11], roll_weight: 2, channels: b },
            SwatchGroup { selector: 10, aliases: vec![], roll_weight: 1, channels: c },
        ];
        let red_green = regroup(&mixed, [true, true, false], false);
        assert_eq!(red_green.iter().map(|g| (g.selector, g.aliases.clone(), g.roll_weight)).collect::<Vec<_>>(),
            [(2, vec![], 9), (9, vec![11, 10], 3)]);
        let none = regroup(&mixed, [false; 3], false);
        assert_eq!(none.iter().map(|g| (g.selector, g.aliases.clone(), g.roll_weight)).collect::<Vec<_>>(), [(2, vec![9, 11, 10], 12)]);
        assert_eq!(regroup(&mixed, [false; 3], true), mixed, "selector-reading effects keep every stop");
        assert_eq!(regroup(&mixed, [true; 3], false), mixed);
        // Publication: unsampled stops stay selectable, the list is built once and reused.
        let failing: SwatchReader = Arc::new(|path: &str| Err(format!("{path}: unavailable")));
        let pairs = BTreeSet::from([("albedo".to_owned(), "mask".to_owned())]);
        let job = SwatchJob::new(groups, false, pairs, failing);
        let now = &job.sample_now().choices;
        assert_eq!(now.iter().map(|c| (c.selector, c.roll_weight, c.colors)).collect::<Vec<_>>(), [(2, 19, UNSAMPLED), (9, 11, UNSAMPLED)]);
        assert_eq!(now[1].label, "Appearance 2");
        assert!(std::ptr::eq(job.choices(), job.choices()), "no per-frame rebuild");
        assert_eq!(job.groups().len(), 2);
        // A missing reachable row is reported with its faces, not dropped.
        let error = group_choices(&order, &rows[1..], false).unwrap_err();
        assert!(error.contains("[2]") && error.contains("9 raw faces"), "{error}");
    }

    #[test]
    fn colors_weight_masks_and_repeat_for_uncovered_channels() {
        let mut shifted = IDENTITY;
        shifted[0][0] = 1. / 3.;
        let samples = SwatchSamples {
            samples: vec![([0.8, 0.1, 0.1], [1., 0., 0.]), ([0.1, 0.1, 0.8], [0., 1., 0.])],
            base: Some([0.45, 0.1, 0.45]),
            covered: [true, true, false],
        };
        let colors = samples.colors(&pack([shifted, IDENTITY, IDENTITY]));
        assert_eq!(colors[0], encode_srgb([0.1, 0.8, 0.1]));
        assert_eq!(colors[1], encode_srgb([0.1, 0.1, 0.8]));
        assert_eq!(colors[2], colors[0], "uncovered blue channel repeats a covered one");
        let solid = samples.colors(&pack([shifted; 3]));
        assert_ne!(solid[0], solid[1], "the same transform on different painted regions");
        let empty = SwatchSamples { samples: Vec::new(), base: Some([0.5; 3]), covered: [false; 3] };
        assert_eq!(empty.colors(&pack([shifted; 3])), [encode_srgb([0.5; 3]); 3]);
        assert_eq!(mask_weights([0.8, 0.8, 0.4], 0.), Some([0.4, 0.4, 0.2]));
        assert_eq!(mask_weights([0.; 3], 0.), None);
    }
}
