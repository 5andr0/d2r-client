//! The Scroll of Inifuss window, drawn with the installed `scrollofinifusshd.json` from the wire's
//! scroll state (`crate::wire::quest_scroll::QuestScrollView`, 0x3E / 0x50).
//!
//! Once 0x50 supplies the stone order, map entry i to the numbered slot `order[i] + 1` in the installed HD layout.
//! - Root `ScrollOfInifuss` (`$LeftPanelAnchor`, `$LeftPanelRect`) with `fadeInSeconds` 0.6 and
//!   `secondsBetweenStarts` 1.0: entry i starts at i x `secondsBetweenStarts` and its number fades in linearly over
//!   `fadeInSeconds` (the HD panel's use of both fields is unconfirmed).
//! - `Background`, `LeftHinge`, `Title` (`@bks`), `Symbol1..5` are drawn while the window is open. `Number1..5`
//!   (`ScrollOfInifuss/Panel/Labels`, 5 frames) and `Sparkle1..5` (`ScrollOfInifuss/Animation/ScrollAnim`, `fps` 18,
//!   `loop` false) carry the order: entry i draws Labels frame i at `Number{order[i]+1}` and the sparkle at
//!   `Sparkle{order[i]+1}`, from its start until its last frame (HYPOTHESIS: a non-looping sparkle is hidden after
//!   it).
//! - Count only time spent drawing the order. Reset when the wire has no order. Whether D2R replays the reveal
//!   on each open is unresolved.
//! - Play sounds.txt row `akara_act1_q4_early_scroll` at each entry's start. The choice is tentative because the
//!   layout names no sound. `D2R_WIRE_SCROLL_SOUND=0` turns it off.
//! - `CloseButton` (its frames, `cursor_close_window_hd`, `@strClose` tooltip) and Esc (window `close_panels` HOOK)
//!   queue the local [`WireCommand::CloseScroll`]. `ClickCatcher` takes the clicks on the panel.
//! - The scroll draws over other left panels. Whether opening it should close those panels is unresolved.

use d2r_ui::assets::Assets;
use d2r_ui::draw::Rect;
use d2r_ui::jsonc::{num, rect_of, xy_of, LRect};
use d2r_ui::style::style_of;
use d2r_ui::text::{HAlign, Style};
use d2r_ui::ui::{id, Frames, Ui};
use serde_json::Value;

use crate::wire::commands::WireCommand;
use crate::wire::quest_scroll::{QuestScrollView, STONES};

pub(super) const LAYOUT: &str = "scrollofinifusshd.json";
/// The classic entry cue (module note).
pub(super) const ENTRY_SOUND: &str = "akara_act1_q4_early_scroll";

struct Sprite {
    rect: LRect,
    sheet: String,
}

struct Sparkle {
    sprite: Sprite,
    fps: f32,
    looped: bool,
}

pub(super) struct ScrollLayout {
    anchor: [f32; 2],
    rect: LRect,
    scale: f32,
    fade_s: f32,
    between_s: f32,
    images: Vec<Sprite>,
    title: (LRect, Style, String),
    symbols: Vec<Sprite>,
    numbers: Vec<Sprite>,
    sparkles: Vec<Sparkle>,
    close: (LRect, String, Frames, Option<String>),
    close_tip: String,
}

fn sprite(a: &Assets, name: &str) -> Result<Sprite, String> {
    let f = a.fields(LAYOUT, name);
    let sheet = f.get("filename").and_then(Value::as_str).ok_or(format!("{LAYOUT}: {name} filename"))?.to_string();
    Ok(Sprite { rect: rect_of(f.get("rect")), sheet })
}

