//! Refresh just the fullscreen preview label between layout and UI encode.
//! The page owns input and publishes the request before the renderer can
//! answer it. Replaying the page would also replay its widget state.
use d2r_ui::{
    bestiary::LAYOUT,
    draw::{DrawList, Quad, Rect},
    jsonc,
    overlay::{Overlay, Screen},
    style,
    text::{HAlign, Style, VAlign},
    ui::{Input, Ui, UiState},
};

#[derive(PartialEq)]
pub struct PreviewStatus {
    message: Option<String>,
    drawn: bool,
}

impl PreviewStatus {
    /// Call after the page handles input. Selections can clear its status.
    pub fn from_page(overlay: &Overlay) -> Self {
        let b = &overlay.bestiary;
        let visible = overlay.screen == Screen::Bestiary
            && b.preview_request().is_some()
            && matches!(b.cinematic_gesture(), Some((_, false, _)));
        let message = if !visible {
            None
        } else if b.view_attached {
            b.view_error.clone()
        } else {
            Some("Render view: not drawn by this build".into())
        };
        Self {
            drawn: message.is_some() && b.view_drawn,
            message,
        }
    }

    /// Keep all HUD, panel, dropdown and tooltip quads in their original
    /// order. Only replace an *exact* run emitted by draw_preview_status.
    /// Fail a capture on layout drift rather than certify stale text.
    pub fn refresh(
        self,
        overlay: &mut Overlay,
        list: &mut DrawList,
    ) -> Result<Option<String>, &'static str> {
        let current = Self::from_page(overlay);
        if self.message.is_none() && current.message.is_none() {
            return Ok(None);
        }
        let b = &overlay.bestiary;
        let viewport = b
            .cinematic_viewport()
            .ok_or("missing Bestiary status viewport")?;
        let start = viewport.quads_from;
        let page = list
            .quads
            .get(start..)
            .ok_or("missing Bestiary overlay quads")?;
        let size = [viewport.rect.w, viewport.rect.h];
        let input = Input::default();
        let mut state = UiState::default();
        let mut ui = Ui::new(
            &overlay.assets,
            &mut overlay.fonts,
            &input,
            &mut state,
            size[0] as u32,
            size[1] as u32,
        );
        let mut area = b.preview_pointer_rect(size, viewport.rect);
        // The fullscreen stats drawer moves the label below the 1950x1635
        // overview when the remaining side strip is too narrow.
        if matches!(b.cinematic_gesture(), Some((_, false, true))) && area.w < ui.px(400.) {
            let center = viewport.safe_scene;
            let height = (area.x - center.x) / 1950. * 1635.;
            let top = (center.h - height) * 0.5 + height + ui.px(12.);
            area = Rect::new(center.x, top, center.w, (center.bottom() - top).max(0.));
        }
        ui.push_clip(area);
        let previous = self.paint(&mut ui, area, viewport.rect);
        let old = std::mem::take(&mut ui.list.quads);
        let at = if old.is_empty() {
            // A new notice belongs above the preview and below popup lists.
            start
        } else {
            let offset = page
                .windows(old.len())
                .position(|run| run.iter().zip(&old).all(|(a, b)| same_quad(a, b)))
                .ok_or("Bestiary layout did not contain the previous preview status")?;
            start + offset
        };
        if self == current {
            return Ok(previous);
        }
        let submitted = current.paint(&mut ui, area, viewport.rect);
        list.quads.splice(at..at + old.len(), ui.list.quads);
        Ok(submitted)
    }

    // d2r-ui's draw_preview_status is private. Use the same layout,
    // font atlas, clipping and measurement as the page, with no widget input.
    fn paint(&self, ui: &mut Ui<'_>, area: Rect, canvas: Rect) -> Option<String> {
        let message = self.message.as_ref()?;
        let info = ui.assets.fields(LAYOUT, "InfoText");
        let color = jsonc::color_of(info.get("dimColor"))
            .unwrap_or_else(|| style::color(ui.assets, "FontColorLightGray"));
        let font = style::style_of(&info["style"])
            .color(color)
            .align(HAlign::Center, VAlign::Center);
        let line = ui.px(36.);
        if self.drawn {
            let area = canvas.intersect(&area);
            let pad = ui.px(10.);
            let h = line.min(area.h - 2. * pad);
            let w = area.w - 2. * pad;
            if h > 0. && w > 2. * pad {
                let rect = Rect::new(area.x + pad, area.bottom() - pad - h, w, h);
                let mut text = message.clone();
                if ui.text_width(&text, &font) > w - 2. * pad {
                    while !text.is_empty()
                        && ui.text_width(&format!("{text}..."), &font) > w - 2. * pad
                    {
                        text.pop();
                    }
                    text = format!("{}...", text.trim_end());
                }
                ui.fill(rect, [0., 0., 0., 0.75]);
                ui.text(&text, &font, rect);
                return Some(text);
            }
            None
        } else {
            let lines = lines(ui, message, &font, area.w - ui.px(40.));
            for (i, text) in lines.iter().enumerate() {
                let top = area.y + area.h * 0.5 - line + line * i as f32;
                ui.text(text, &font, Rect::new(area.x, top, area.w, line));
            }
            (!ui.list.quads.is_empty()).then(|| lines.join("\n"))
        }
    }
}

fn same_quad(a: &Quad, b: &Quad) -> bool {
    a.tex.key() == b.tex.key()
        && a.src == b.src
        && a.dst == b.dst
        && a.tint == b.tint
        && a.hsv == b.hsv
}

fn lines(ui: &Ui<'_>, text: &str, font: &Style, width: f32) -> Vec<String> {
    let mut lines = Vec::<String>::new();
    for word in text.split_whitespace() {
        if let Some(last) = lines.last_mut()
            && ui.text_width(&format!("{last} {word}"), font) <= width
        {
            last.push(' ');
            last.push_str(word);
            continue;
        }
        if ui.text_width(word, font) <= width {
            lines.push(word.to_string());
            continue;
        }
        let mut part = String::new();
        for ch in word.chars() {
            part.push(ch);
            if part.len() > ch.len_utf8() && ui.text_width(&part, font) > width {
                part.pop();
                lines.push(std::mem::take(&mut part));
                part.push(ch);
            }
        }
        lines.push(part);
    }
    lines
}
