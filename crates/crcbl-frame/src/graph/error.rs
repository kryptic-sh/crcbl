//! Graph compilation errors and import-declaration conflict checks.

use core::fmt;

use crcbl_hal::{HalError, ResourceState};

use super::{ImportedBuffer, ImportedImage};

/// Why a graph could not be compiled.
#[derive(Debug, crcbl_error::Error)]
pub enum GraphError {
    /// One pass declared two different states for the same resource.
    #[error(
        "pass `{pass}` accesses `{resource}` as both {first:?} and {second:?}; a resource is in \
         one state per pass, so this needs two passes or one state"
    )]
    ConflictingAccess {
        /// Pass label.
        pass: String,
        /// Resource label.
        resource: String,
        /// The first state declared.
        first: ResourceState,
        /// The second, incompatible state.
        second: ResourceState,
    },
    /// A render pass attached nothing.
    #[error(
        "render pass `{pass}` has no attachments; a pass that renders nowhere is a declaration \
         mistake, not an optimisation"
    )]
    NoAttachments {
        /// Pass label.
        pass: String,
    },
    /// A render pass attached images of different sizes.
    #[error(
        "render pass `{pass}` attaches `{first}` at {first_extent:?} and `{second}` at \
         {second_extent:?}; every attachment must be the same size"
    )]
    AttachmentExtentMismatch {
        /// Pass label.
        pass: String,
        /// The first attachment's label.
        first: String,
        /// Its size.
        first_extent: (u32, u32),
        /// The disagreeing attachment's label.
        second: String,
        /// Its size.
        second_extent: (u32, u32),
    },
    /// A render pass attached two depth images.
    #[error("render pass `{pass}` attaches more than one depth image")]
    DuplicateDepthAttachment {
        /// Pass label.
        pass: String,
    },
    /// One pass declared the same resource twice over the same subrange.
    ///
    /// `.color(image, ..).color(image, ..)` used to be accepted and produced
    /// two colour attachments over one view — two shader outputs writing the
    /// same pixels, in an order nothing defines. A pass that genuinely touches
    /// two parts of one image declares two *different* subresource ranges.
    #[error(
        "pass `{pass}` declares `{resource}` twice over the same subrange; a resource is declared \
         once per pass, and two attachments over one view is not a second attachment"
    )]
    DuplicateDeclaration {
        /// Pass label.
        pass: String,
        /// Resource label.
        resource: String,
    },
    /// A pass named a mip level or array layer the image does not have.
    #[error(
        "pass `{pass}` uses `{resource}` at mip {base_mip}+{mip_count} / layer \
         {base_layer}+{layer_count}, but the image has {mip_levels} mip level(s) and \
         {layers} layer(s); a barrier on a subresource that does not exist covers nothing"
    )]
    SubresourceOutOfRange {
        /// Pass label.
        pass: String,
        /// Resource label.
        resource: String,
        /// First mip named.
        base_mip: u32,
        /// Mip levels named.
        mip_count: u32,
        /// First layer named.
        base_layer: u32,
        /// Layers named.
        layer_count: u32,
        /// Mip levels the image has.
        mip_levels: u32,
        /// Array layers the image has.
        layers: u32,
    },
    /// A pass that opens no render scope attached something.
    #[error("{kind} pass `{pass}` attaches `{resource}`; only a render pass has attachments")]
    AttachmentOutsideRenderPass {
        /// Which kind of pass declared it — [`PassKind::name`](crate::graph::PassKind::name).
        kind: &'static str,
        /// Pass label.
        pass: String,
        /// Resource label.
        resource: String,
    },
    /// A transient was declared and never used, so it has no lifetime and no
    /// reason to exist.
    #[error(
        "`{resource}` is a transient no pass reads or writes; either a pass forgot to declare it \
         or the resource should not have been created"
    )]
    UnusedTransient {
        /// Resource label.
        resource: String,
    },
    /// An [`InitialClaim::Tracked`](crate::graph::InitialClaim::Tracked) import declared a state the last graph did
    /// not leave the image in.
    ///
    /// The whole point of the claim: the owner said it tracks this image across
    /// frames, and the pool remembers what the previous graph's trailing
    /// barrier actually reached. When those disagree the first barrier of this
    /// frame names a source scope the GPU never visits — and if the declaration
    /// is [`ResourceState::Undefined`] it names no source scope at all, so the
    /// transition orders against nothing while the previous frame is still
    /// reading the same image.
    #[error(
        "`{resource}` is imported as {declared:?}, but the last graph left it in {left:?}; a \
         barrier out of a state the image is not in carries the wrong source scope — declare \
         what was left, or say `InitialClaim::Acquired` if a semaphore already orders this frame"
    )]
    ImportStateMismatch {
        /// Resource label.
        resource: String,
        /// What the import declared as [`ImportedImage::initial`].
        declared: ResourceState,
        /// What the last graph to execute against this pool left it in.
        left: ResourceState,
    },
    /// A buffer import declared a state the last graph did not leave it in.
    ///
    /// [`GraphError::ImportStateMismatch`] for a resource with no layout, and
    /// its own variant rather than the same one because the two answers a reader
    /// needs differ. An image has a way out — say [`InitialClaim::Acquired`](crate::graph::InitialClaim::Acquired) and
    /// mean it — and telling a buffer's importer to reach for a field
    /// [`ImportedBuffer`] does not have would send them looking for an escape
    /// that is not there and should not be. What is left when that clause goes
    /// is the whole of the advice: declare what the last frame left.
    #[error(
        "`{resource}` is imported as {declared:?}, but the last graph left it in {left:?}; a \
         barrier out of a state the buffer is not in carries the wrong source scope, and \
         `Undefined` carries none at all — declare what was left"
    )]
    BufferImportStateMismatch {
        /// Resource label.
        resource: String,
        /// What the import declared as [`ImportedBuffer::initial`].
        declared: ResourceState,
        /// What the last graph to execute against this pool left it in.
        left: ResourceState,
    },
    /// One image handle was imported twice with declarations that disagree.
    ///
    /// [`RenderGraph::import_image`](crate::graph::RenderGraph::import_image) hands the second importer the id the first
    /// one got, because one handle has to be one node with one state tracker
    /// for the graph to barrier between two passes that reach it through
    /// different ids. That leaves exactly one thing it cannot do quietly: two
    /// declarations that are not the same declaration. Keeping the first would
    /// be the graph ignoring the second — silently sampling through a view it
    /// was not handed, or barriering out of a state the other importer says the
    /// image is not in — so the frame is refused instead and the two importers
    /// have to agree.
    #[error(
        "`{resource}` is imported more than once with different declarations: `{field}` is \
         {first} in one and {second} in the other; one handle is one node with one state \
         tracker, so the graph cannot honour both — import it once and share the id"
    )]
    ImportDeclarationConflict {
        /// Resource label — the **first** import's, which is the one the node
        /// kept.
        resource: String,
        /// Which field of [`ImportedImage`] disagreed.
        field: ImportField,
        /// What the first import declared it as, [`Debug`](fmt::Debug)-printed.
        first: String,
        /// What the later import declared it as.
        second: String,
    },
    /// One buffer handle was imported twice with declarations that disagree.
    ///
    /// [`GraphError::ImportDeclarationConflict`] for a resource with no layout,
    /// and a variant of its own for the same reason
    /// [`GraphError::BufferImportStateMismatch`] is one: the message names the
    /// resource kind, and a caller matching on the error is usually looking at
    /// one kind of resource.
    #[error(
        "`{resource}` is imported more than once with different declarations: `{field}` is \
         {first} in one and {second} in the other; one handle is one node with one state \
         tracker, so the graph cannot honour both — import it once and share the id"
    )]
    BufferImportDeclarationConflict {
        /// Resource label — the **first** import's, which is the one the node
        /// kept.
        resource: String,
        /// Which field of [`ImportedBuffer`] disagreed.
        field: ImportField,
        /// What the first import declared it as, [`Debug`](fmt::Debug)-printed.
        first: String,
        /// What the later import declared it as.
        second: String,
    },
    /// The seam refused something at execution time.
    #[error(transparent)]
    Hal(#[from] HalError),
}

