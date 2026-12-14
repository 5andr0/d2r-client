//! Schedule ordinary Act scenes against the current rendering device and OS memory budgets.
use super::admission::Foreground;
use super::*;
use crate::bestiary_chaos::StageInputs;
use std::sync::{OnceLock, atomic::AtomicUsize};

include!("bestiary_job_custody.rs");

fn trace() -> bool {
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("D2R_STAGE_WARM_TRACE").as_deref() == Ok("1"))
}

fn world(inputs: &StageInputs<'_>) -> admission::World {
    let shared = inputs.foliage;
    let raw24 = shared.is_some_and(|s| s.has_kind(false));
    admission::World {
        alpha: inputs.alpha.is_some(),
        raw24,
        stride20: shared.is_some_and(|s| s.has_kind(true)),
        casters: raw24 && shared.is_some_and(|s| {
            s.pipeline.for_draw(false).is_ok_and(|p| p.casters().is_some())
        }),
        refused: inputs.foliage_refused,
    }
}

fn resources(inputs: &StageInputs<'_>) -> WorldLayers {
    WorldLayers { alpha: inputs.alpha.cloned(), foliage: inputs.foliage.cloned() }
}

pub(super) fn prepare_admitted(
    act: u8,
    root: &Path,
    owner: Option<Arc<d2r_render::precise_stage::PreciseOwner>>,
    admission: admission::Admission,
) -> Option<shadows::CasterPipeline> {
    if matches!(act, 2 | 3) {
        println!("906 Cinematic Act {act} shadow admission={admission:?}");
    }
    if !matches!(admission, admission::Admission::Ready) {
        return None;
    }
    scene_shadows::prepare_spot_casters(act, root, owner.as_deref()?).unwrap_or_else(|e| {
        eprintln!("906 Cinematic Act {act} shadows unavailable: {e}");
        None
    })
}

impl Job {
    fn refresh(&mut self, inputs: &StageInputs<'_>) {
        if let Some(feed) = &mut self.feed {
            feed.update(world(inputs), || resources(inputs));
        }
    }

    fn set_thread_priority(&self) {
        #[cfg(windows)]
        {
            let selected = self.foreground.is_selected();
            use std::os::windows::io::AsRawHandle;
            // SAFETY: this Job still owns the live thread handle.
            unsafe {
                crate::SetThreadPriority(
                    self.thread.as_raw_handle(),
                    if selected { 0 } else { -1 },
                );
            }
        }
    }
}

