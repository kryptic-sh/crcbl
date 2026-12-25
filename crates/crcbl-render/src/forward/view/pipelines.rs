//! A view's pipeline layouts and pipeline sets, and the content passes
//! built against them.

use super::*;

/// The layouts and pipelines a view's froxel volume and reflection march are
/// built against, compiled before [`View::build`] and handed to it.
///
/// **Apart from the passes** so the camera's can be compiled in the renderer's
/// mesh-pass batch, beside the compiles they would otherwise follow — see
/// `ForwardRenderer::build`. A view made later builds its own with
/// [`ViewPipelines::new`]. Both list their members out of
/// [`ViewPipelineLayouts`].
pub(in crate::forward) struct ViewPipelines {
    pub(in crate::forward) volumetric: VolumetricPipelines,
    pub(in crate::forward) ssr: SsrPipelines,
}

impl ViewPipelines {
    /// Both sets, out of a [`pipeline_batch`] of their own, for a view built
    /// after the renderer: there is no build's batch left for it to join. The
    /// members are [`ViewPipelineLayouts`]', in the order the build lists
    /// them.
    ///
    /// `service` runs before each round of the batch, or before each pipeline
    /// where the batch is serial — see `crate::pipeline_batch`.
    ///
    /// # Errors
    ///
    /// [`HalError`] from any seam call, having released whatever it created.
    pub(in crate::forward) fn new(
        device: &dyn Device,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let mut pending = Partial::new(device);
        let layouts = ViewPipelineLayouts::new(device, &mut pending)?;
        let leading = layouts.leading(device);
        let trailing = layouts.trailing(device);
        let jobs: Vec<&pipeline_batch::Job<'_, _>> = leading
            .iter()
            .map(|job| job as &pipeline_batch::Job<'_, _>)
            .chain(
                trailing
                    .iter()
                    .map(|job| job as &pipeline_batch::Job<'_, _>),
            )
            .collect();
        let mut made = pipeline_batch::create_listed(device, service, &jobs).into_iter();
        let mut next = || {
            made.next()
                .unwrap_or_else(|| unreachable!("one result per job"))
        };
        let leading = leading.each_ref().map(|_| next());
        let trailing = trailing.each_ref().map(|_| next());
        layouts.finish(pending, leading, trailing)
    }
}

/// One member of [`ViewPipelineLayouts`]' share of a batch.
type ViewMember = fn(ViewPipelineLayouts, &dyn Device) -> Result<Pipeline, HalError>;

/// [`ViewPipelines`]' layouts, created ahead of the pipelines so each pipeline
/// can be one member of a [`pipeline_batch`]: the renderer's mesh batch for the
/// camera's sets, a batch of their own for a view made later.
///
/// **The one list of the sets' members and of how they are read back** —
/// [`leading`](Self::leading), [`trailing`](Self::trailing) and
/// [`finish`](Self::finish) — so the two batches cannot drift apart from each
/// other. Within it, `finish` names the results in [`Self::LEADING`]'s and
/// [`Self::TRAILING`]'s order, so a member moved in a list moves in `finish`'s
/// patterns too: a compute and a graphics member swapped panics there, but two
/// graphics members swapped would hand each set the other's pipeline.
///
/// Handles only, and `Copy` so each job can take them: nothing here owns them
/// until [`finish`](Self::finish) hands them to the sets.
#[derive(Clone, Copy, Debug)]
pub(in crate::forward) struct ViewPipelineLayouts {
    volumetric: VolumetricLayouts,
    ssr: SsrLayouts,
}

impl ViewPipelineLayouts {
    /// Each set's costly compile — the volume's scatter pass and the march —
    /// which a batch lists first, so both are in its first round whatever a
    /// round's size.
    const LEADING: [ViewMember; 2] = [
        |layouts, device| layouts.volumetric.scatter(device).map(Pipeline::Compute),
        |layouts, device| {
            layouts
                .ssr
                .march(device, ForwardRenderer::build_fullscreen)
                .map(Pipeline::Graphics)
        },
    ];

    /// The sets' other members, never timed alone and taken to be cheap, which
    /// a batch lists after everything else in it.
    const TRAILING: [ViewMember; 3] = [
        |layouts, device| layouts.volumetric.integrate(device).map(Pipeline::Compute),
        |layouts, device| {
            layouts
                .volumetric
                .composite(device, ForwardRenderer::build_fullscreen)
                .map(Pipeline::Graphics)
        },
        |layouts, device| {
            layouts
                .ssr
                .blur(device, ForwardRenderer::build_fullscreen)
                .map(Pipeline::Graphics)
        },
    ];

    /// Creates the volume's layouts and the march's, each held in `pending` —
    /// so the caller's guard releases them if anything after fails.
    ///
    /// # Errors
    ///
    /// [`HalError`] from any layout.
    pub(in crate::forward) fn new(
        device: &dyn Device,
        pending: &mut Partial<'_>,
    ) -> Result<Self, HalError> {
        Ok(Self {
            volumetric: VolumetricLayouts::new(device, pending)?,
            ssr: SsrLayouts::new(device, pending)?,
        })
    }

    /// The jobs a batch lists first — see [`Self::LEADING`].
    pub(in crate::forward) fn leading<'a>(
        self,
        device: &'a dyn Device,
    ) -> [impl Fn() -> Result<Pipeline, HalError> + 'a; Self::LEADING.len()] {
        Self::LEADING.map(|member| move || member(self, device))
    }

    /// The jobs a batch lists last — see [`Self::TRAILING`].
    pub(in crate::forward) fn trailing<'a>(
        self,
        device: &'a dyn Device,
    ) -> [impl Fn() -> Result<Pipeline, HalError> + 'a; Self::TRAILING.len()] {
        Self::TRAILING.map(|member| move || member(self, device))
    }

