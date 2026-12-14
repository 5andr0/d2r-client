//! Client shim of the viewer's `ui::BestiaryUi`: the two fields the Bestiary render view reads, borrowed from the
//! client's overlay and the client's view state for one call.
use d2r_ui::overlay::Overlay;

mod status;
pub use status::PreviewStatus;

pub struct BestiaryUi<'a> {
    pub ov: &'a mut Overlay,
    pub bestiary_view: &'a mut crate::bestiary_view::BestiaryView,
}
