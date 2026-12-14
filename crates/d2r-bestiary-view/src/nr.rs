//! Client shim of the viewer's `nr` module: DLSS NR of the Bestiary preview stays off in the client (`dlss-nr`
//! is not enabled). The preview input type the view builds outside that feature has the viewer's fields.
pub struct PreviewNrInput {
    pub color: wgpu::Texture,
    pub depth: wgpu::TextureView,
    pub view: [f32; 16],
    pub projection: [f32; 16],
    pub history_serial: u64,
}