/// Which field of a repeated import declaration disagreed with the first one.
///
/// Carried by [`GraphError::ImportDeclarationConflict`] and
/// [`GraphError::BufferImportDeclarationConflict`] so a caller can tell the
/// kinds of disagreement apart without parsing a message: two subsystems
/// disagreeing about the state an image arrives in is a synchronisation bug in
/// one of them, and two disagreeing about which view they bind is usually one
/// of them importing the wrong thing entirely.
///
/// It spells [`ImportedImage`]'s fields, of which an [`ImportedBuffer`] has
/// only [`Initial`](Self::Initial) and [`FinalState`](Self::FinalState); the
/// handle itself is absent because it is what the two declarations are matched
/// on, so it cannot be what they differ in. [`Display`](fmt::Display) prints
/// the field's name as it is spelled in the struct, so a message points at
/// something a reader can go and look at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportField {
    /// [`ImportedImage::view`].
    View,
    /// [`ImportedImage::format`].
    Format,
    /// [`ImportedImage::extent`].
    Extent,
    /// [`ImportedImage::initial`] or [`ImportedBuffer::initial`].
    Initial,
    /// [`ImportedImage::claim`].
    Claim,
    /// [`ImportedImage::final_state`] or [`ImportedBuffer::final_state`].
    FinalState,
}

