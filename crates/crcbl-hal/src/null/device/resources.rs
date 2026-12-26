//! Buffer, image, view and sampler creation on the null device.

use super::*;

impl NullDevice {
    pub(super) fn create_buffer_impl(
        &self,
        desc: &BufferDesc<'_>,
    ) -> Result<BufferHandle, HalError> {
        self.injected_create_failure()?;
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "buffer size must be non-zero".to_string(),
            ));
        }
        let bytes = if desc.memory.is_mappable() {
            vec![
                0u8;
                usize::try_from(desc.size).map_err(|_| {
                    HalError::InvalidDescriptor("mappable buffer larger than usize".to_string())
                })?
            ]
        } else {
            Vec::new()
        };
        Ok(self.insert(
            ObjectKind::Buffer,
            desc.label,
            Detail::Buffer {
                size: desc.size,
                memory: desc.memory,
                bytes,
            },
        ))
    }

    pub(super) fn create_image_impl(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        self.injected_create_failure()?;
        // Every rule this used to spell out inline is now `ImageDesc::check`,
        // on the seam, so a backend that wants them does not copy them. The
        // messages are the ones that were here; this backend is the reference
        // the others are compared against, so they had to stay exact.
        desc.check(&self.caps.limits)?;
        // `depth_or_layers` is the *depth* of a 3D image and the array-layer
        // count of every other type, so a volume has one array layer however
        // deep it is. Filing the raw field would make every 3D image look
        // `depth` layers deep to `ImageViewDesc::check`, which is the one
        // reading of this field that turns the rule into nonsense.
        let layers = if desc.image_type == ImageType::D3 {
            1
        } else {
            desc.extent.depth_or_layers
        };
        Ok(self.insert(
            ObjectKind::Image,
            desc.label,
            Detail::Image {
                format: desc.format,
                mip_levels: desc.mip_levels,
                layers,
            },
        ))
    }

    pub(super) fn create_image_view_impl(
        &self,
        desc: &ImageViewDesc<'_>,
    ) -> Result<ImageViewHandle, HalError> {
        self.injected_create_failure()?;
        self.check(ObjectKind::Image, desc.image.to_bits(), "image")?;
        // The seam's subresource rule, which this backend could not state
        // before: `create_image` filed `Detail::None`, so neither count was
        // anywhere to be read and a view of mips the image never had was
        // served here while `crcbl-mtl` and `crcbl-dx12` refused it.
        let (image_format, mip_levels, layers) = {
            let state = self.recorder.lock();
            let Some(object) = state.get(ObjectKind::Image, desc.image.to_bits()) else {
                return Err(HalError::invalid_handle("image", desc.image));
            };
            let Detail::Image {
                format,
                mip_levels,
                layers,
            } = &object.detail
            else {
                unreachable!("an image handle always carries image detail");
            };
            (*format, *mip_levels, *layers)
        };
        desc.check(image_format, mip_levels, layers)?;
        Ok(self.insert(ObjectKind::ImageView, desc.label, Detail::None))
    }

    pub(super) fn create_sampler_impl(
        &self,
        desc: &SamplerDesc<'_>,
    ) -> Result<SamplerHandle, HalError> {
        self.injected_create_failure()?;
        // The ceiling is the rule this backend already had, now stated once on
        // the seam with the message that was here. The floor is the one it did
        // not: `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` all refused an
        // anisotropy below the value that disables it while this backend — the
        // reference the others are compared against — served it.
        desc.check_anisotropy_floor()?;
        desc.check_anisotropy_ceiling(&self.caps.limits)?;
        Ok(self.insert(ObjectKind::Sampler, desc.label, Detail::None))
    }
}
