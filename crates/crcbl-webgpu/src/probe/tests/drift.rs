use crate::probe::*;

/// `web/engine/gpu-probe.js` and its split modules — the page's half of
/// this file's state codes, pulled in whole so the mirror can be checked
/// without a browser.
///
/// `include_str!` resolves against this file, so the crate is coupled to the
/// repository's layout on purpose. Move the page's half and this stops
/// compiling, which is a failure nobody can read as a pass.
const GPU_PROBE_JS: &[crate::js_mirror::SourceFile] = &[
    (
        "web/engine/gpu-probe.js",
        include_str!("../../../../../web/engine/gpu-probe.js"),
    ),
    (
        "web/engine/gpu-probe/adapter.js",
        include_str!("../../../../../web/engine/gpu-probe/adapter.js"),
    ),
    (
        "web/engine/gpu-probe/bc-sample.js",
        include_str!("../../../../../web/engine/gpu-probe/bc-sample.js"),
    ),
    (
        "web/engine/gpu-probe/clamp.js",
        include_str!("../../../../../web/engine/gpu-probe/clamp.js"),
    ),
    (
        "web/engine/gpu-probe/copy-chain.js",
        include_str!("../../../../../web/engine/gpu-probe/copy-chain.js"),
    ),
    (
        "web/engine/gpu-probe/depth.js",
        include_str!("../../../../../web/engine/gpu-probe/depth.js"),
    ),
    (
        "web/engine/gpu-probe/device.js",
        include_str!("../../../../../web/engine/gpu-probe/device.js"),
    ),
    (
        "web/engine/gpu-probe/dispatch-indirect.js",
        include_str!("../../../../../web/engine/gpu-probe/dispatch-indirect.js"),
    ),
    (
        "web/engine/gpu-probe/dispatch.js",
        include_str!("../../../../../web/engine/gpu-probe/dispatch.js"),
    ),
    (
        "web/engine/gpu-probe/draw.js",
        include_str!("../../../../../web/engine/gpu-probe/draw.js"),
    ),
    (
        "web/engine/gpu-probe/fill.js",
        include_str!("../../../../../web/engine/gpu-probe/fill.js"),
    ),
    (
        "web/engine/gpu-probe/first-instance.js",
        include_str!("../../../../../web/engine/gpu-probe/first-instance.js"),
    ),
    (
        "web/engine/gpu-probe/indirect-draw.js",
        include_str!("../../../../../web/engine/gpu-probe/indirect-draw.js"),
    ),
    (
        "web/engine/gpu-probe/limits.js",
        include_str!("../../../../../web/engine/gpu-probe/limits.js"),
    ),
    (
        "web/engine/gpu-probe/msaa.js",
        include_str!("../../../../../web/engine/gpu-probe/msaa.js"),
    ),
    (
        "web/engine/gpu-probe/occlusion.js",
        include_str!("../../../../../web/engine/gpu-probe/occlusion.js"),
    ),
    (
        "web/engine/gpu-probe/parity.js",
        include_str!("../../../../../web/engine/gpu-probe/parity.js"),
    ),
    (
        "web/engine/gpu-probe/pass-span.js",
        include_str!("../../../../../web/engine/gpu-probe/pass-span.js"),
    ),
    (
        "web/engine/gpu-probe/pipelines.js",
        include_str!("../../../../../web/engine/gpu-probe/pipelines.js"),
    ),
    (
        "web/engine/gpu-probe/present.js",
        include_str!("../../../../../web/engine/gpu-probe/present.js"),
    ),
    (
        "web/engine/gpu-probe/readback.js",
        include_str!("../../../../../web/engine/gpu-probe/readback.js"),
    ),
    (
        "web/engine/gpu-probe/reconfigure.js",
        include_str!("../../../../../web/engine/gpu-probe/reconfigure.js"),
    ),
    (
        "web/engine/gpu-probe/resources.js",
        include_str!("../../../../../web/engine/gpu-probe/resources.js"),
    ),
    (
        "web/engine/gpu-probe/stencil.js",
        include_str!("../../../../../web/engine/gpu-probe/stencil.js"),
    ),
    (
        "web/engine/gpu-probe/surface-caps.js",
        include_str!("../../../../../web/engine/gpu-probe/surface-caps.js"),
    ),
    (
        "web/engine/gpu-probe/texture-sample.js",
        include_str!("../../../../../web/engine/gpu-probe/texture-sample.js"),
    ),
    (
        "web/engine/gpu-probe/timestamp.js",
        include_str!("../../../../../web/engine/gpu-probe/timestamp.js"),
    ),
];