impl ScrollLayout {
    pub(super) fn load(a: &Assets) -> Result<Self, String> {
        let root = a.fields(LAYOUT, "ScrollOfInifuss");
        if root.is_null() {
            return Err(format!("{LAYOUT}: ScrollOfInifuss not read"));
        }
        let seconds = |k: &str| num(root.get(k)).filter(|s| *s >= 0.).ok_or(format!("{LAYOUT}: {k}"));
        let images = ["Background", "LeftHinge"].iter().map(|n| sprite(a, n)).collect::<Result<Vec<_>, _>>()?;
        let title = a.fields(LAYOUT, "Title");
        let title = match (title.get("style").filter(|s| s.is_object()), title.get("text").and_then(Value::as_str)) {
            (Some(style), Some(text)) => (rect_of(title.get("rect")), style_of(style), a.text(text)),
            _ => return Err(format!("{LAYOUT}: Title style / text")),
        };
        let numbered = |prefix: &str| (1..=STONES).map(|k| sprite(a, &format!("{prefix}{k}"))).collect::<Result<Vec<_>, _>>();
        let sparkles = (1..=STONES)
            .map(|k| {
                let name = format!("Sparkle{k}");
                let f = a.fields(LAYOUT, &name);
                let fps = num(f.get("fps")).filter(|v| *v > 0.).ok_or(format!("{LAYOUT}: {name} fps"))?;
                Ok(Sparkle { sprite: sprite(a, &name)?, fps, looped: f.get("loop").and_then(Value::as_bool).unwrap_or(true) })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let c = a.fields(LAYOUT, "CloseButton");
        let close_sheet = c.get("filename").and_then(Value::as_str).ok_or(format!("{LAYOUT}: CloseButton filename"))?.to_string();
        let d = Frames::default();
        let frame = |k: &str, v: u32| num(c.get(k)).map_or(v, |n| n as u32);
        let frames = Frames {
            normal: frame("normalFrame", d.normal),
            pressed: frame("pressedFrame", d.pressed),
            disabled: frame("disabledFrame", d.disabled),
            hovered: frame("hoveredFrame", d.hovered),
        };
        let close_tip = c.get("tooltipString").and_then(Value::as_str).map(|t| a.text(t)).unwrap_or_default();
        let rect = root.get("rect");
        Ok(ScrollLayout {
            anchor: xy_of(root.get("anchor")),
            rect: rect_of(rect),
            scale: num(rect.and_then(|r| r.get("scale"))).filter(|s| *s > 0.).unwrap_or(1.),
            fade_s: seconds("fadeInSeconds")?,
            between_s: seconds("secondsBetweenStarts")?,
            images,
            title,
            symbols: numbered("Symbol")?,
            numbers: numbered("Number")?,
            sparkles,
            close: (rect_of(c.get("rect")), close_sheet, frames, c.get("sound").and_then(Value::as_str).map(str::to_string)),
            close_tip,
        })
    }
}

/// One entry of the reveal at `shown_s` seconds: (number alpha, sparkle frame), or None before its start.
fn entry_at(shown_s: f32, i: usize, between_s: f32, fade_s: f32, fps: f32, looped: bool, sparkle_frames: u32) -> Option<(f32, Option<u32>)> {
    let t = shown_s - i as f32 * between_s;
    if t < 0. {
        return None;
    }
    let alpha = if fade_s > 0. { (t / fade_s).min(1.) } else { 1. };
    let frame = (t * fps) as u32;
    let sparkle = match sparkle_frames {
        0 => None,
        n if looped => Some(frame % n),
        n => (frame < n).then_some(frame),
    };
    Some((alpha, sparkle))
}

fn sound_on() -> bool {
    std::env::var("D2R_WIRE_SCROLL_SOUND").map_or(true, |v| v != "0")
}

#[derive(Default)]
pub struct ScrollPresenter {
    /// None until the first draw; then the installed layout or None (logged).
    layout: Option<Option<ScrollLayout>>,
    /// The drawn time of the stone order (module note: the classic counter).
    shown_s: f32,
    /// The entries whose start cue was queued.
    cued: [bool; STONES],
    requests: Vec<super::Action>,
    close_queued: bool,
}

impl ScrollPresenter {
    pub fn take_requests(&mut self) -> Vec<super::Action> {
        std::mem::take(&mut self.requests)
    }

    fn close(&mut self) {
        if !self.close_queued {
            self.close_queued = true;
            self.requests.push(super::Action::Wire(WireCommand::CloseScroll));
        }
    }

    /// Esc / Clear Screen (window `close_panels` HOOK).
    pub fn escape(&mut self, view: Option<&QuestScrollView>) {
        if view.is_some_and(|v| v.open.is_some()) {
            self.close();
        }
    }

    /// Draws the open window; returns its screen rect (the world click path skips it), or None.
    pub fn draw(&mut self, u: &mut Ui<'_>, view: Option<&QuestScrollView>) -> Option<Rect> {
        if view.is_none_or(|v| v.order.is_none()) {
            self.shown_s = 0.;
            self.cued = [false; STONES];
        }
        let view = view.filter(|v| v.open.is_some());
        let Some(view) = view else {
            self.close_queued = false;
            return None;
        };
        if self.layout.is_none() {
            self.layout = Some(ScrollLayout::load(u.assets).map_err(|e| eprintln!("d2r-client presentation: quest scroll: {e}")).ok());
        }
        let Some(l) = self.layout.as_ref().and_then(Option::as_ref) else { return None };
        let o = u.anchored(l.anchor, [l.rect.x, l.rect.y]);
        let output_scale = u.scale;
        let s = output_scale * l.scale;
        u.scale = s;
        let at = |r: LRect| Rect::new(o[0] + r.x * s, o[1] + r.y * s, r.w * s, r.h * s);
        let bounds = Rect::new(o[0], o[1], l.rect.w * s, l.rect.h * s);
        u.interact(id(&["scroll", "click_catcher"]), bounds, true);
        for img in l.images.iter().chain(&l.symbols) {
            let r = at(img.rect);
            u.image(&img.sheet, 0, [r.x, r.y], [1.; 4]);
        }
        let (r, style, text) = &l.title;
        u.text(text, style, at(*r));
        if let Some(order) = view.shown_order() {
            for (i, &slot) in order[..STONES].iter().enumerate() {
                let slot = usize::from(slot);
                if slot >= STONES {
                    continue;
                }
                let sparkle = &l.sparkles[slot];
                let frames = u.assets.sheet(&sparkle.sprite.sheet).map_or(0, |s| s.frames);
                let Some((alpha, sparkle_frame)) = entry_at(self.shown_s, i, l.between_s, l.fade_s, sparkle.fps, sparkle.looped, frames) else { continue };
                if !self.cued[i] {
                    self.cued[i] = true;
                    if sound_on() {
                        u.sounds.push(ENTRY_SOUND.to_string());
                    }
                }
                let n = at(l.numbers[slot].rect);
                u.image(&l.numbers[slot].sheet, i as u32, [n.x, n.y], [1., 1., 1., alpha]);
                if let Some(f) = sparkle_frame {
                    let r = at(sparkle.sprite.rect);
                    u.image(&sparkle.sprite.sheet, f, [r.x, r.y], [1.; 4]);
                }
            }
            self.shown_s += u.input.dt.max(0.);
        }
        let (r, sheet, frames, sound) = &l.close;
        let c = at(*r);
        let plain = Style { h: HAlign::Center, ..l.title.1 };
        let resp = u.button("scroll_close", sheet, *frames, [c.x, c.y], "", &plain, true, false, sound.as_deref());
        if !l.close_tip.is_empty() {
            let tip = d2r_ui::options::tip_style(u, &Value::Null);
            let size = u.sheet_px(sheet);
            u.tooltip(id(&["scroll", "close_tip"]), Rect::new(c.x, c.y, size[0], size[1]), &l.close_tip, &tip);
        }
        u.scale = output_scale;
        if resp.clicked {
            self.close();
        }
        Some(bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::Action;
    use crate::wire::quest_scroll::ScrollKind;

    #[test]
    fn wire_scroll_entries_follow_the_layout_timing() {
        // fadeInSeconds 0.6, secondsBetweenStarts 1.0, Sparkle fps 18 without a loop, 17 frames.
        assert_eq!(entry_at(0., 0, 1., 0.6, 18., false, 17), Some((0., Some(0))));
        assert!(entry_at(0.99, 1, 1., 0.6, 18., false, 17).is_none());
        let (a, f) = entry_at(1.3, 1, 1., 0.6, 18., false, 17).unwrap();
        assert!((a - 0.5).abs() < 1e-4 && f == Some(5), "{a} {f:?}");
        assert_eq!(entry_at(4.0 + 17. / 18., 4, 1., 0.6, 18., false, 17), Some((1., None)), "the sparkle ends");
        assert_eq!(entry_at(2.0, 0, 1., 0.6, 18., true, 17), Some((1., Some(36 % 17))), "a looping sparkle wraps");
        assert_eq!(entry_at(0.2, 0, 1., 0., 18., false, 0), Some((1., None)), "no fade, no sheet");
        let mut p = ScrollPresenter::default();
        p.escape(Some(&QuestScrollView::default()));
        assert!(p.take_requests().is_empty(), "a closed window takes no Esc");
        let open = QuestScrollView { open: Some(ScrollKind::Bark), ..Default::default() };
        p.escape(Some(&open));
        p.escape(Some(&open));
        assert_eq!(p.take_requests(), vec![Action::Wire(WireCommand::CloseScroll)], "one close per open");
    }

    /// Needs the installed game files; skipped without them.
    #[test]
    fn wire_scroll_window_draws_the_installed_layout() {
        use d2r_ui::assets::GameReader;
        use d2r_ui::options::store::{MemBackend, Store};
        let reader = GameReader::new().expect("the installed game files");
        let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
        let mut overlay = super::super::window::configured_overlay(Box::new(reader), settings).expect("overlay");
        let l = ScrollLayout::load(&overlay.assets).expect("installed scrollofinifusshd.json");
        assert_eq!((l.fade_s, l.between_s), (0.6, 1.0));
        assert_eq!(l.symbols.iter().map(|s| s.sheet.as_str()).collect::<Vec<_>>(), [
            "ScrollOfInifuss/Panel/SoI_DropUp",
            "ScrollOfInifuss/Panel/SoI_I",
            "ScrollOfInifuss/Panel/SoI_DropDown",
            "ScrollOfInifuss/Panel/SoI_II",
            "ScrollOfInifuss/Panel/SoI_Zero",
        ]);
        assert_eq!((l.numbers[2].rect.x, l.numbers[2].rect.y, l.sparkles[0].fps, l.sparkles[0].looped), (529., 1095., 18., false));
        assert_eq!((l.close.0.x, l.close.0.y, l.close.2.hovered), (1075., 9., 3));
        let (w, h) = (1920u32, 1080u32);
        let mut p = ScrollPresenter { layout: Some(Some(l)), ..Default::default() };
        let waiting = QuestScrollView { open: Some(ScrollKind::Deciphered), waiting: true, order: None };
        let shown = QuestScrollView { open: Some(ScrollKind::Deciphered), waiting: false, order: Some([3, 1, 4, 0, 2, 0]) };
        let ink = |rgba: &[u8]| rgba.chunks(4).filter(|p| p[3] > 0).count();
        let mut raster = |p: &mut ScrollPresenter, view: &QuestScrollView, dt: f32| {
            let input = d2r_ui::ui::Input { dt, ..Default::default() };
            let mut bounds = None;
            let mut sounds = Vec::new();
            let out = overlay.custom(&input, w, h, |u| {
                bounds = p.draw(u, Some(view));
                sounds = u.sounds.clone();
            });
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            d2r_ui::draw::raster(&out.list, overlay.glyphs(), &mut rgba, w, h);
            (bounds, rgba, sounds)
        };
        let (bounds, background, sounds) = raster(&mut p, &waiting, 0.);
        let bounds = bounds.expect("drawn while open");
        assert!(bounds.x >= 0. && bounds.x + bounds.w <= w as f32 / 2. + 1. && bounds.h > 500., "the left panel {bounds:?}");
        assert!(ink(&background) > 100_000, "the background is drawn");
        assert!(!sounds.iter().any(|s| s == ENTRY_SOUND), "no order while waiting");
        // The order appears entry by entry: after 4.7 s of drawn time all five are in and the cues were queued.
        let mut cues = 0;
        for _ in 0..47 {
            let (_, _, sounds) = raster(&mut p, &shown, 0.1);
            cues += sounds.iter().filter(|s| *s == ENTRY_SOUND).count();
        }
        let (_, revealed, _) = raster(&mut p, &shown, 0.1);
        assert_eq!(cues, if sound_on() { 5 } else { 0 });
        let diff = background.chunks(4).zip(revealed.chunks(4)).filter(|(a, b)| a != b).count();
        assert!(diff > 5 * 1000, "the five numbers are drawn ({diff} pixels differ)");
        if let Ok(dir) = std::env::var("WIRE_DUMP_DIR") {
            for (name, rgba) in [("scroll_waiting", &background), ("scroll_revealed", &revealed)] {
                let path = std::path::Path::new(&dir).join(format!("{name}_1920x1080.rgba"));
                std::fs::write(&path, rgba).expect("dump");
                eprintln!("wire_scroll: wrote {}", path.display());
            }
        }
        // A closed window draws nothing and keeps the reveal clock for the session.
        let (bounds, _, _) = raster(&mut p, &QuestScrollView { order: shown.order, ..Default::default() }, 0.1);
        assert!(bounds.is_none() && p.shown_s > 4.);
        let (_, _, _) = raster(&mut p, &QuestScrollView::default(), 0.1);
        assert_eq!(p.shown_s, 0., "a new session has no order");
    }
}
