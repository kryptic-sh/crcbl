//! Decoder for the reply stream: [`ByteReader`] field readers,
//! [`ReplyReader`], and [`decode_replies`].

use crcbl_hal::{AdapterId, AdapterInfo, BackendKind, DeviceCaps, Limits, SurfaceCaps};

use super::Reply;
use crate::bytes::{ByteReader, DecodeError};
use crate::tag;

impl ByteReader<'_> {
    /// The counterpart of [`ByteWriter::put_limits`](crate::bytes::ByteWriter::put_limits).
    fn read_limits(&mut self) -> Result<Limits, DecodeError> {
        Ok(Limits {
            max_image_2d: self.read_u32()?,
            max_image_3d: self.read_u32()?,
            max_image_array_layers: self.read_u32()?,
            max_storage_buffer_range: self.read_u64()?,
            max_uniform_buffer_range: self.read_u64()?,
            max_bind_groups: self.read_u32()?,
            max_bindless_descriptors: self.read_u32()?,
            max_push_constant_size: self.read_u32()?,
            max_color_attachments: self.read_u32()?,
            max_sample_count: self.read_u32()?,
            max_draw_indirect_count: self.read_u32()?,
            max_compute_workgroup_size: [self.read_u32()?, self.read_u32()?, self.read_u32()?],
            max_compute_invocations_per_workgroup: self.read_u32()?,
            max_compute_workgroups_per_dimension: self.read_u32()?,
            min_uniform_buffer_offset_alignment: self.read_u64()?,
            min_storage_buffer_offset_alignment: self.read_u64()?,
            optimal_buffer_copy_offset_alignment: self.read_u64()?,
            max_sampler_anisotropy: self.read_f32()?,
        })
    }

    /// The counterpart of [`ByteWriter::put_device_caps`](crate::bytes::ByteWriter::put_device_caps).
    ///
    /// A bit no [`Features`](crcbl_hal::Features) flag claims is [`DecodeError::InvalidEnum`], never
    /// a truncation: `from_bits_truncate` would accept a word from a newer build
    /// and silently report a lesser device.
    fn read_device_caps(&mut self) -> Result<DeviceCaps, DecodeError> {
        Ok(DeviceCaps {
            features: self.read_features("DeviceCaps::features")?,
            limits: self.read_limits()?,
        })
    }

    /// The counterpart of [`ByteWriter::put_adapter_info`](crate::bytes::ByteWriter::put_adapter_info).
    ///
    /// [`AdapterInfo::backend`] is not read because it is not written: it names
    /// the crate that decoded, which is this one.
    fn read_adapter_info(&mut self) -> Result<(AdapterInfo, DeviceCaps), DecodeError> {
        let id = AdapterId(self.read_u32()?);
        let name = self.read_string("Adapter::name")?;
        let vendor_id = self.read_u32()?;
        let device_id = self.read_u32()?;
        let device_type_code = self.read_u8()?;
        let device_type =
            tag::device_type_from_code(device_type_code).ok_or(DecodeError::InvalidEnum {
                field: "Adapter::device_type",
                code: device_type_code.into(),
            })?;
        let driver = self.read_string("Adapter::driver")?;
        let info = AdapterInfo {
            id,
            name,
            vendor_id,
            device_id,
            device_type,
            driver,
            backend: BackendKind::WebGpu,
            // Not on the wire: a browser exposes no adapter LUID.
            luid: None,
        };
        Ok((info, self.read_device_caps()?))
    }

    /// The counterpart of [`ByteWriter::put_enum_list`](crate::bytes::ByteWriter::put_enum_list), bounded by
    /// [`read_count`](Self::read_count) — the cap the whole format uses for
    /// element counts, not a second one invented for these three lists.
    ///
    /// A code `from_code` does not claim is [`DecodeError::InvalidEnum`] naming
    /// the list, never the nearest variant: see
    /// [`tag::format_from_code`] for what a plausible neighbour would cost.
    fn read_enum_list<T>(
        &mut self,
        field: &'static str,
        from_code: fn(u8) -> Option<T>,
    ) -> Result<Vec<T>, DecodeError> {
        let count = self.read_count(field)?;
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            let code = self.read_u8()?;
            items.push(from_code(code).ok_or(DecodeError::InvalidEnum {
                field,
                code: code.into(),
            })?);
        }
        Ok(items)
    }

    /// The counterpart of [`ByteWriter::put_surface_caps`](crate::bytes::ByteWriter::put_surface_caps).
    fn read_surface_caps(&mut self) -> Result<SurfaceCaps, DecodeError> {
        let formats = self.read_enum_list("SurfaceCaps::formats", tag::format_from_code)?;
        let present_modes =
            self.read_enum_list("SurfaceCaps::present_modes", tag::present_mode_from_code)?;
        let composite_alpha = self.read_enum_list(
            "SurfaceCaps::composite_alpha",
            tag::composite_alpha_from_code,
        )?;
        let min_image_count = self.read_u32()?;
        let max_image_count = self.read_u32()?;
        // Spelled out rather than `Some((self.read_u32()?, self.read_u32()?))`:
        // the two halves are read in source order either way, but relying on
        // that to get width-before-height right reads as a coincidence — the
        // same reason `Draw`'s two ranges are spelled out in `crate::reader`.
        let current_extent = if self.read_present("SurfaceCaps::current_extent")? {
            let width = self.read_u32()?;
            let height = self.read_u32()?;
            Some((width, height))
        } else {
            None
        };
        Ok(SurfaceCaps {
            formats,
            present_modes,
            composite_alpha,
            min_image_count,
            max_image_count,
            current_extent,
        })
    }
}