impl CinematicStage {
    fn start(
        &mut self,
        act: u8,
        foreground: bool,
        root: &Path,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &StageInputs<'_>,
        preview_targets: Option<(&wgpu::Texture, &wgpu::TextureView)>,
        atmosphere: Option<Arc<atmosphere::AtmospherePrograms>>,
    ) -> Result<Job, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let custody = JobCustody::reserve();
        let terrain_bases = Arc::clone(&self.terrain_bases);
        let prepared = self.sources.remove(&act);
        if trace() && prepared.is_some() { println!("906 StageWarm consuming_source act={act}"); }
        let selected = foreground;
        let foreground = SceneUploadPriority::new(selected);
        let state = (cancel.clone(), foreground.clone());
        let (root, device, queue) = (root.to_path_buf(), device.clone(), queue.clone());
        let (terrain, standard, uploads) = (
            inputs.terrain.clone(),
            inputs.standard.clone(),
            inputs.uploads.clone(),
        );
        let submission_gate = uploads.submission_gate();
        let shadows_enabled = scene_shadows::requested(act)
            && inputs.foliage_enabled
            && packets::packet::alpha_threshold_in_bank()
            && d2r_render::map_foliage_shadow::casters_on()
            && matches!(inputs.caster_owner.backend(), wgpu::Backend::Dx12 | wgpu::Backend::Vulkan);
        let (feed, pending) = admission::channel(world(inputs), resources(inputs));
        let layers = DetailPipelines {
            pending,
            foliage_enabled: inputs.foliage_enabled,
            replacement: selected && self.live.as_ref().is_some_and(|scene| scene.act == act),
            spot_owner: shadows_enabled.then(|| inputs.caster_owner.clone()),
            casters: inputs.casters.clone(),
            display: inputs.display_programs.clone(),
            atmosphere,
            preview_targets: preview_targets.map(|(hdr, depth)| (hdr.clone(), depth.clone())),
        };
        let reclaim_on_finish = Arc::new(AtomicBool::new(false));
        let reclaim = Arc::clone(&reclaim_on_finish);
        let reclaim_queue = uploads.clone();
        let thread = std::thread::Builder::new()
            .name(format!("bestiary-act-{act}"))
            .spawn(move || {
                let stage = CinematicScene::load(
                    &root,
                    act,
                    &device,
                    &queue,
                    terrain,
                    standard,
                    uploads,
                    layers,
                    &terrain_bases,
                    prepared,
                    &cancel,
                    &foreground,
                );
                if let Err(error) = &stage
                    && !cancel.load(Ordering::Acquire)
                {
                    eprintln!("906 Cinematic Act {act} failed: {error}");
                }
                let _ = tx.send(stage);
                // In particular a cancelled cold upload can leave submitted copies in flight.
                // The next speculative admission waits for their actual device completion.
                let _ordered = submission_gate.lock().unwrap_or_else(|e| e.into_inner());
                queue.on_submitted_work_done(move || {
                    if trace() {
                        println!(
                            "906 StageWarm worker_fence act={act} cancelled={}",
                            cancel.load(Ordering::Acquire)
                        );
                    }
                    if reclaim.load(Ordering::Acquire) {
                        reclaim_queue.reclaim_under_pressure();
                    }
                    drop(custody);
                });
            })
            .map_err(|e| e.to_string())?;
        let job = Job {
            rx,
            // The packet determines which colour pipelines to await, even without spots.
            feed: inputs.foliage_enabled.then_some(feed),
            cancel: state.0,
            foreground: state.1,
            reclaim_on_finish,
            thread,
        };
        if !selected {
            job.set_thread_priority();
        }
        Ok(job)
    }

    pub fn select(
        &mut self,
        act: Option<u8>,
        root: &Path,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &StageInputs<'_>,
        preview_targets: Option<(&wgpu::Texture, &wgpu::TextureView)>,
    ) {
        let now = Instant::now();
        self.foliage_refused = inputs.foliage_refused;

        if let Some(job) = &self.source_job {
            let id = job.act;
            match job.rx.try_recv() {
                Ok(Ok(source)) => { self.sources.insert(id, source); self.source_job = None; }
                Ok(Err(error)) => {
                    eprintln!("906 StageWarm source_prepare act={id} failed: {error}");
                    self.source_skip[usize::from(id - 1)] = true;
                    self.source_job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.source_skip[usize::from(id - 1)] = true; self.source_job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.request != act {
            self.reveal = capture::Reveal::default();
            Self::release(Vec::new(), BTreeMap::new(), self.source_job.take(), None);
            self.first_composite = act.map(|id| {
                (
                    now,
                    self.retained.contains_key(&id) && self.last_used[usize::from(id - 1)] == 0,
                )
            });
            if let Some(mut scene) = self.live.take() {
                scene.clock.pause();
                self.retained.insert(scene.act, scene);
            }
            self.request = act;
            self.foreground = Foreground::Idle;
            self.live = act.and_then(|id| self.retained.remove(&id));
            // A replacement inherits the old ambient owner. For a terminal
            // cache hit use the normal cold foreground slot exactly once.
            if let Some(id) = act
                && let Some(scene) = self.live.take_if(|scene| {
                    scene.capture_state().retry_on_reselect(
                        self.last_used[usize::from(id - 1)] != 0,
                        self.foliage_refused,
                    )
                })
            {
                Self::release(vec![scene], BTreeMap::new(), None, None);
            }
            if let Some(id) = act {
                self.selections += 1;
                self.last_used[usize::from(id - 1)] = self.selections;
            }
            if let Some((id, job)) = admission::promote(&mut self.speculative, act) {
                job.foreground.select();
                job.set_thread_priority();
                self.foreground = Foreground::Loading(job);
                println!("906 StageWarm promoted act={id}");
            }
        }
        let retired = self.foreground.poll(
            &mut self.live,
            |job| {
                job.refresh(inputs);
                job.rx.try_recv()
            },
            |old, new| new.capture_state().replaces(act, old.capture_state()),
        );
        if let Some(mut retired) = retired {
            if let Foreground::Failed(error) = &self.foreground {
                eprintln!("906 StageWarm replacement rejected act={}: {error}", retired.act);
            } else if let Some(scene) = &mut self.live {
                // This is the same selection. Keep its display targets, clock
                // and particles, including in-flight ambient preparation.
                std::mem::swap(&mut scene.presentation, &mut retired.presentation);
                std::mem::swap(&mut scene.clock, &mut retired.clock);
                std::mem::swap(&mut scene.start, &mut retired.start);
                std::mem::swap(&mut scene.ambient, &mut retired.ambient);
                std::mem::swap(&mut scene.ambient_accepted, &mut retired.ambient_accepted);
                std::mem::swap(&mut scene.candle, &mut retired.candle);
                println!("906 StageWarm replacement ready act={}", scene.act);
            }
            Self::release(vec![retired], BTreeMap::new(), None, None);
            self.sampled = None;
        }
        if let Some((id, job)) = &mut self.speculative {
            job.refresh(inputs);
            let id = *id;
            match job.rx.try_recv() {
                Ok(Ok(scene)) => {
                    self.retained.insert(id, Box::new(scene));
                    self.speculative = None;
                    self.sampled = None;
                    println!("906 StageWarm ready act={id}");
                }
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.skip[usize::from(id - 1)] = true;
                    self.speculative = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        let retired = admission::retire_incomplete(
            &mut self.retained, |scene| scene.admission, || world(inputs),
        );
        for scene in &retired {
            println!("906 StageWarm retiring incomplete act={}", scene.act);
        }
        let recovery = self.live.as_ref().is_some_and(|scene| {
            act == Some(scene.act) && self.foreground.needs_replacement(scene.admission, || world(inputs))
        });
        // Give recovery exclusive use of the warm slot, including time for
        // cancelled workers and their submitted GPU copies to drain.
        let source_job = if recovery {
            self.speculative = None;
            self.source_job.take()
        } else {
            None
        };
        Self::release(retired, BTreeMap::new(), source_job, None);
        if let Some(id) = act.filter(|_| self.live.is_none() && matches!(self.foreground, Foreground::Idle)) {
            let atmo = self.retained.values().next().map(|s| s.presentation.atmosphere_programs.clone());
            let result = self.start(id, true, root, device, queue, inputs, preview_targets, atmo);
            self.foreground = Foreground::started(result);
        }

        let drained = || JOBS.load(Ordering::Acquire) == 0 && !packets::cooked::write_pending();
        let sample_due = self
            .sampled
            .is_none_or(|last| now.duration_since(last) >= warm::SAMPLE)
            || (recovery && drained() && self.budget.is_some_and(|b| b.admits()));
        if sample_due {
            let info = inputs.caster_owner.adapter_info();
            if self.board.is_none() {
                self.board = board::Monitor::start(info.vendor, info.device);
            }
            let physical = self.board.as_mut().and_then(board::Monitor::sample);
            if trace() {
                println!("906 StageWarm board sample={physical:?}");
            }
            let system = d2r_render::wgpu_log::sysmem();
            let had_system_room = self.system_room;
            self.system_room = system.is_some_and(|(_, ram, _, commit)| {
                warm::source_headroom((commit * (1u64 << 30) as f64) as u64, (ram * (1u64 << 30) as f64) as u64)
            });
            if !self.system_room {
                let bases = had_system_room.then(|| std::mem::take(&mut self.terrain_bases));
                Self::release(Vec::new(), std::mem::take(&mut self.sources), self.source_job.take(), bases);
            }
            self.budget = d2r_render::vram_tracking::query(info.vendor, info.device)
                .zip(system)
                .zip(physical)
                .map(|((v, (_, ram, _, commit)), (capacity, total_used))| {
                    // Optional diagnostic ceiling can only reduce a real measured local budget.
                    let cap = std::env::var("D2R_STAGE_WARM_BUDGET_MIB")
                        .ok()
                        .and_then(|s| s.parse::<u64>().ok());
                    let probe = if trace() {
                        std::env::var_os("D2R_STAGE_WARM_BUDGET_PROBE")
                            .and_then(|path| std::fs::read_to_string(path).ok())
                            .and_then(|text| {
                                let text = text.trim();
                                if let Some(value) = text.strip_prefix("room=") {
                                    value
                                        .parse::<u64>()
                                        .ok()
                                        .map(|room| (v.usage >> 20).saturating_add(room))
                                } else {
                                    text.parse::<u64>().ok()
                                }
                            })
                    } else {
                        None
                    };
                    let cap = cap.into_iter().chain(probe).min();
                    if trace() {
                        println!(
                            "906 StageWarm dxgi usage={} budget={} ceiling_mib={cap:?}",
                            v.usage, v.budget
                        );
                    }
                    warm::Budget {
                        usage: v.usage,
                        limit: v.budget,
                        room_cap: cap
                            .map_or(u64::MAX, |mib| {
                                mib.saturating_mul(1 << 20).saturating_sub(v.usage)
                            })
                            .min(capacity.saturating_sub(total_used)),
                        commit_free: (commit * (1u64 << 30) as f64) as u64,
                        ram_free: (ram * (1u64 << 30) as f64) as u64,
                    }
                });
            self.sampled = Some(now);
            if trace() {
                println!(
                    "906 StageWarm sample local={:?} warming={:?} retained={} {}",
                    self.budget,
                    self.speculative.as_ref().map(|x| x.0),
                    self.retained.len(),
                    crate::mem_line()
                );
            }
            // A cached scene can consume the margin needed for the upgrade
            // indefinitely. Reclaim in the usual order, one sample at a time.
            let make_room = recovery && self.budget.is_some_and(|b| !b.admits());
            let pressure = make_room || self.budget.is_some_and(|b| b.pressure());
            if make_room || self.budget.is_none_or(|b| b.trim_speculative()) {
                let cancelled = self.speculative.take();
                let victims = warm::eviction_list(self.retained.keys().copied(), &self.last_used, pressure);
                if cancelled.is_some() || !victims.is_empty() {
                    inputs.uploads.reclaim_under_pressure();
                }
                if let Some((id, job)) = cancelled {
                    job.reclaim_on_finish.store(true, Ordering::Release);
                    println!("906 StageWarm cancelled act={id} memory_pressure");
                    drop(job);
                }
                let mut scenes = Vec::with_capacity(victims.len());
                for id in victims {
                    if let Some(scene) = self.retained.remove(&id) {
                        scenes.push(scene);
                        println!("906 StageWarm evicted act={id}");
                    }
                }
                Self::release(scenes, BTreeMap::new(), None, None);
            }
        }
        if recovery {
            // The bound scene has shed its CPU payload. Rebuild once through
            // the shared upload store while it still owns the resident assets.
            // With insufficient or unknown headroom, keep drawing and resample.
            if sample_due && self.budget.is_some_and(|budget| budget.admits()) && drained()
                && let Some(scene) = &self.live
            {
                let id = scene.act;
                let atmo = Some(scene.presentation.atmosphere_programs.clone());
                // Transfer presentation at the swap, including any resize
                // since this worker started. Do not allocate a second set.
                let result = self.start(id, true, root, device, queue, inputs, None, atmo);
                match &result {
                    Ok(_) => {
                        self.reveal.replacement_started(Instant::now());
                        println!("906 StageWarm replacement started act={id}");
                    }
                    Err(error) => eprintln!("906 StageWarm replacement failed act={id}: {error}"),
                }
                self.foreground = Foreground::started(result);
            } else if sample_due && trace() {
                println!("906 StageWarm replacement deferred act={act:?} drained={} budget={:?}", drained(), self.budget);
            }
            return;
        }
        if !self.presentation.shown() || matches!(self.foreground, Foreground::Loading(_)) || self.source_job.is_some()
            || self.speculative.is_some() || !drained() || std::env::var("D2R_STAGE_WARM").as_deref() == Ok("0")
        {
            return;
        }
        let gpu_room = self.budget.is_some_and(|budget| budget.admits());
        let mut missing = (1u8..=5).filter(|id| Some(*id) != act && !self.retained.contains_key(id));
        if !gpu_room {
            if self.system_room && let Some(id) = missing.find(|id| {
                !self.sources.contains_key(id) && !self.source_skip[usize::from(*id - 1)]
            }) {
                match self.start_source(id, root) {
                    Ok(job) => self.source_job = Some(job),
                    Err(_) => self.source_skip[usize::from(id - 1)] = true,
                }
            }
            return;
        }
        let next = missing.find(|id| !self.skip[usize::from(*id - 1)]);
        if let Some(id) = next {
            let atmo = self
                .live
                .as_deref()
                .or_else(|| self.retained.values().next().map(Box::as_ref))
                .map(|s| s.presentation.atmosphere_programs.clone());
            match self.start(
                id,
                false,
                root,
                device,
                queue,
                inputs,
                preview_targets,
                atmo,
            ) {
                Ok(job) => {
                    self.speculative = Some((id, job));
                    let b = self.budget.expect("admission requires measured budget");
                    println!(
                        "906 StageWarm started act={id} local_usage={} budget={}",
                        b.usage, b.limit
                    );
                }
                Err(_) => self.skip[usize::from(id - 1)] = true,
            }
        }
    }

    fn start_source(&self, act: u8, root: &Path) -> Result<SourceJob, String> {
        let root = root.to_owned();
        let terrain = self.terrain_bases.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let custody = JobCustody::reserve();
        std::thread::Builder::new().name(format!("bestiary-act-source-{act}")).spawn(move || {
            let _custody = custody;
            crate::set_frame_priority(-1);
            let result = CpuScene::prepare(&root, act, &terrain, &stop).and_then(|source| {
                let file_bytes = packets::cooked::StageCache::prefetch_existing(act, &stop).unwrap_or_else(|e| {
                    eprintln!("906 StageWarm file prefetch act={act}: {e}"); 0
                });
                ensure_active(&stop)?;
                if trace() {
                    println!("906 StageWarm source_ready act={act} terrain_input={} disk_read={file_bytes}", source.compute_input.len());
                }
                Ok(source)
            });
            let _ = tx.send(result);
        }).map_err(|e| e.to_string())?;
        if trace() { println!("906 StageWarm source_started act={act}"); }
        Ok(SourceJob { act, cancel, rx })
    }

    pub fn stone_encoded(&mut self) { self.presentation.encoded_stone(); }
    pub fn begin_frame(&mut self) { self.presentation.new_frame(); }
    pub fn presented(&mut self) {
        if self.presentation.presented() && trace() { println!("906 StageWarm first_stone_presented"); }
    }

    // Scene destruction can join source workers and free hundreds of MiB. Keep it off the
    // display thread, including when a player closes the menu during a warm load.
    fn release(
        scenes: Vec<Box<CinematicScene>>, sources: BTreeMap<u8, CpuScene>, job: Option<SourceJob>,
        bases: Option<Arc<d2r_map::terrain_packet::BiomeBases>>,
    ) {
        if scenes.is_empty() && sources.is_empty() && job.is_none() && bases.is_none() {
            return;
        }
        if let Some(job) = &job {
            job.cancel.store(true, Ordering::Release);
        }
        let count = scenes.len();
        let source_count = sources.len();
        let custody = JobCustody::reserve();
        let _ = std::thread::Builder::new()
            .name("bestiary-stage-release".into())
            .spawn(move || {
                let started = Instant::now();
                let input_bytes: usize = sources.values().map(|s| s.compute_input.len()).sum();
                drop((scenes, sources, job, bases));
                if trace() {
                    println!("906 StageWarm released scenes={count} sources={source_count} terrain_input={input_bytes} elapsed_ms={:.3}", started.elapsed().as_secs_f64() * 1000.);
                }
                drop(custody);
            });
    }

    pub fn close(&mut self, uploads: &UploadQueue) {
        // Gameplay can stay idle throughout a preview. Give its trim policy another
        // idle interval once the closing session relinquishes its shared resources.
        if self.budget.is_some_and(|budget| budget.trim_speculative()) {
            uploads.rearm_idle_after_close();
        }
        self.foreground = Foreground::Idle;
        self.speculative = None;
        let mut scenes: Vec<_> = std::mem::take(&mut self.retained).into_values().collect();
        scenes.extend(self.live.take());
        if trace() {
            println!(
                "906 StageWarm closed scenes={} workers={}",
                scenes.len(),
                JOBS.load(Ordering::Acquire)
            );
        }
        Self::release(scenes, std::mem::take(&mut self.sources), self.source_job.take(), Some(std::mem::take(&mut self.terrain_bases)));
    }

    pub fn composited(&mut self) {
        if !trace() {
            return;
        }
        let now = Instant::now();
        let interval = self
            .previous_composite
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f64() * 1000.);
        if let Some(scene) = &self.live
            && let Some((requested, preloaded)) = self.first_composite.take()
        {
            println!(
                "906 StageWarm first_composite act={} unvisited_preloaded={} elapsed_ms={:.3}",
                scene.act,
                preloaded,
                now.duration_since(requested).as_secs_f64() * 1000.
            );
        }
        if let Some(ms) = interval {
            println!(
                "906 StageWarm composite_interval ms={ms:.3} act={:?} warming={:?}",
                self.request,
                self.speculative.as_ref().map(|x| x.0)
            );
        }
    }

    pub fn hold_reveal(&mut self, encoded: bool) -> Option<String> {
        self.reveal.hold(
            Instant::now(),
            self.request,
            &self.foreground,
            self.live.as_deref().map(CinematicScene::capture_state),
            self.foliage_refused,
            encoded,
        )
    }

    pub fn status(&self) -> Option<String> {
        self.foreground.status(self.live.is_some())
    }
}
