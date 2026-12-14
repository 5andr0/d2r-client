//! Asynchronous particle preparation for Bestiary projectile previews.

use std::{path::Path, sync::Arc, thread::JoinHandle, time::Instant};

use d2r_render::map_particles::{M4, particle_gpu::{MapParticlesGpu, PreviewGpuAssets, PreviewSources}};

pub(super) struct Request<'a> {
    pub serial: u64,
    pub extent: [u32; 2],
    pub depth: &'a wgpu::TextureView,
    pub projection: M4,
}

pub(super) struct Target {
    serial: u64,
    extent: [u32; 2],
    depth: wgpu::TextureView,
    projection: [u32; 4],
}

impl Target {
    pub(super) fn matches(&self, request: &Request<'_>) -> bool {
        self.serial == request.serial && self.extent == request.extent && self.depth == *request.depth
            && self.projection == depth_words(&request.projection)
    }
}

fn depth_words(projection: &M4) -> [u32; 4] {
    [10, 11, 14, 15].map(|i| projection[i].to_bits())
}

/// Bound to one actor selection. The entries only contain immutable GPU resources.
#[derive(Default)]
pub(super) struct AssetsCache(Vec<Arc<PreviewGpuAssets>>);

impl AssetsCache {
    fn matching(&self, device: &wgpu::Device, sources: &Arc<PreviewSources>, projection: &M4) -> Option<Arc<PreviewGpuAssets>> {
        self.0.iter().find(|assets| assets.matches(device, sources, projection)).cloned()
    }

    pub(super) fn remember(&mut self, assets: Arc<PreviewGpuAssets>) {
        if self.0.iter().any(|entry| entry.same_configuration(&assets)) {
            return;
        }
        self.0.push(assets);
        println!("906 Bestiary skill assets retained_variants={} logical_texture_and_geometry_bytes={}",
            self.0.len(), self.0.iter().map(|entry| entry.payload_bytes()).sum::<u64>());
    }
}

pub(super) struct Job {
    target: Target,
    worker: JoinHandle<Result<(MapParticlesGpu, Arc<PreviewGpuAssets>), String>>,
}

impl Job {
    pub(super) fn start(repo: &Path, label: &'static str, sources: &Arc<PreviewSources>,
        (device, queue): (&wgpu::Device, &wgpu::Queue), request: &Request<'_>, cache: &AssetsCache) -> Result<Self, String>
    {
        let Request { serial, extent, depth, projection } = *request;
        let target = Target { serial, extent, depth: depth.clone(), projection: depth_words(&projection) };
        let assets = cache.matching(device, sources, &projection);
        let (repo, sources, device, queue, depth) = (repo.to_owned(), Arc::clone(sources), device.clone(), queue.clone(), depth.clone());
        let worker = std::thread::Builder::new().name(format!("Bestiary {label} rendering")).spawn(move || {
            let started = Instant::now();
            println!("906 bestiary {label} render worker serial={serial} extent={extent:?} started");
            let reused = assets.is_some();
            let output = MapParticlesGpu::prepare_cached_preview(&device, &queue, &repo, &sources, &depth, &projection, extent, assets)
                .map_err(|error| error.to_string())?;
            println!("906 bestiary {label} render worker serial={serial} extent={extent:?} completed in {:.0} ms (immutable assets reused={reused})",
                started.elapsed().as_secs_f64() * 1e3);
            Ok(output)
        }).map_err(|error| error.to_string())?;
        Ok(Self { target, worker })
    }

    pub(super) fn matches(&self, request: &Request<'_>) -> bool { self.target.matches(request) }

    pub(super) fn is_finished(&self) -> bool { self.worker.is_finished() }

    pub(super) fn finish(self) -> Result<(Target, MapParticlesGpu, Arc<PreviewGpuAssets>), String> {
        let (gpu, assets) = self.worker.join().map_err(|_| "Bestiary particle render worker stopped".to_owned())??;
        Ok((self.target, gpu, assets))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bestiary_projectile_depth_key_survives_reframing_and_rejects_depth_changes() {
        let mut projection = [0.; 16];
        projection[11] = 1.;
        projection[14] = 0.01;
        let depth = depth_words(&projection);
        projection[0] = 4.0;
        projection[5] = 5.0;
        projection[9] = 0.25;
        assert_eq!(depth_words(&projection), depth);
        projection[14] = 0.02;
        assert_ne!(depth_words(&projection), depth);
    }
}
