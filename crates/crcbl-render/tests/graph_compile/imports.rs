//! Import tracking, deduplication, conflicts and cross-frame ledgers.

use super::{Harness, scene_color};
use crcbl_hal::{Format, ResourceState};
use crcbl_render::graph::{GraphError, ImportField, ImportedBuffer, ImportedImage, InitialClaim};
use crcbl_render::transient::TransientPool;

/// **A tracked import that contradicts the last frame is refused at compile
/// time**, which is the only place it can be caught before a validation layer
/// on CI catches it.
///
/// [`ImportedImage::initial`] is the one thing in a graph nothing derives, and
/// a wrong one is silent all the way down: the frame records, the picture is
/// right, and the barrier that was supposed to order this frame after the last
/// one carries `srcStageMask = NONE, srcAccessMask = NONE` instead. Two images
/// have shipped that bug — a readback path and a 1×1 shadow placeholder — and
/// both looked exactly like the second frame below.
///
/// So the pool remembers what the previous graph *left* the image in, and this
/// checks all three halves of that: the honest first frame is accepted, the
/// repeat `Undefined` is rejected by name and by message, and the corrected
/// declaration is accepted again. Without the last one the test would pass just
/// as well against a `compile` that refused every tracked import.
#[test]
fn a_tracked_import_that_contradicts_the_last_frame_is_refused() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let atlas = harness.tracked_target(Format::Bgra8UnormSrgb);

    let write_into = |pool: &TransientPool, imported: ImportedImage| {
        let mut graph = harness.graph();
        let target = graph.import_image("shadow-atlas", imported);
        graph
            .add_render_pass("atlas")
            .clear_color(target, [0.0; 4])
            .execute(|_| {});
        graph.compile(pool)
    };

    let first =
        write_into(&pool, atlas).expect("nothing has been left for the first frame to contradict");
    harness.record(|encoder| {
        first
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });

    // The scope the rest of this test asserts inside: a guard that reads an
    // empty ledger accepts everything, and would pass every line below.
    assert_eq!(
        pool.imported_image_use(atlas.image),
        Some(ResourceState::ShaderRead),
        "the frame's trailing barrier reached `final_state`, so that is what it left"
    );

    let error = write_into(&pool, atlas)
        .expect_err("a second `Undefined` is a barrier with no source scope");
    assert!(
        matches!(
            error,
            GraphError::ImportStateMismatch {
                declared: ResourceState::Undefined,
                left: ResourceState::ShaderRead,
                ..
            }
        ),
        "{error:?}"
    );
    let text = error.to_string();
    for part in ["shadow-atlas", "Undefined", "ShaderRead"] {
        assert!(text.contains(part), "{part:?} missing from {text:?}");
    }

    let honest = ImportedImage {
        initial: ResourceState::ShaderRead,
        ..atlas
    };
    let second = write_into(&pool, honest).expect("declaring what was left is accepted");
    assert_eq!(
        second.passes()[0].barriers().images[0].from,
        ResourceState::ShaderRead,
        "and the barrier it produces is the one that orders the two frames"
    );
    harness.record(|encoder| {
        second
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// An image two subsystems import: they name it differently, they do not know
/// about each other, and they hand the graph the same handle.
///
/// Declared `ShaderRead` at both ends because that is what an importer keeping
/// a page across frames says — the ledger is empty on a first frame, so the
/// declaration stands on its own.
fn shared_page(harness: &Harness) -> ImportedImage {
    ImportedImage {
        initial: ResourceState::ShaderRead,
        final_state: ResourceState::ShaderRead,
        ..harness.tracked_target(Format::Bgra8UnormSrgb)
    }
}

/// **One handle imported twice is one node with one state tracker**, so the
/// pass that reads it is barriered against the pass that wrote it.
///
/// `import_image` used to push a node per call, which gave a handle imported
/// twice two ids with *independent* trackers — each starting at its own
/// declared [`ImportedImage::initial`], neither seeing what the other did. A
/// write through one id and a read through the other were then two accesses to
/// one `VkImage` with nothing between them: the reader's tracker was already in
/// `ShaderRead`, so the graph computed no transition and emitted **no barrier
/// at all**. That is a read-after-write with `write_barriers: 0` — the hazard
/// class [`InitialClaim`] exists to close, arriving through a different door,
/// and one nothing stopped a second subsystem from opening.
///
/// The observable is the reading pass's own barrier record: one image barrier
/// on the id both importers hold, `ColorAttachment` → `ShaderRead`. Against the
/// old behaviour that record is empty, and the recorded stream one call short.
#[test]
fn one_image_imported_twice_is_one_node_with_one_tracker() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let page = shared_page(&harness);

    let mut graph = harness.graph();
    let feed = graph.import_image("base-colour-page", page);
    let sample = graph.import_image("material-page", page);
    assert_eq!(
        feed, sample,
        "a repeat import of one handle is the id already issued for it"
    );

    graph
        .add_render_pass("feed")
        .clear_color(feed, [0.0; 4])
        .execute(|ctx| {
            ctx.encoder().draw(0..3, 0..1);
        });
    graph
        .add_compute_pass("shade")
        .read_image(sample)
        .execute(|ctx| {
            ctx.encoder().dispatch(1, 1, 1);
        });

    let compiled = graph.compile(&pool).expect("a legal frame");
    assert_eq!(compiled.passes().len(), 2);

    let shade = compiled.passes()[1].barriers();
    assert_eq!(
        shade.images.len(),
        1,
        "the read has to be ordered after the write, and there is nothing else \
         in the frame to barrier: {shade:?}"
    );
    assert_eq!(
        shade.images[0].image, feed,
        "and it names the one node both importers got"
    );
    assert_eq!(
        shade.images[0].from,
        ResourceState::ColorAttachment,
        "the source scope is the feed pass's write; two trackers had nothing to name"
    );
    assert_eq!(shade.images[0].to, ResourceState::ShaderRead);

    // The node keeps the first label, so the dump does not move when a caller
    // reorders two unrelated imports.
    let dump = compiled.dump();
    assert!(dump.contains("base-colour-page"), "{dump}");
    assert!(
        !dump.contains("material-page"),
        "the second import is the same node, not a second one: {dump}"
    );

    assert!(
        compiled.final_barriers().is_empty(),
        "the frame already ends in `final_state`, and there is no second node to \
         return separately: {:?}",
        compiled.final_barriers()
    );

    let expected = compiled.barrier_batches().len();
    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("execution succeeded");
    });
    assert_eq!(
        harness.recorded_barriers().len(),
        expected,
        "the stream the backend saw is the plan"
    );
    assert_eq!(
        pool.imported_image_use(page.image),
        Some(ResourceState::ShaderRead),
        "one ledger entry for one handle, not one per import call"
    );
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// **A repeat import that contradicts the first one is refused**, because
/// keeping the first would be the graph ignoring a declaration.
///
/// Sharing the id is what makes two subsystems importing one target work at
/// all, and it is only sound while the two are importing the *same* thing. A
/// second declaration naming a different `final_state` is the importer saying
/// the frame must leave the image somewhere else; there is one node and one
/// trailing barrier, so obeying both is not available and silently obeying the
/// first is how the loser finds out three frames later.
///
/// The second half — the identical re-import that must still compile — is what
/// keeps this from passing against a `compile` that refused every repeat.
#[test]
fn two_imports_of_one_image_that_disagree_are_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let page = shared_page(&harness);

    let shading_graph = |second: ImportedImage| {
        let mut graph = harness.graph();
        let feed = graph.import_image("base-colour-page", page);
        let sample = graph.import_image("material-page", second);
        assert_eq!(
            feed, sample,
            "the id is still the first one; `compile` is where the conflict is answered"
        );
        graph
            .add_render_pass("feed")
            .clear_color(feed, [0.0; 4])
            .execute(|_| {});
        graph
            .add_compute_pass("shade")
            .read_image(sample)
            .execute(|_| {});
        graph.compile(&pool)
    };

    let error = shading_graph(ImportedImage {
        final_state: ResourceState::ColorAttachment,
        ..page
    })
    .expect_err("one node cannot end the frame in two states");
    assert!(
        matches!(
            error,
            GraphError::ImportDeclarationConflict {
                field: ImportField::FinalState,
                ..
            }
        ),
        "{error:?}"
    );
    let text = error.to_string();
    for part in [
        "base-colour-page",
        "final_state",
        "ShaderRead",
        "ColorAttachment",
    ] {
        assert!(text.contains(part), "{part:?} missing from {text:?}");
    }

    // Every remaining field, one at a time, and each named rather than folded
    // into one "these differ": which one disagrees is the whole difference
    // between "the two are out of step about synchronisation" and "one of them
    // imported the wrong thing". One case per field because the six comparisons
    // in `image_import_conflict` are near-identical blocks, which is where a
    // copy-paste puts the wrong field name on the right comparison — and every
    // field has to appear here or the case that goes uncovered is the one
    // reported as agreement.
    let elsewhere = harness.tracked_target(Format::Bgra8UnormSrgb);
    let differs = [
        (
            ImportField::View,
            ImportedImage {
                view: elsewhere.view,
                ..page
            },
            "a second view is a second thing to bind, and only one is bound",
        ),
        (
            ImportField::Format,
            ImportedImage {
                format: Format::Rgba8UnormSrgb,
                ..page
            },
            "one image has one format, and the barrier's aspect follows it",
        ),
        (
            ImportField::Extent,
            ImportedImage {
                extent: (7, 11),
                ..page
            },
            "a subresource range is computed from the extent, so two extents barrier two regions",
        ),
        (
            ImportField::Initial,
            ImportedImage {
                initial: ResourceState::TransferDst,
                ..page
            },
            "the first barrier's source scope comes from `initial`, and there is one first barrier",
        ),
        (
            ImportField::Claim,
            ImportedImage {
                claim: InitialClaim::Acquired,
                ..page
            },
            "`Acquired` opts the import out of the ledger check; `Tracked` does not",
        ),
        (
            ImportField::FinalState,
            ImportedImage {
                final_state: ResourceState::TransferSrc,
                ..page
            },
            "one node cannot end the frame in two states",
        ),
    ];
    for (field, second, why) in differs {
        let error = shading_graph(second).expect_err(why);
        assert!(
            matches!(
                error,
                GraphError::ImportDeclarationConflict { field: named, .. } if named == field
            ),
            "expected a conflict named {field:?} ({why}), got {error:?}"
        );
    }

    shading_graph(page).expect("an identical re-import is the ordinary case, and is legal");
}