impl fmt::Display for ImportField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::View => "view",
            Self::Format => "format",
            Self::Extent => "extent",
            Self::Initial => "initial",
            Self::Claim => "claim",
            Self::FinalState => "final_state",
        })
    }
}

/// The first field two declarations of one imported image disagree about.
///
/// First rather than all of them, because that is how the rest of the graph
/// reports: one problem named, and the fixed declaration comes back past
/// `compile` anyway. Compares the values and formats only what it returns —
/// deciding "same declaration" off the printed text would make two handles that
/// happen to print alike into one.
pub(super) fn image_import_conflict(
    first: &ImportedImage,
    second: &ImportedImage,
) -> Option<(ImportField, String, String)> {
    // Binds nothing; it is here so that adding a field to `ImportedImage` stops
    // compiling until this function has decided about it. A field the
    // comparison forgets is a disagreement reported as agreement, which is the
    // one failure this whole check exists to prevent — and the six blocks below
    // look alike enough that a missing seventh would read as complete.
    let ImportedImage {
        image: _,
        view: _,
        format: _,
        extent: _,
        initial: _,
        claim: _,
        final_state: _,
    } = first;
    if first.view != second.view {
        return Some((
            ImportField::View,
            format!("{:?}", first.view),
            format!("{:?}", second.view),
        ));
    }
    if first.format != second.format {
        return Some((
            ImportField::Format,
            format!("{:?}", first.format),
            format!("{:?}", second.format),
        ));
    }
    if first.extent != second.extent {
        return Some((
            ImportField::Extent,
            format!("{:?}", first.extent),
            format!("{:?}", second.extent),
        ));
    }
    if first.initial != second.initial {
        return Some((
            ImportField::Initial,
            format!("{:?}", first.initial),
            format!("{:?}", second.initial),
        ));
    }
    if first.claim != second.claim {
        return Some((
            ImportField::Claim,
            format!("{:?}", first.claim),
            format!("{:?}", second.claim),
        ));
    }
    if first.final_state != second.final_state {
        return Some((
            ImportField::FinalState,
            format!("{:?}", first.final_state),
            format!("{:?}", second.final_state),
        ));
    }
    None
}

/// The first field two declarations of one imported buffer disagree about. See
/// [`image_import_conflict`]; a buffer declaration is the two state fields and
/// the handle they are about.
pub(super) fn buffer_import_conflict(
    first: &ImportedBuffer,
    second: &ImportedBuffer,
) -> Option<(ImportField, String, String)> {
    // See [`image_import_conflict`]: binds nothing, and stops compiling when
    // `ImportedBuffer` grows a field this comparison has not decided about.
    let ImportedBuffer {
        buffer: _,
        initial: _,
        final_state: _,
    } = first;
    if first.initial != second.initial {
        return Some((
            ImportField::Initial,
            format!("{:?}", first.initial),
            format!("{:?}", second.initial),
        ));
    }
    if first.final_state != second.final_state {
        return Some((
            ImportField::FinalState,
            format!("{:?}", first.final_state),
            format!("{:?}", second.final_state),
        ));
    }
    None
}