    /// Both sets, out of these layouts and the batch's results for
    /// [`leading`](Self::leading) and [`trailing`](Self::trailing), each in its
    /// jobs' order.
    ///
    /// **All or nothing**: every success is held in `pending`, which holds the
    /// layouts already, before any error propagates — the batch ran each member
    /// whatever the others returned, and dropping an unvisited result does not
    /// release its handle. On an error `pending` releases everything it holds;
    /// on success the sets own it all and `pending` lets go.
    ///
    /// # Errors
    ///
    /// The first failed member's [`HalError`].
    pub(in crate::forward) fn finish(
        self,
        mut pending: Partial<'_>,
        [scatter, march]: [Result<Pipeline, HalError>; Self::LEADING.len()],
        [integrate, composite, blur]: [Result<Pipeline, HalError>; Self::TRAILING.len()],
    ) -> Result<ViewPipelines, HalError> {
        for pipeline in [&scatter, &march, &integrate, &composite, &blur]
            .into_iter()
            .flatten()
        {
            pending.add(*pipeline);
        }
        let volumetric = self.volumetric.finish(
            scatter?.compute(),
            integrate?.compute(),
            composite?.graphics(),
        );
        let ssr = self.ssr.finish(march?.graphics(), blur?.graphics());
        pending.keep();
        Ok(ViewPipelines { volumetric, ssr })
    }
}

/// The water and grass passes one [`View::build_content`] call builds — each
/// [`None`] where the call was not asked for it.
///
/// **Their pipelines are one [`pipeline_batch`]**, compiled side by side where
/// the device allows it: on a cold driver cache each is a shader compilation,
/// none needs another, and a frame that first has both a body and a field
/// would otherwise pay the water passes' compiles and then the grass passes'.
/// A backend that cannot take pipelines from several threads creates them one
/// after another, as `crate::pipeline_batch` decides.
pub(in crate::forward) struct ContentPasses {
    pub(in crate::forward) water: Option<Water>,
    pub(in crate::forward) grass: Option<Grass>,
}

impl ContentPasses {
    /// Builds the water passes where `water` and the grass passes where
    /// `grass`, for `frames` frames in flight, lit through `shadow_sampler`.
    ///
    /// **All or nothing**: a failure part-way releases everything this call
    /// created — the batch's other members included, since every member runs
    /// whatever the others return — so the caller has nothing to clean up.
    ///
    /// `service` runs before each round of the batch, or before each pipeline
    /// where the batch is serial — see `crate::pipeline_batch`.
    ///
    /// # Errors
    ///
    /// [`HalError`] from any seam call.
    pub(in crate::forward) fn new(
        device: &dyn Device,
        frames: usize,
        shadow_sampler: SamplerHandle,
        water: bool,
        grass: bool,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let (water, grass) = Self::pipelines(device, water, grass, service)?;
        // Each pass releases its own set on its failure; the grass set, which
        // nothing owns yet while the water passes are built, is released here.
        let water = match water.map(|set| Water::new(device, set, frames, shadow_sampler)) {
            None => None,
            Some(Ok(pass)) => Some(pass),
            Some(Err(error)) => {
                if let Some(set) = grass {
                    set.destroy(device);
                }
                return Err(error);
            }
        };
        let grass = match grass.map(|set| Grass::new(device, set, frames, shadow_sampler)) {
            None => None,
            Some(Ok(pass)) => Some(pass),
            Some(Err(error)) => {
                if let Some(pass) = water {
                    pass.destroy(device);
                }
                return Err(error);
            }
        };
        Ok(Self { water, grass })
    }