/// **A swapchain image may declare `Undefined` on every frame, forever**, and
/// that is the case the check must not break.
///
/// It is not the same declaration as the one above even though it reads
/// identically. An acquired image arrives behind a semaphore that the
/// submission running this graph waits on, so the frame is already ordered
/// after everything the presentation engine and the previous frame did with it
/// — the first barrier has no ordering left to carry and only has to reach the
/// layout. [`InitialClaim::Acquired`] is the importer saying so, and the ledger
/// deliberately holds nothing about one: this frame hands the image back to a
/// ring the engine does not control, so there is nothing true to write down.
#[test]
fn an_acquired_import_may_declare_undefined_every_frame() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);
    assert_eq!(target.claim, InitialClaim::Acquired);

    // More laps than the frames the engine keeps in flight, so at least one of
    // them follows a frame that both wrote the image and handed it back.
    for lap in 0..4 {
        let mut graph = harness.graph();
        let swap = graph.import_image("swapchain", target);
        graph
            .add_render_pass("clear")
            .clear_color(swap, [0.0; 4])
            .execute(|_| {});
        let compiled = graph
            .compile(&pool)
            .unwrap_or_else(|error| panic!("lap {lap} of an acquired image: {error}"));
        assert_eq!(
            compiled.passes()[0].barriers().images[0].from,
            ResourceState::Undefined,
            "an acquired image's contents are undefined on every lap, not just the first"
        );
        harness.record(|encoder| {
            compiled
                .execute(harness.device.as_ref(), &mut pool, encoder, None)
                .expect("executed");
        });
        assert_eq!(
            pool.imported_image_use(target.image),
            None,
            "an acquired import is never checked, so nothing records one"
        );
    }
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// The ledger is written by [`CompiledGraph::execute`], not by `compile`, and
/// holds [`ImportedImage::final_state`].
///
/// The three claims a wrong implementation could still satisfy while the test
/// above passed, stated on their own: that a *compiled and dropped* graph
/// leaves nothing behind — it recorded no commands, so a following frame
/// ordered against it would be ordered against writes the GPU never performed —
/// that what is recorded is the state the trailing barrier reached rather than
/// the one the last pass happened to want, and that an image no graph has run
/// with is absent rather than defaulted.
#[test]
fn the_import_ledger_records_what_the_frame_actually_left() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let atlas = harness.tracked_target(Format::Bgra8UnormSrgb);
    assert_eq!(
        pool.imported_image_use(atlas.image),
        None,
        "no graph has run with this image"
    );

    let mut graph = harness.graph();
    let target = graph.import_image("shadow-atlas", atlas);
    graph
        .add_render_pass("atlas")
        .clear_color(target, [0.0; 4])
        .execute(|_| {});
    let compiled = graph.compile(&pool).expect("a legal frame");
    assert_eq!(
        pool.imported_image_use(atlas.image),
        None,
        "compiling records nothing: a graph that is dropped rather than executed ran no commands"
    );

    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(
        pool.imported_image_use(atlas.image),
        Some(atlas.final_state),
        "the trailing barrier leaves it in `final_state`, not in the `ColorAttachment` the pass \
         asked for"
    );
    assert_ne!(
        atlas.final_state,
        ResourceState::ColorAttachment,
        "or this assertion could not tell the two apart"
    );
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// **A buffer import that contradicts the last frame is refused too**, and a
/// buffer is the case nothing else in the stack would ever notice.
///
/// [`ImportedBuffer::initial`] is the image declaration about a resource with no
/// layout, so everything that would have caught the image version is blind to
/// this one: no layout to look wrong in a capture, no discard to see, nothing
/// but a barrier quietly carrying `srcStageMask = NONE` while the previous
/// frame's dispatch is still writing the same buffer. The cull counters, the
/// light grid and the readback slots are all imports of exactly this shape, and
/// none of them has an acquire semaphore to be exempt behind — which is why
/// there is no `InitialClaim` here to opt one out.
///
/// The three halves the image test asserts, restated: the honest first frame is
/// accepted, the repeat `Undefined` is rejected by name and by message, and the
/// corrected declaration is accepted *and produces the barrier that orders the
/// two frames*. Without that last one this would pass just as well against a
/// `compile` that refused every buffer import.
#[test]
fn a_buffer_import_that_contradicts_the_last_frame_is_refused() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let grid = harness.owned_buffer();

    // The pass read-modify-writes it and the frame after only reads it, so
    // `final_state` is neither the declaration nor the access the pass asked
    // for — the ledger cannot agree with it by echoing either one.
    let declaring = |pool: &TransientPool, initial| {
        let mut graph = harness.graph();
        let froxels = graph.import_buffer(
            "light-grid",
            ImportedBuffer {
                buffer: grid,
                initial,
                final_state: ResourceState::ShaderRead,
            },
        );
        graph
            .add_compute_pass("light-cluster")
            .use_buffer(froxels, ResourceState::ShaderReadWrite)
            .execute(|ctx| {
                ctx.encoder().dispatch(1, 1, 1);
            });
        graph.compile(pool)
    };

    let first = declaring(&pool, ResourceState::Undefined)
        .expect("nothing has been left for the first frame to contradict");
    assert_eq!(
        first.passes()[0].barriers().buffers[0].from,
        ResourceState::Undefined,
        "a buffer nothing has written yet has no source scope to name, which is the one \
         time `Undefined` is the truth"
    );
    harness.record(|encoder| {
        first
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });

    // The scope every line below sits inside: a guard reading an empty ledger
    // accepts everything, and would pass the rest of this test unchanged.
    assert_eq!(
        pool.imported_buffer_use(grid),
        Some(ResourceState::ShaderRead),
        "the frame's trailing barrier reached `final_state`, so that is what it left"
    );

    let error = declaring(&pool, ResourceState::Undefined)
        .expect_err("a second `Undefined` is a barrier with no source scope");
    assert!(
        matches!(
            error,
            GraphError::BufferImportStateMismatch {
                declared: ResourceState::Undefined,
                left: ResourceState::ShaderRead,
                ..
            }
        ),
        "{error:?}"
    );
    let text = error.to_string();
    for part in ["light-grid", "Undefined", "ShaderRead"] {
        assert!(text.contains(part), "{part:?} missing from {text:?}");
    }

    let second =
        declaring(&pool, ResourceState::ShaderRead).expect("declaring what was left is accepted");
    assert_eq!(
        second.passes()[0].barriers().buffers[0].from,
        ResourceState::ShaderRead,
        "and the barrier it produces is the one that orders the two frames"
    );
    harness.record(|encoder| {
        second
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// **One buffer handle imported twice is one node with one state tracker**,
/// exactly as an image is and with less to see when it is not.
///
/// A buffer has no layout, so the missing barrier leaves no wrong-layout
/// fingerprint for a capture to show: the dispatch that writes the grid and the
/// draw that reads it are simply unordered, and the numbers are whichever ones
/// the driver got round to. Two ids on one handle produced exactly that — the
/// reader's tracker sat at the declared `ShaderRead` and the graph computed no
/// transition.
///
/// The observable is the reading pass's barrier record: one buffer barrier,
/// `ShaderReadWrite` → `ShaderRead`. Against the old behaviour it is empty.
#[test]
fn one_buffer_imported_twice_is_one_node_with_one_tracker() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let grid = harness.owned_buffer();
    let declared = ImportedBuffer {
        buffer: grid,
        initial: ResourceState::ShaderRead,
        final_state: ResourceState::ShaderRead,
    };

    let mut graph = harness.graph();
    let cluster = graph.import_buffer("light-grid", declared);
    let shade = graph.import_buffer("froxels", declared);
    assert_eq!(
        cluster, shade,
        "a repeat import of one handle is the id already issued for it"
    );

    graph
        .add_compute_pass("light-cluster")
        .use_buffer(cluster, ResourceState::ShaderReadWrite)
        .execute(|ctx| {
            ctx.encoder().dispatch(1, 1, 1);
        });
    graph
        .add_compute_pass("shade")
        .read_buffer(shade)
        .execute(|ctx| {
            ctx.encoder().dispatch(1, 1, 1);
        });

    let compiled = graph.compile(&pool).expect("a legal frame");
    let reading = compiled.passes()[1].barriers();
    assert_eq!(
        reading.buffers.len(),
        1,
        "the read has to be ordered after the dispatch that wrote it: {reading:?}"
    );
    assert_eq!(reading.buffers[0].buffer, cluster);
    assert_eq!(
        reading.buffers[0].from,
        ResourceState::ShaderReadWrite,
        "the source scope is the clustering dispatch; two trackers had nothing to name"
    );
    assert_eq!(reading.buffers[0].to, ResourceState::ShaderRead);

    let expected = compiled.barrier_batches().len();
    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("execution succeeded");
    });
    assert_eq!(
        harness.recorded_barriers().len(),
        expected,
        "the stream the backend saw is the plan"
    );
    assert_eq!(
        pool.imported_buffer_use(grid),
        Some(ResourceState::ShaderRead),
        "one ledger entry for one handle, not one per import call"
    );
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// **A repeat buffer import that contradicts the first one is refused.** See
/// [`two_imports_of_one_image_that_disagree_are_refused`]; a buffer declaration
/// is the two state fields, so `initial` is the disagreement to check here —
/// the one that decides what this frame's first barrier orders against.
#[test]
fn two_imports_of_one_buffer_that_disagree_are_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let grid = harness.owned_buffer();
    let declared = ImportedBuffer {
        buffer: grid,
        initial: ResourceState::ShaderRead,
        final_state: ResourceState::ShaderRead,
    };

    let clustering = |second: ImportedBuffer| {
        let mut graph = harness.graph();
        let cluster = graph.import_buffer("light-grid", declared);
        let shade = graph.import_buffer("froxels", second);
        assert_eq!(
            cluster, shade,
            "the id is still the first one; `compile` is where the conflict is answered"
        );
        graph
            .add_compute_pass("light-cluster")
            .use_buffer(cluster, ResourceState::ShaderReadWrite)
            .execute(|_| {});
        graph
            .add_compute_pass("shade")
            .read_buffer(shade)
            .execute(|_| {});
        graph.compile(&pool)
    };

    let error = clustering(ImportedBuffer {
        initial: ResourceState::Undefined,
        ..declared
    })
    .expect_err("one node cannot start the frame in two states");
    assert!(
        matches!(
            error,
            GraphError::BufferImportDeclarationConflict {
                field: ImportField::Initial,
                ..
            }
        ),
        "{error:?}"
    );
    let text = error.to_string();
    for part in ["light-grid", "initial", "ShaderRead", "Undefined"] {
        assert!(text.contains(part), "{part:?} missing from {text:?}");
    }

    clustering(declared).expect("an identical re-import is the ordinary case, and is legal");
}

