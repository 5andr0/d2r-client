//! crates/client-split: the window items the library modules and their tests use (moved unchanged from
//! presentation/window.rs): the mercenary equipment switch, the configured overlay and the UI instance prewarm.
//! window.rs (bin) imports them; the library's `presentation::window` re-exports them.

use crate::presentation::PresentationError;
use d2r_ui::assets::Files;
use d2r_ui::overlay::Overlay;

/// Mercenary equipment & portrait parity — immediately lift bag items (`0x19`) while the
/// Mercenary panel (`O`) is open so bag-to-merc equip/swap works cleanly, paint crimson backdrops on broken or
/// unmet-requirement merc items, and tint the merc party portrait bar for low HP (`<=50%` yellow, `<=25%` red) and
/// poison (`STATE_POISON = 2` green). `D2R_MERC_EQUIP_PARITY=0` disables.
pub fn merc_equip_parity_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_MERC_EQUIP_PARITY").map_or(true, |v| v.trim() != "0"))
}

/// Resolve the saved font profile before loading the client's cached panel layouts.
pub fn configured_overlay(
    files: Box<dyn Files>,
    settings: d2r_ui::options::store::Shared,
) -> Result<Overlay, String> {
    use d2r_ui::options::store::gameplay::ids::LARGE_FONT;

    let large_font = settings.read().unwrap_or_else(|e| e.into_inner()).get_bool(LARGE_FONT);
    let mut overlay = Overlay::new(files, Some(settings))?;
    overlay.assets.set_large_font(large_font);
    Ok(overlay)
}

/// Only reuse an instance created with the requested backend set.
pub static UI_INSTANCE_PREWARM: std::sync::Mutex<Option<(wgpu::Backends, std::thread::JoinHandle<wgpu::Instance>)>> =
    std::sync::Mutex::new(None);

/// Pre-create the window's `wgpu::Instance` on a background
/// thread during `play::open_assets()` so `App::create` gets an instant surface without blocking `[main]`
/// (`D2R_UI_GFX_OVERLAP=0`: off).
pub fn prewarm_ui_instance() {
    if std::env::var("D2R_UI_GFX_OVERLAP").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let chosen = ui_backends();
    let Ok(mut slot) = UI_INSTANCE_PREWARM.lock() else { return };
    if slot.is_some() {
        return;
    }
    if let Ok(h) = std::thread::Builder::new()
        .name("ui-instance".into())
        .spawn(move || new_ui_instance(chosen))
    {
        *slot = Some((chosen, h));
    }
}

pub fn take_prewarmed_ui_instance(chosen: wgpu::Backends) -> Option<wgpu::Instance> {
    let mut slot = UI_INSTANCE_PREWARM.lock().ok()?;
    let (b, h) = slot.take()?;
    if b == chosen {
        h.join().ok()
    } else {
        None
    }
}

/// Restrict the mask before instance creation, even for a caller passing wgpu's defaults.
fn ui_instance_descriptor(backends: wgpu::Backends) -> wgpu::InstanceDescriptor {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = if cfg!(windows) { wgpu::Backends::DX12 } else { backends };
    desc
}

pub fn new_ui_instance(backends: wgpu::Backends) -> wgpu::Instance {
    wgpu::Instance::new(ui_instance_descriptor(backends))
}

/// Windows must never load other drivers, even after surface or adapter failure.
/// Other platforms keep the legacy override and retry with wgpu's defaults.
fn ui_backend_plan(windows: bool, requested: Option<&str>) -> (wgpu::Backends, Option<wgpu::Backends>) {
    if windows {
        return (wgpu::Backends::DX12, None);
    }
    let all = wgpu::InstanceDescriptor::new_without_display_handle().backends;
    let chosen = match requested {
        Some("all") => all,
        Some("dx12") => wgpu::Backends::DX12,
        Some("vulkan" | "") | None => wgpu::Backends::VULKAN,
        Some(other) => {
            eprintln!("d2r-client: D2R_CLIENT_UI_BACKEND={other} unknown; vulkan");
            wgpu::Backends::VULKAN
        }
    };
    (chosen, (chosen != all).then_some(all))
}

fn configured_ui_backends() -> (wgpu::Backends, Option<wgpu::Backends>) {
    ui_backend_plan(cfg!(windows), std::env::var("D2R_CLIENT_UI_BACKEND").ok().as_deref())
}

pub fn ui_backends() -> wgpu::Backends {
    configured_ui_backends().0
}

pub fn open_ui_backend<T>(
    what: &str,
    mut open: impl FnMut(wgpu::Backends) -> Result<T, PresentationError>,
) -> Result<T, PresentationError> {
    let (chosen, fallback) = configured_ui_backends();
    match (open(chosen), fallback) {
        (Err(e), Some(retry)) => {
            eprintln!("d2r-client: no {chosen:?} {what} for the window ({}); every backend", e.0);
            open(retry)
        }
        (result, _) => result,
    }
}

#[cfg(test)]
mod ui_backend_tests {
    use super::*;
    use wgpu::Backends;

    #[test]
    fn windows_ignores_overrides_and_never_retries_other_backends() {
        for requested in [None, Some(""), Some("all"), Some("vulkan"), Some("dx12"), Some("unknown")] {
            assert_eq!(ui_backend_plan(true, requested), (Backends::DX12, None));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_prewarm_and_failed_opens_use_only_dx12() {
        assert_eq!(ui_backends(), Backends::DX12);
        for mask in [Backends::all(), Backends::VULKAN, Backends::DX12] {
            assert_eq!(ui_instance_descriptor(mask).backends, Backends::DX12);
        }
        for what in ["surface", "adapter"] {
            let mut attempts = Vec::new();
            let result = open_ui_backend(what, |mask| {
                attempts.push(mask);
                Err::<(), _>(PresentationError("unavailable".into()))
            });
            assert_eq!(attempts, [Backends::DX12]);
            assert_eq!(result.unwrap_err().0, "unavailable");
        }
    }

    #[test]
    fn non_windows_keeps_override_and_default_retry() {
        let all = wgpu::InstanceDescriptor::new_without_display_handle().backends;
        for requested in [None, Some(""), Some("vulkan"), Some("unknown")] {
            assert_eq!(ui_backend_plan(false, requested), (Backends::VULKAN, Some(all)));
        }
        assert_eq!(ui_backend_plan(false, Some("dx12")), (Backends::DX12, Some(all)));
        assert_eq!(ui_backend_plan(false, Some("all")), (all, None));
    }
}