/// This file's own text (and its split modules once extracted), for the
/// names the mirror is checked to be complete over. Rust has no reflection,
/// so the list of what a module declares can only be read back out of the
/// module.
const PROBE_RS: &[crate::js_mirror::SourceFile] = &[
    (
        "crates/crcbl-webgpu/src/probe.rs",
        include_str!("../../probe.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/adapter.rs",
        include_str!("../adapter.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/bc_sample.rs",
        include_str!("../bc_sample.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/clamp.rs",
        include_str!("../clamp.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/copy_chain.rs",
        include_str!("../copy_chain.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/depth.rs",
        include_str!("../depth.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/device.rs",
        include_str!("../device.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/dispatch.rs",
        include_str!("../dispatch.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/dispatch_indirect.rs",
        include_str!("../dispatch_indirect.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/draw.rs",
        include_str!("../draw.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/fill.rs",
        include_str!("../fill.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/first_instance.rs",
        include_str!("../first_instance.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/indirect_draw.rs",
        include_str!("../indirect_draw.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/limits.rs",
        include_str!("../limits.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/msaa.rs",
        include_str!("../msaa.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/occlusion.rs",
        include_str!("../occlusion.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/parity.rs",
        include_str!("../parity.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/pass_span.rs",
        include_str!("../pass_span.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/pipelines.rs",
        include_str!("../pipelines.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/present.rs",
        include_str!("../present.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/readback.rs",
        include_str!("../readback.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/reconfigure.rs",
        include_str!("../reconfigure.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/resources.rs",
        include_str!("../resources.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/stencil.rs",
        include_str!("../stencil.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/surface_caps.rs",
        include_str!("../surface_caps.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/texture_sample.rs",
        include_str!("../texture_sample.rs"),
    ),
    (
        "crates/crcbl-webgpu/src/probe/timestamp.rs",
        include_str!("../timestamp.rs"),
    ),
];

/// [`crate::tag`]'s text, for the two tables in [`GPU_PROBE_JS`] whose codes
/// are wire codes declared there rather than state codes declared here.
const TAG_RS: &[crate::js_mirror::SourceFile] = &[(
    "crates/crcbl-webgpu/src/tag.rs",
    include_str!("../../tag.rs"),
)];

/// The `pub const … : u32` this file declares that are *not* state codes —
/// the sizes, patterns and masks the probes are built from, which no
/// `web/engine/gpu-probe.js` table names.
///
/// Written out so the partition is exhaustive: a constant this file declares
/// is either mirrored by a table there or listed here, and a new one is
/// neither until somebody says which it is.
const NOT_MIRRORED: &[&str] = &[
    "PROBE_READBACK_SIZE",
    "PROBE_DISPATCH_PATTERN",
    "PROBE_DISPATCH_SLOTS",
    "PROBE_DISPATCH_INDIRECT_TOTAL_SLOT",
    "PROBE_DISPATCH_INDIRECT_AXIS_SLOTS",
    "PROBE_DISPATCH_INDIRECT_SLOTS",
    "PROBE_DISPATCH_INDIRECT_MARK",
    "PROBE_INDIRECT_DRAW_TIGHT_STRIDE",
    "PROBE_INDIRECT_DRAW_STRIDE",
    "PROBE_INDIRECT_DRAW_DRAWS",
    "PROBE_COPY_CHAIN_PATTERN",
    "PROBE_COPY_CHAIN_SIZE",
    "PROBE_COPY_CHAIN_SLOTS",
    "PROBE_FILL_PATTERN",
    "PROBE_FILL_SLOTS",
    "PROBE_DEPTH_SIZE",
    "PROBE_STENCIL_CLEARED",
    "PROBE_STENCIL_MISS",
    "PROBE_STENCIL_READ_MASK",
    "PROBE_STENCIL_SIZE",
    "PROBE_MSAA_SAMPLES",
    "PROBE_MSAA_WIDTH",
    "PROBE_MSAA_HEIGHT",
    "PROBE_OCCLUSION_QUERIES",
    "PROBE_TIMESTAMP_QUERIES",
    "PROBE_CLAMP_SIZE",
    "PROBE_FIRST_INSTANCE_SIZE",
    "PROBE_FIRST_INSTANCE_DRAWS",
    "PROBE_TEXTURE_SAMPLE_SIZE",
    "PROBE_TEXTURE_SAMPLE_SOURCE_SIZE",
    "PROBE_TEXTURE_SAMPLE_CORNERS",
    "PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS",
    "PROBE_BC_SAMPLE_BLOCK_TEXELS",
    "PROBE_BC_SAMPLE_BLOCK_SIZE",
    "PROBE_BC_SAMPLE_SOURCE_SIZE",
    "PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS",
    "PROBE_PASS_SPAN_PASSES",
    "PROBE_PASS_SPAN_SUBMITS",
    "PROBE_PASS_SPAN_QUERIES",
    "PROBE_PASS_SPAN_SLOTS",
    "PROBE_PASS_SPAN_ITERATIONS",
    "PROBE_PASS_SPAN_MULTIPLIER",
    "PROBE_PASS_SPAN_INCREMENT",
];

/// Every state code this crate publishes, against the
/// `web/engine/gpu-probe.js` table that must mirror it.
///
/// The JS key is the Rust name with its prefix cut off, which is why the
/// prefix is written beside each table rather than taken to be its name:
/// `CAPS_FAILURE`'s codes are `SURFACE_CAPS_FAILURE_*`, the one table whose
/// two halves are not named alike.
fn mirror() -> Vec<crate::js_mirror::MirrorTable> {
    use crate::tag::{
        PRESENT_MODE_FIFO, PRESENT_MODE_FIFO_RELAXED, PRESENT_MODE_IMMEDIATE, PRESENT_MODE_MAILBOX,
        SURFACE_CAPS_FAILURE_BACKEND,
    };

    /// Each constant paired with its own name, written once: the compiler
    /// binds the identifier, so renaming or deleting one stops this
    /// compiling rather than quietly narrowing what is checked.
    macro_rules! codes {
        ($($konst:ident),+ $(,)?) => { vec![$((stringify!($konst), $konst)),+] };
    }

    /// The same for the two tables whose codes are `u8` wire codes.
    macro_rules! wire_codes {
        ($($konst:ident),+ $(,)?) => { vec![$((stringify!($konst), u32::from($konst))),+] };
    }

    vec![
        (
            "ADAPTER",
            "ADAPTER",
            codes![
                ADAPTER_UNASKED,
                ADAPTER_WAITING,
                ADAPTER_GRANTED,
                ADAPTER_REFUSED,
                ADAPTER_UNDECODABLE
            ],
        ),
        (
            "DEVICE",
            "DEVICE",
            codes![
                DEVICE_UNASKED,
                DEVICE_WAITING,
                DEVICE_OPENED,
                DEVICE_FAILED,
                DEVICE_UNDECODABLE
            ],
        ),
        (
            "SURFACE_CAPS",
            "SURFACE_CAPS",
            codes![
                SURFACE_CAPS_UNASKED,
                SURFACE_CAPS_WAITING,
                SURFACE_CAPS_ANSWERED,
                SURFACE_CAPS_REFUSED,
                SURFACE_CAPS_UNDECODABLE
            ],
        ),
        (
            "READBACK",
            "READBACK",
            codes![
                READBACK_UNASKED,
                READBACK_REQUESTED,
                READBACK_WAITING,
                READBACK_PENDING,
                READBACK_READY,
                READBACK_UNDECODABLE,
                READBACK_FAILED
            ],
        ),
        (
            "DRAW",
            "DRAW",
            codes![
                DRAW_UNASKED,
                DRAW_REQUESTED,
                DRAW_WAITING,
                DRAW_PENDING,
                DRAW_READY,
                DRAW_UNDECODABLE,
                DRAW_FAILED
            ],
        ),
        (
            "PRESENT",
            "PRESENT",
            codes![
                PRESENT_UNASKED,
                PRESENT_REQUESTED,
                PRESENT_WAITING,
                PRESENT_PENDING,
                PRESENT_READY,
                PRESENT_UNDECODABLE,
                PRESENT_FAILED
            ],
        ),
        (
            "RECONFIGURE",
            "RECONFIGURE",
            codes![
                RECONFIGURE_UNASKED,
                RECONFIGURE_REQUESTED,
                RECONFIGURE_WAITING,
                RECONFIGURE_PENDING,
                RECONFIGURE_READY,
                RECONFIGURE_UNDECODABLE,
                RECONFIGURE_FAILED
            ],
        ),
        (
            "INDIRECT_DRAW",
            "INDIRECT_DRAW",
            codes![
                INDIRECT_DRAW_UNASKED,
                INDIRECT_DRAW_REQUESTED,
                INDIRECT_DRAW_WAITING,
                INDIRECT_DRAW_PENDING,
                INDIRECT_DRAW_READY,
                INDIRECT_DRAW_UNDECODABLE,
                INDIRECT_DRAW_FAILED
            ],
        ),
        (
            "DEPTH",
            "DEPTH",
            codes![
                DEPTH_UNASKED,
                DEPTH_REQUESTED,
                DEPTH_WAITING,
                DEPTH_PENDING,
                DEPTH_READY,
                DEPTH_UNDECODABLE,
                DEPTH_FAILED
            ],
        ),
        (
            "STENCIL",
            "STENCIL",
            codes![
                STENCIL_UNASKED,
                STENCIL_REQUESTED,
                STENCIL_WAITING,
                STENCIL_PENDING,
                STENCIL_READY,
                STENCIL_UNDECODABLE,
                STENCIL_FAILED
            ],
        ),
        (
            "MSAA",
            "MSAA",
            codes![
                MSAA_UNASKED,
                MSAA_REQUESTED,
                MSAA_WAITING,
                MSAA_PENDING,
                MSAA_READY,
                MSAA_UNDECODABLE,
                MSAA_UNSUPPORTED,
                MSAA_FAILED
            ],
        ),
        (
            "OCCLUSION",
            "OCCLUSION",
            codes![
                OCCLUSION_UNASKED,
                OCCLUSION_REQUESTED,
                OCCLUSION_WAITING,
                OCCLUSION_PENDING,
                OCCLUSION_READY,
                OCCLUSION_UNDECODABLE,
                OCCLUSION_FAILED
            ],
        ),
        (
            "OCCLUSION_VALUES",
            "OCCLUSION_VALUES",
            codes![
                OCCLUSION_VALUES_UNASKED,
                OCCLUSION_VALUES_WAITING,
                OCCLUSION_VALUES_READY
            ],
        ),
        (
            "TIMESTAMP",
            "TIMESTAMP",
            codes![
                TIMESTAMP_UNASKED,
                TIMESTAMP_WAITING,
                TIMESTAMP_READY,
                TIMESTAMP_UNSUPPORTED
            ],
        ),
        (
            "CLAMP",
            "CLAMP",
            codes![
                CLAMP_UNASKED,
                CLAMP_REQUESTED,
                CLAMP_WAITING,
                CLAMP_PENDING,
                CLAMP_READY,
                CLAMP_UNDECODABLE,
                CLAMP_UNSUPPORTED,
                CLAMP_FAILED
            ],
        ),
        (
            "FIRST_INSTANCE",
            "FIRST_INSTANCE",
            codes![
                FIRST_INSTANCE_UNASKED,
                FIRST_INSTANCE_REQUESTED,
                FIRST_INSTANCE_WAITING,
                FIRST_INSTANCE_PENDING,
                FIRST_INSTANCE_READY,
                FIRST_INSTANCE_UNDECODABLE,
                FIRST_INSTANCE_UNSUPPORTED,
                FIRST_INSTANCE_FAILED
            ],
        ),
        (
            "TEXTURE_SAMPLE",
            "TEXTURE_SAMPLE",
            codes![
                TEXTURE_SAMPLE_UNASKED,
                TEXTURE_SAMPLE_REQUESTED,
                TEXTURE_SAMPLE_WAITING,
                TEXTURE_SAMPLE_PENDING,
                TEXTURE_SAMPLE_READY,
                TEXTURE_SAMPLE_UNDECODABLE,
                TEXTURE_SAMPLE_FAILED
            ],
        ),
        (
            "BC_SAMPLE",
            "BC_SAMPLE",
            codes![
                BC_SAMPLE_UNASKED,
                BC_SAMPLE_REQUESTED,
                BC_SAMPLE_WAITING,
                BC_SAMPLE_PENDING,
                BC_SAMPLE_READY,
                BC_SAMPLE_UNDECODABLE,
                BC_SAMPLE_UNSUPPORTED,
                BC_SAMPLE_FAILED
            ],
        ),
        (
            "PASS_SPAN",
            "PASS_SPAN",
            codes![
                PASS_SPAN_UNASKED,
                PASS_SPAN_WAITING,
                PASS_SPAN_READY,
                PASS_SPAN_UNSUPPORTED
            ],
        ),
        (
            "DISPATCH",
            "DISPATCH",
            codes![
                DISPATCH_UNASKED,
                DISPATCH_REQUESTED,
                DISPATCH_WAITING,
                DISPATCH_PENDING,
                DISPATCH_READY,
                DISPATCH_UNDECODABLE,
                DISPATCH_FAILED
            ],
        ),
        (
            "DISPATCH_INDIRECT",
            "DISPATCH_INDIRECT",
            codes![
                DISPATCH_INDIRECT_UNASKED,
                DISPATCH_INDIRECT_REQUESTED,
                DISPATCH_INDIRECT_WAITING,
                DISPATCH_INDIRECT_PENDING,
                DISPATCH_INDIRECT_READY,
                DISPATCH_INDIRECT_UNDECODABLE,
                DISPATCH_INDIRECT_FAILED
            ],
        ),
        (
            "COPY_CHAIN",
            "COPY_CHAIN",
            codes![
                COPY_CHAIN_UNASKED,
                COPY_CHAIN_REQUESTED,
                COPY_CHAIN_WAITING,
                COPY_CHAIN_PENDING,
                COPY_CHAIN_READY,
                COPY_CHAIN_UNDECODABLE,
                COPY_CHAIN_FAILED
            ],
        ),
        (
            "FILL",
            "FILL",
            codes![
                FILL_UNASKED,
                FILL_REQUESTED,
                FILL_WAITING,
                FILL_PENDING,
                FILL_READY,
                FILL_UNDECODABLE,
                FILL_FAILED
            ],
        ),
        (
            "CAPS_FAILURE",
            "SURFACE_CAPS_FAILURE",
            wire_codes![SURFACE_CAPS_FAILURE_BACKEND],
        ),
        (
            "PRESENT_MODE",
            "PRESENT_MODE",
            wire_codes![
                PRESENT_MODE_FIFO,
                PRESENT_MODE_FIFO_RELAXED,
                PRESENT_MODE_MAILBOX,
                PRESENT_MODE_IMMEDIATE
            ],
        ),
        (
            "PARITY",
            "PARITY",
            codes![
                PARITY_UNASKED,
                PARITY_NO_DEVICE,
                PARITY_MATCHED,
                PARITY_MISMATCHED
            ],
        ),
    ]
}

/// `web/engine/gpu-probe.js`'s tables and this crate's constants are two
/// hand-written halves of one format, and nothing else compares them.
///
/// A value that disagrees, a table the page's half has lost, and a name the
/// page's half believes in that no constant here publishes all fail by name.
/// The totals are pinned because a parse that narrowed would still agree
/// with itself, so an added or retired table has to move them deliberately.
#[test]
fn gpu_probe_js_mirrors_every_state_code_this_crate_publishes() {
    let (tables, codes) = crate::js_mirror::check_frozen("gpu-probe.js", GPU_PROBE_JS, &mirror());

    assert_eq!(
        tables, 26,
        "gpu-probe.js's table count moved; the mirror above has to move with it"
    );
    assert_eq!(
        codes, 158,
        "gpu-probe.js's code count moved; the mirror above has to move with it"
    );
}

/// The other direction: a state code added here and never named in
/// `web/engine/gpu-probe.js`, which is the browser reading a state it has no
/// name for.
///
/// Exhaustive rather than a spot check, because the partition is: every
/// `pub const … : u32` this file declares is either mirrored by a table
/// there or listed in [`NOT_MIRRORED`], and one that is neither fails by
/// name. [`NOT_MIRRORED`] is held the other way too — every name in it must
/// still be declared — which is also what proves the parse read anything at
/// all.
#[test]
fn every_state_code_this_crate_publishes_is_named_in_gpu_probe_js() {
    use std::collections::BTreeSet;

    let mirrored: BTreeSet<&str> = mirror()
        .iter()
        .flat_map(|(_, _, codes)| codes.iter().map(|(name, _)| *name))
        .collect();
    let declared = crate::js_mirror::pub_const_names(PROBE_RS, "u32");

    for &name in NOT_MIRRORED {
        assert!(
            declared.contains(&name),
            "`NOT_MIRRORED` names {name}, which probe.rs no longer declares"
        );
    }
    for &name in &declared {
        assert!(
            mirrored.contains(&name) || NOT_MIRRORED.contains(&name),
            "probe.rs declares {name}, which no gpu-probe.js table names: give it an entry \
             there and a line in this test's `mirror`, or — if it is a size or a pattern \
             rather than a state code — add it to `NOT_MIRRORED`"
        );
    }
    assert_eq!(
        declared
            .iter()
            .filter(|name| mirrored.contains(*name))
            .count(),
        153,
        "probe.rs's state-code count moved; the mirror above has to move with it"
    );

    for name in crate::js_mirror::pub_const_names(TAG_RS, "u8") {
        if name.starts_with("PRESENT_MODE_") || name.starts_with("SURFACE_CAPS_FAILURE_") {
            assert!(
                mirrored.contains(&name),
                "tag.rs declares {name}, which gpu-probe.js's mirror of that table does not \
                 name"
            );
        }
    }
}

/// The attribute that turns a `shim` function into an export, at that
/// module's own indentation.
///
/// [`exported_shims`] keys off it as well as off the signature, because
/// neither line means "export" alone: a `pub extern "C" fn` without it is a
/// function no page can reach, and the attribute without one is an export
/// this parse would have to guess the name of. The indentation is part of
/// both spellings so an item nested deeper cannot be read as one of them.
const SHIM_EXPORT_ATTR: &str = r#"    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]"#;

/// How a `shim` export's signature opens, at the same indentation and for
/// the same reason.
const SHIM_EXPORT_FN: &str = r#"    pub extern "C" fn "#;

/// The module doc heading the export table lives under, and the two lines
/// markdown spends on that table's head — the only lines in the section
/// that are not an export.
const EXPORTS_HEADING: &str = "//! # Exports";

const EXPORTS_HEADER_ROW: &str = "//! | Symbol | Signature (wasm) | Meaning |";

const EXPORTS_RULE_ROW: &str = "//! | --- | --- | --- |";

/// Every export the `shim` module writes out, read back out of this file's
/// own text in file order.
///
/// Rust has no reflection, so what a module exports can only be read back
/// out of the module — [`PROBE_RS`]'s reason applied to items rather than to
/// constants.
///
/// The pair is held from both sides so the parse cannot narrow quietly: an
/// attribute the line below does not complete, and a signature the line
/// above does not introduce, are each a panic naming the line rather than a
/// name silently dropped. **What this cannot see is an export a macro
/// expands into**, because neither line would be in this file's text to
/// read. There is none today — this file's only `macro_rules!` build the
/// state-code lists for the mirror above — but one written later would be
/// exported and undocumented with nothing here to say so.
fn exported_shims(files: &[crate::js_mirror::SourceFile]) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for &(file, raw) in files {
        let src = crate::js_mirror::lf(raw);
        let mut attribute: Option<usize> = None;
        for (index, line) in src.lines().enumerate() {
            let number = index + 1;
            if line == SHIM_EXPORT_ATTR {
                assert!(
                    attribute.is_none(),
                    "{file}:{number}: a second export attribute before any signature, so one \
                     of the two exports would go unnamed"
                );
                attribute = Some(number);
                continue;
            }
            let Some(rest) = line.strip_prefix(SHIM_EXPORT_FN) else {
                if let Some(attribute) = attribute {
                    panic!(
                        "{file}:{attribute}: an export attribute the line below does not \
                         complete, so this parse cannot name what it exports: {line}"
                    );
                }
                continue;
            };
            assert!(
                attribute.take().is_some(),
                "{file}:{number}: a `pub extern \"C\" fn` with no export attribute above it, \
                 so it is not exported on wasm32 at all: {line}"
            );
            let Some((name, _)) = rest.split_once('(') else {
                panic!(
                    "{file}:{number}: an export whose parameter list does not open on its own \
                     line, so this parse cannot name it: {line}"
                );
            };
            names.push(name);
        }
        assert!(
            attribute.is_none(),
            "{file} ends on an export attribute with no signature under it"
        );
    }
    names
}

/// Every export the module doc's `# Exports` table names, in table order.
///
/// A line of that section this cannot read is a panic rather than a skip —
/// [`crate::js_mirror`]'s rule and for its reason: a row whose shape changed
/// would otherwise leave the export it names looking undocumented while the
/// row sat right there. A row's label and its link target are held against
/// each other for the same reason, since a link pointing at a different
/// export sends the reader somewhere else with nothing to notice it.
fn documented_exports(files: &[crate::js_mirror::SourceFile]) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    let mut found_section = false;
    for &(file, raw) in files {
        let src = crate::js_mirror::lf(raw);
        let mut inside = false;
        for (index, line) in src.lines().enumerate() {
            let number = index + 1;
            if line == EXPORTS_HEADING {
                inside = true;
                found_section = true;
                continue;
            }
            if !inside || line == EXPORTS_HEADER_ROW || line == EXPORTS_RULE_ROW {
                continue;
            }
            if line.starts_with("//! # ") {
                break;
            }
            let Some(row) = line.strip_prefix("//! | ") else {
                continue;
            };
            let read = row
                .strip_suffix(" |")
                .and_then(|row| row.strip_prefix("[`"))
                .and_then(|row| row.split_once("`](shim::"))
                .and_then(|(label, rest)| {
                    rest.split_once(") | ").map(|(target, _)| (label, target))
                });
            let Some((label, target)) = read else {
                panic!(
                    "{file}:{number}: a row of the `# Exports` table this parse cannot read, \
                     so the export it names would read as undocumented: {line}"
                );
            };
            assert_eq!(
                label, target,
                "{file}:{number}: an `# Exports` row labelled for one export and linked to \
                 another"
            );
            names.push(label);
        }
    }
    assert!(
        found_section,
        "probe.rs's module doc has no `# Exports` heading, so this guard compares nothing"
    );
    names
}

/// The module doc's `# Exports` table and the `shim` module are two
/// hand-written lists of one set, and nothing else compares them. A shim
/// added without a row is an export a page can call and no reader can find;
/// a row left behind by a deleted shim points at a symbol that is not there
/// and takes `cargo doc` down with it. Both fail here by name, so one added
/// and one retired in the same change cannot cancel out.
///
/// Read through [`crate::js_mirror::lf`] for that function's reason:
/// `.gitattributes` says `* text=auto`, so a Windows checkout hands
/// `include_str!` CRLF, and [`documented_exports`] requires a row to end in
/// the cell separator — which a stray `\r` would sit after.
///
/// The export count is pinned first, so a parse that stopped matching fails
/// as a parse rather than passing as agreement, and so an export added or
/// retired moves it deliberately. The table's own length needs no second
/// pin: `shim` cannot declare one name twice and the rows are checked not
/// to, so two lists that agree in both directions are already the same
/// length, and a pin on it could not go red.
///
/// Order is deliberately not held: the table groups the adapter's numbers
/// with the adapter and the device's with the device, while `shim` declares
/// them in the order the slices arrived.
#[test]
fn the_exports_table_names_every_shim_the_module_writes_out_and_no_others() {
    use std::collections::BTreeSet;

    let shims = exported_shims(PROBE_RS);
    let rows = documented_exports(PROBE_RS);

    assert_eq!(
        shims.len(),
        181,
        "`shim`'s export count moved; the `# Exports` table has to move with it"
    );
    let documented: BTreeSet<&str> = rows.iter().copied().collect();
    let exported: BTreeSet<&str> = shims.iter().copied().collect();
    for name in &shims {
        assert!(
            documented.contains(name),
            "`shim` exports {name}, which the module doc's `# Exports` table has no row for: \
             add one beside its neighbours, saying what the call does and what its answer \
             means, failure returns included"
        );
    }
    for name in &rows {
        assert!(
            exported.contains(name),
            "the module doc's `# Exports` table has a row for {name}, which `shim` no longer \
             exports: drop the row, or restore the export the page is being told to call"
        );
        assert_eq!(
            rows.iter().filter(|other| *other == name).count(),
            1,
            "the module doc's `# Exports` table has more than one row for {name}"
        );
    }
}

/// Every `.js` file placed in the `gpu-probe` split directory must appear
/// in [`GPU_PROBE_JS`], so a new probe module cannot silently escape the
/// frozen-table mirror.
#[test]
fn gpu_probe_js_list_covers_every_file_under_gpu_probe_dir() {
    crate::js_mirror::assert_file_list_complete(
        "GPU_PROBE_JS",
        GPU_PROBE_JS,
        "web/engine/gpu-probe",
        "js",
        false,
    );
}

/// Every production `.rs` file placed in the `probe` split directory must
/// appear in [`PROBE_RS`], so a moved probe module cannot silently escape
/// the state-code or export drift tests.
#[test]
fn probe_rs_list_covers_every_file_under_probe_dir() {
    crate::js_mirror::assert_file_list_complete(
        "PROBE_RS",
        PROBE_RS,
        "crates/crcbl-webgpu/src/probe",
        "rs",
        true,
    );
}