/// The buffer ledger is written by [`CompiledGraph::execute`], not by `compile`,
/// and holds [`ImportedBuffer::final_state`].
///
/// The claims a wrong implementation could still satisfy while the test above
/// passed, stated on their own: that a *compiled and dropped* graph leaves
/// nothing behind — it recorded no commands, so a following frame ordered
/// against it would be ordered against writes the GPU never performed — that
/// what is recorded is the state the trailing barrier reached rather than the
/// one the pass happened to want, and that a buffer no graph has run with is
/// absent rather than defaulted.
///
/// [`CompiledGraph::execute`]: crcbl_render::graph::CompiledGraph::execute
#[test]
fn the_buffer_import_ledger_records_what_the_frame_actually_left() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let grid = harness.owned_buffer();
    assert_eq!(
        pool.imported_buffer_use(grid),
        None,
        "no graph has run with this buffer"
    );

    let mut graph = harness.graph();
    let froxels = graph.import_buffer(
        "light-grid",
        ImportedBuffer {
            buffer: grid,
            initial: ResourceState::Undefined,
            final_state: ResourceState::ShaderRead,
        },
    );
    graph
        .add_compute_pass("light-cluster")
        .use_buffer(froxels, ResourceState::ShaderReadWrite)
        .execute(|ctx| {
            ctx.encoder().dispatch(1, 1, 1);
        });
    let compiled = graph.compile(&pool).expect("a legal frame");
    assert_eq!(
        pool.imported_buffer_use(grid),
        None,
        "compiling records nothing: a graph that is dropped rather than executed ran no commands"
    );

    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(
        pool.imported_buffer_use(grid),
        Some(ResourceState::ShaderRead),
        "the trailing barrier leaves it in `final_state`, not in the `ShaderReadWrite` the pass \
         asked for"
    );
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// An imported resource that no pass touches is *not* an error: importing one
/// purely to transition it is a legitimate thing to ask for, and the graph does
/// exactly that.
#[test]
fn an_untouched_import_is_transitioned_rather_than_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);
    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    let swap = graph.import_image("swapchain", target);
    let _ = swap;
    graph
        .add_render_pass("forward")
        .clear_color(color, [0.0; 4])
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("an untouched import is legal");
    let last = compiled.final_barriers();
    assert_eq!(last.images.len(), 1);
    assert_eq!(last.images[0].from, ResourceState::Undefined);
    assert_eq!(last.images[0].to, ResourceState::Present);
}

/// An import already in its final state needs no trailing barrier. The graph is
/// finished with it, so the transition would guard nothing and change no layout
/// — unlike a write-after-write *between two passes*, which is a real hazard and
/// does get one.
#[test]
fn an_import_left_in_its_final_state_gets_no_trailing_barrier() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut target = harness.target(Format::Bgra8UnormSrgb);
    target.final_state = ResourceState::ColorAttachment;

    let mut graph = harness.graph();
    let swap = graph.import_image("swapchain", target);
    graph
        .add_render_pass("forward")
        .clear_color(swap, [0.0; 4])
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    assert!(
        compiled.final_barriers().is_empty(),
        "{:?}",
        compiled.final_barriers()
    );
}