// ── ReplyReader ───────────────────────────────────────────────────────────────

/// Decodes a reply buffer — in production, one `web/engine/gpu-reply.js` wrote.
///
/// Replies come out one at a time, each with the sequence it answers, so a
/// caller can match them against what it is waiting for as it goes rather than
/// after the fact.
#[derive(Debug)]
pub struct ReplyReader<'a> {
    reader: ByteReader<'a>,
    /// Set once a decode fails. Nothing is resumable after that: the cursor is
    /// somewhere inside a reply body and the next byte is not a tag.
    failed: bool,
}

impl<'a> ReplyReader<'a> {
    /// Opens a reply buffer, checking its magic and version.
    ///
    /// # Errors
    ///
    /// [`DecodeError::BadMagic`] — which is also what a *command* buffer handed
    /// to this reader produces — or [`DecodeError::UnsupportedVersion`], or
    /// [`DecodeError::TooShort`] if there is not a whole header.
    pub fn new(replies: &'a [u8]) -> Result<Self, DecodeError> {
        let mut reader = ByteReader::new(replies);
        reader.read_format_header(tag::REPLY_MAGIC, tag::REPLY_VERSION)?;
        Ok(Self {
            reader,
            failed: false,
        })
    }

    /// The next reply and the sequence it answers, or `None` at the end.
    ///
    /// Returns `None` forever after an error, for [`StreamReader`]'s reason: the
    /// cursor is then somewhere inside a body, so the next byte is not a tag and
    /// resuming would invent replies out of a payload.
    ///
    /// [`StreamReader`]: crate::StreamReader
    ///
    /// # Errors
    ///
    /// Any [`DecodeError`] the reply body produces.
    pub fn next_reply(&mut self) -> Option<Result<(u64, Reply), DecodeError>> {
        if self.failed || self.reader.is_empty() {
            return None;
        }
        match self.decode_reply() {
            Ok(pair) => Some(Ok(pair)),
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }

    fn decode_reply(&mut self) -> Result<(u64, Reply), DecodeError> {
        let r = &mut self.reader;
        let opcode = r.read_u8()?;
        let sequence = r.read_u64()?;
        let reply = match opcode {
            tag::ADAPTER_REPLY_TAG => {
                let (info, caps) = r.read_adapter_info()?;
                Reply::Adapter { info, caps }
            }
            tag::NO_ADAPTER_REPLY_TAG => Reply::NoAdapter {
                reason: r.read_string("NoAdapter::reason")?,
            },
            tag::DEVICE_REPLY_TAG => Reply::Device {
                caps: r.read_device_caps()?,
            },
            tag::DEVICE_FAILED_REPLY_TAG => {
                let reason = r.read_string("DeviceFailed::reason")?;
                let unsupported = r.read_features("DeviceFailed::unsupported")?;
                Reply::DeviceFailed {
                    reason,
                    unsupported,
                }
            }
            tag::SURFACE_CAPS_REPLY_TAG => Reply::SurfaceCaps {
                caps: r.read_surface_caps()?,
            },
            tag::SURFACE_CAPS_FAILED_REPLY_TAG => {
                let reason = r.read_string("SurfaceCapsFailed::reason")?;
                let code = r.read_u8()?;
                let cause =
                    tag::surface_caps_failure_from_code(code).ok_or(DecodeError::InvalidEnum {
                        field: "SurfaceCapsFailed::cause",
                        code: code.into(),
                    })?;
                Reply::SurfaceCapsFailed { reason, cause }
            }
            tag::DEVICE_ERRORS_REPLY_TAG => {
                // Both caps are enforced here, not only the format-wide ones the
                // primitives carry: `read_count` bounds the list at
                // `MAX_ELEMENT_COUNT` and `read_string` bounds each message at
                // `MAX_FIELD_BYTES`, and a buffer of that size is three orders
                // of magnitude past anything either writer produces. Refusing at
                // the reply's own numbers is what makes them the contract rather
                // than a convention the writers happen to keep.
                let count = r.read_count("DeviceErrors::messages")?;
                if count > tag::MAX_DEVICE_ERRORS {
                    return Err(DecodeError::InvalidLength {
                        field: "DeviceErrors::messages",
                        len: count as u32,
                    });
                }
                let mut messages = Vec::with_capacity(count);
                for _ in 0..count {
                    let message = r.read_string("DeviceErrors::messages")?;
                    if message.len() > tag::MAX_DEVICE_ERROR_BYTES {
                        return Err(DecodeError::InvalidLength {
                            field: "DeviceErrors::messages",
                            len: message.len() as u32,
                        });
                    }
                    messages.push(message);
                }
                Reply::DeviceErrors { messages }
            }
            tag::READBACK_PENDING_REPLY_TAG => Reply::ReadbackPending {
                readback: r.read_handle("ReadbackPending::readback")?,
            },
            tag::READBACK_READY_REPLY_TAG => {
                let readback = r.read_handle("ReadbackReady::readback")?;
                let data = r.read_field("ReadbackReady::data")?.to_vec();
                Reply::ReadbackReady { readback, data }
            }
            tag::READBACK_FAILED_REPLY_TAG => {
                let readback = r.read_handle("ReadbackFailed::readback")?;
                // The reply's own cap, enforced here rather than left to
                // `read_string`'s format-wide `MAX_FIELD_BYTES` — the reason
                // [`Reply::DeviceErrors`]'s messages are checked against it
                // below: refusing at the number both writers cut to is what
                // makes it the contract instead of a convention they happen to
                // keep.
                let reason = r.read_string("ReadbackFailed::reason")?;
                if reason.len() > tag::MAX_DEVICE_ERROR_BYTES {
                    return Err(DecodeError::InvalidLength {
                        field: "ReadbackFailed::reason",
                        len: reason.len() as u32,
                    });
                }
                Reply::ReadbackFailed { readback, reason }
            }
            tag::QUERY_RESULTS_REPLY_TAG => {
                let set = r.read_handle("QueryResults::set")?;
                let first_query = r.read_u32()?;
                let count = r.read_count("QueryResults::values")?;
                let mut values = Vec::with_capacity(count);
                for _ in 0..count {
                    values.push(r.read_u64()?);
                }
                Reply::QueryResults {
                    set,
                    first_query,
                    values,
                }
            }
            unknown => return Err(DecodeError::UnknownTag { tag: unknown }),
        };
        Ok((sequence, reply))
    }
}

/// Every reply in a buffer, in order, each with the sequence it answers.
///
/// The convenience half of [`ReplyReader`], for a test or a dump that wants the
/// whole buffer at once. **It does not check that anything was waiting** on
/// those sequences; that is
/// [`StreamChannel::drain_replies`](crate::web::StreamChannel::drain_replies),
/// which is where the waiting set lives.
///
/// # Errors
///
/// The first [`DecodeError`] the buffer produces; nothing after it is decoded.
pub fn decode_replies(replies: &[u8]) -> Result<Vec<(u64, Reply)>, DecodeError> {
    let mut reader = ReplyReader::new(replies)?;
    let mut decoded = Vec::new();
    while let Some(next) = reader.next_reply() {
        decoded.push(next?);
    }
    Ok(decoded)
}
