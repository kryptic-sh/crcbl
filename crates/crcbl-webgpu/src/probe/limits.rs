//! Limit-table flattening shared by the adapter and device probe exports.

/// How many scalars [`granted_limits`] flattens
/// [`Limits`](crcbl_hal::Limits) into.
///
/// Not the field count: `max_compute_workgroup_size` is three of them. The
/// array literal in that function has to be exactly this long, so a row
/// added without moving this is a compile error rather than a scalar no
/// reader can reach.
pub(super) const LIMIT_COUNT: usize = 20;

/// One [`Limits`](crcbl_hal::Limits) flattened to one scalar per index, in
/// the order the [module docs](crate::probe#exports) name.
///
/// **The granted adapter's and the opened device's alike**: the flattening
/// belongs to the struct, not to the reply that carried it, so a second copy
/// for the device would be a second index order to keep in step with this
/// one — and the day they drifted the browser gate would read one table
/// through the other's order and say nothing.
///
/// **Destructured with no `..` rest pattern on purpose.** A field added to
/// `Limits` fails to compile here rather than going quietly unread by the
/// browser gate that reads this table back — which is the whole point of
/// having an indexed reader instead of one export per limit.
pub(super) fn granted_limits(limits: crcbl_hal::Limits) -> [u64; LIMIT_COUNT] {
    let crcbl_hal::Limits {
        max_image_2d,
        max_image_3d,
        max_image_array_layers,
        max_storage_buffer_range,
        max_uniform_buffer_range,
        max_bind_groups,
        max_bindless_descriptors,
        max_push_constant_size,
        max_color_attachments,
        max_sample_count,
        max_draw_indirect_count,
        max_compute_workgroup_size,
        max_compute_invocations_per_workgroup,
        max_compute_workgroups_per_dimension,
        min_uniform_buffer_offset_alignment,
        min_storage_buffer_offset_alignment,
        optimal_buffer_copy_offset_alignment,
        max_sampler_anisotropy,
    } = limits;
    [
        u64::from(max_image_2d),
        u64::from(max_image_3d),
        u64::from(max_image_array_layers),
        max_storage_buffer_range,
        max_uniform_buffer_range,
        u64::from(max_bind_groups),
        u64::from(max_bindless_descriptors),
        u64::from(max_push_constant_size),
        u64::from(max_color_attachments),
        u64::from(max_sample_count),
        u64::from(max_draw_indirect_count),
        // Three consecutive indices, X then Y then Z.
        u64::from(max_compute_workgroup_size[0]),
        u64::from(max_compute_workgroup_size[1]),
        u64::from(max_compute_workgroup_size[2]),
        u64::from(max_compute_invocations_per_workgroup),
        u64::from(max_compute_workgroups_per_dimension),
        min_uniform_buffer_offset_alignment,
        min_storage_buffer_offset_alignment,
        optimal_buffer_copy_offset_alignment,
        // THE ONE ROW THAT IS NOT A NUMBER'S OWN VALUE. This field is an
        // `f32`, and this ABI carries integers, so it travels as
        // [`f32::to_bits`] and the reader turns the pattern back into a
        // float. Rounding it to an integer here would make `1.5` and `1.0`
        // the same answer, which is a limit the gate could not tell apart.
        u64::from(max_sampler_anisotropy.to_bits()),
    ]
}