    /// The water and grass passes' pipeline sets, out of one batch.
    ///
    /// **The water surface and every grass draw lead**, so each is in the
    /// earliest round its place allows whatever a round's size: the surface was
    /// the water passes' costly compile when they were timed apart, and each
    /// grass draw is a compile on the order of the forward pass's. The water
    /// copy and the grass dispatches, never timed alone and taken to be cheap,
    /// trail them.
    fn pipelines(
        device: &dyn Device,
        water: bool,
        grass: bool,
        service: &mut dyn FnMut(),
    ) -> Result<(Option<WaterPipelines>, Option<GrassPipelines>), HalError> {
        // Every layout and, once the batch is back, every pipeline it made, held
        // until both sets are whole.
        let mut pending = Partial::new(device);
        let water = if water {
            Some(WaterLayouts::new(device, &mut pending)?)
        } else {
            None
        };
        let grass = if grass {
            Some(GrassLayouts::new(device, &mut pending)?)
        } else {
            None
        };
        let surface = water.map(|layouts| move || layouts.surface(device).map(Pipeline::Graphics));
        let draws = grass.map(|layouts| {
            GrassLayouts::DRAWS
                .map(|draw| move || layouts.draw(device, draw).map(Pipeline::Graphics))
        });
        let copy = water.map(|layouts| {
            move || {
                layouts
                    .copy(device, ForwardRenderer::build_fullscreen_with)
                    .map(Pipeline::Graphics)
            }
        });
        let clear = grass.map(|layouts| move || layouts.clear(device).map(Pipeline::Compute));
        let generate = grass.map(|layouts| move || layouts.generate(device).map(Pipeline::Compute));
        // In the order the results are read back out of below.
        let mut jobs: Vec<&pipeline_batch::Job<'_, _>> = Vec::new();
        if let Some(job) = &surface {
            jobs.push(job);
        }
        for job in draws.iter().flatten() {
            jobs.push(job);
        }
        if let Some(job) = &copy {
            jobs.push(job);
        }
        if let Some(job) = &clear {
            jobs.push(job);
        }
        if let Some(job) = &generate {
            jobs.push(job);
        }
        let made = pipeline_batch::create_listed(device, service, &jobs);
        // Every success is held before any error propagates: the batch ran each
        // member whatever the others returned, and dropping an unvisited result
        // does not release its handle.
        for pipeline in made.iter().flatten() {
            pending.add(*pipeline);
        }
        let mut made = made.into_iter();
        let mut next = || {
            made.next()
                .unwrap_or_else(|| unreachable!("one result per job"))
        };
        let surface = water.map(|_| next());
        let draws = grass.map(|_| GrassLayouts::DRAWS.map(|_| next()));
        let copy = water.map(|_| next());
        let clear = grass.map(|_| next());
        let generate = grass.map(|_| next());
        let water = match (water, surface, copy) {
            (Some(layouts), Some(surface), Some(copy)) => {
                Some(layouts.finish(copy?.graphics(), surface?.graphics()))
            }
            _ => None,
        };
        let grass = match (grass, draws, clear, generate) {
            (Some(layouts), Some(draws), Some(clear), Some(generate)) => {
                let [raster, shell, fin, blade_near, blade_far] = draws;
                Some(layouts.finish(
                    clear?.compute(),
                    generate?.compute(),
                    [
                        raster?.graphics(),
                        shell?.graphics(),
                        fin?.graphics(),
                        blade_near?.graphics(),
                        blade_far?.graphics(),
                    ],
                ))
            }
            _ => None,
        };
        pending.keep();
        Ok((water, grass))
    }
}
