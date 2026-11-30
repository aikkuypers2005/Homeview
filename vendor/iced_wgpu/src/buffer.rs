use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::ops::RangeBounds;

// Homeview: 256 KB StagingBelt chunks hold full-screen cached canvas batches (e.g. Weather's
// 246 KB) in a single staging chunk and a single copy per GPU buffer instead of splitting at 100 KB.
pub const MAX_WRITE_SIZE: usize = 256 * 1024;

#[allow(unsafe_code)]
const MAX_WRITE_SIZE_U64: NonZeroU64 =
    unsafe { NonZeroU64::new_unchecked(MAX_WRITE_SIZE as u64) };

#[derive(Debug)]
pub struct Buffer<T> {
    label: &'static str,
    size: u64,
    usage: wgpu::BufferUsages,
    pub(crate) raw: wgpu::Buffer,
    offsets: Vec<wgpu::BufferAddress>,
    type_: PhantomData<T>,
}

impl<T: bytemuck::Pod> Buffer<T> {
    pub fn new(
        device: &wgpu::Device,
        label: &'static str,
        amount: usize,
        usage: wgpu::BufferUsages,
    ) -> Self {
        let size = next_copy_size::<T>(amount);

        let raw = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        });

        Self {
            label,
            size,
            usage,
            raw,
            offsets: Vec::new(),
            type_: PhantomData,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, new_count: usize) -> bool {
        let new_size = (std::mem::size_of::<T>() * new_count) as u64;

        if self.size < new_size {
            self.offsets.clear();

            self.raw = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: new_size,
                usage: self.usage,
                mapped_at_creation: false,
            });

            self.size = new_size;

            true
        } else {
            false
        }
    }

    /// Homeview: grows the GPU buffer only when its current byte size cannot hold `needed`
    /// elements, sizing any reallocation to `next_copy_size(alloc_count.max(needed))` so
    /// exact-fit recycled slabs never trigger spurious `create_buffer` calls.
    pub fn ensure_capacity(
        &mut self,
        device: &wgpu::Device,
        needed: usize,
        alloc_count: usize,
    ) -> bool {
        let needed_bytes = (std::mem::size_of::<T>() * needed) as u64;

        if self.size < needed_bytes {
            let new_size = next_copy_size::<T>(alloc_count.max(needed));
            self.offsets.clear();

            self.raw = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: new_size,
                usage: self.usage,
                mapped_at_creation: false,
            });

            self.size = new_size;

            true
        } else {
            false
        }
    }

    /// Homeview: uploads `contents` at `offset` without modifying `self.offsets`, used for
    /// packed uniform batches and transform-only updates in shared slabs.
    pub fn write_raw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        offset: usize,
        contents: &[T],
    ) -> usize {
        let bytes: &[u8] = bytemuck::cast_slice(contents);
        if bytes.is_empty() {
            return 0;
        }
        let mut bytes_written = 0;

        // Split write into multiple chunks if necessary
        while bytes_written + MAX_WRITE_SIZE < bytes.len() {
            crate::bench::upload(); // Homeview: counted for `--bench`.
            belt.write_buffer(
                encoder,
                &self.raw,
                (offset + bytes_written) as u64,
                MAX_WRITE_SIZE_U64,
                device,
            )
            .copy_from_slice(
                &bytes[bytes_written..bytes_written + MAX_WRITE_SIZE],
            );

            bytes_written += MAX_WRITE_SIZE;
        }

        // There will always be some bytes left, since the previous
        // loop guarantees `bytes_written < bytes.len()`
        let bytes_left = ((bytes.len() - bytes_written) as u64)
            .try_into()
            .expect("non-empty write");

        // Write them
        crate::bench::upload(); // Homeview: counted for `--bench`.
        belt.write_buffer(
            encoder,
            &self.raw,
            (offset + bytes_written) as u64,
            bytes_left,
            device,
        )
        .copy_from_slice(&bytes[bytes_written..]);

        bytes.len()
    }

    /// Returns the size of the written bytes.
    pub fn write(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        offset: usize,
        contents: &[T],
    ) -> usize {
        let written = self.write_raw(device, encoder, belt, offset, contents);

        self.offsets.push(offset as u64);

        written
    }

    /// Homeview: uploads multiple slices contiguously starting at `base_offset`, recording
    /// each slice's byte offset in `self.offsets` while issuing only `ceil(total_bytes /
    /// MAX_WRITE_SIZE)` StagingBelt writes (1 `vkCmdCopyBuffer` for batches <= 256 KB).
    pub fn write_slices(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
        base_offset: usize,
        slices: &[&[T]],
    ) -> usize {
        let mut total_bytes = 0usize;
        for slice in slices {
            self.offsets.push((base_offset + total_bytes) as u64);
            total_bytes += std::mem::size_of_val(*slice);
        }

        if total_bytes == 0 {
            return 0;
        }

        write_byte_chunks(
            slices.iter().map(|slice| bytemuck::cast_slice::<T, u8>(slice)),
            total_bytes,
            MAX_WRITE_SIZE,
            |chunk_offset, chunk_len, fill| {
                let size =
                    NonZeroU64::new(chunk_len as u64).expect("non-empty chunk");
                crate::bench::upload(); // Homeview: counted for `--bench`.
                let mut view = belt.write_buffer(
                    encoder,
                    &self.raw,
                    (base_offset + chunk_offset) as u64,
                    size,
                    device,
                );
                fill(&mut view);
            },
        );

        total_bytes
    }

    pub fn slice(
        &self,
        bounds: impl RangeBounds<wgpu::BufferAddress>,
    ) -> wgpu::BufferSlice<'_> {
        self.raw.slice(bounds)
    }

    /// Returns the slice calculated from the offset stored at the given index.
    pub fn slice_from_index(&self, index: usize) -> wgpu::BufferSlice<'_> {
        self.raw.slice(self.offset_at(index)..)
    }

    /// Clears any temporary data (i.e. offsets) from the buffer.
    pub fn clear(&mut self) {
        self.offsets.clear();
    }

    /// Homeview: returns the allocated GPU byte capacity of this buffer, used to match
    /// recycled mesh layers by capacity without resizing.
    pub(crate) fn byte_size(&self) -> u64 {
        self.size
    }

    /// Returns the offset at `index`, if it exists.
    fn offset_at(&self, index: usize) -> &wgpu::BufferAddress {
        self.offsets.get(index).expect("No offset at index.")
    }
}

fn next_copy_size<T>(amount: usize) -> u64 {
    let align_mask = wgpu::COPY_BUFFER_ALIGNMENT - 1;

    (((std::mem::size_of::<T>() * amount).next_power_of_two() as u64
        + align_mask)
        & !align_mask)
        .max(wgpu::COPY_BUFFER_ALIGNMENT)
}

/// Homeview: streams multiple byte slices into contiguous chunks of at most `max_chunk` bytes
/// without allocating an intermediate staging Vec.
fn write_byte_chunks<'a>(
    slices: impl Iterator<Item = &'a [u8]>,
    total_bytes: usize,
    max_chunk: usize,
    mut emit: impl FnMut(usize, usize, &mut dyn FnMut(&mut [u8])),
) {
    debug_assert!(max_chunk > 0);
    if total_bytes == 0 {
        return;
    }

    let mut iter = slices.filter(|s| !s.is_empty());
    let Some(mut cur) = iter.next() else {
        return;
    };
    let mut cur_pos = 0usize;
    let mut chunk_offset = 0usize;

    while chunk_offset < total_bytes {
        let chunk_len = (total_bytes - chunk_offset).min(max_chunk);
        emit(chunk_offset, chunk_len, &mut |dst: &mut [u8]| {
            debug_assert_eq!(dst.len(), chunk_len);
            let mut dst_pos = 0usize;
            while dst_pos < chunk_len {
                let avail = cur.len() - cur_pos;
                let take = avail.min(chunk_len - dst_pos);
                dst[dst_pos..dst_pos + take]
                    .copy_from_slice(&cur[cur_pos..cur_pos + take]);
                dst_pos += take;
                cur_pos += take;
                if cur_pos == cur.len() {
                    cur_pos = 0;
                    if let Some(next) = iter.next() {
                        cur = next;
                    } else {
                        debug_assert_eq!(dst_pos, chunk_len);
                        break;
                    }
                }
            }
        });
        chunk_offset += chunk_len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_chunks(slices: &[&[u8]], max_chunk: usize) -> Vec<(usize, Vec<u8>)> {
        let total_bytes: usize = slices.iter().map(|s| s.len()).sum();
        let mut out = Vec::new();
        write_byte_chunks(
            slices.iter().copied(),
            total_bytes,
            max_chunk,
            |offset, len, fill| {
                let mut buf = vec![0u8; len];
                fill(&mut buf);
                out.push((offset, buf));
            },
        );
        out
    }

    #[test]
    fn write_byte_chunks_packs_many_small_slices_into_one_chunk() {
        let slices: &[&[u8]] = &[&[1, 2, 3, 4], &[], &[5, 6, 7, 8], &[9, 10, 11, 12]];
        let chunks = collect_chunks(slices, 64);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].0, 0);
        assert_eq!(chunks[0].1, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn write_byte_chunks_splits_slices_across_chunk_boundaries() {
        let slices: &[&[u8]] = &[
            &[1, 2, 3, 4],
            &[],
            &[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            &[17, 18, 19, 20],
        ];
        let chunks = collect_chunks(slices, 8);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0], (0, vec![1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(chunks[1], (8, vec![9, 10, 11, 12, 13, 14, 15, 16]));
        assert_eq!(chunks[2], (16, vec![17, 18, 19, 20]));
    }

    #[test]
    fn write_byte_chunks_handles_empty_input_without_emitting_writes() {
        assert!(collect_chunks(&[], 64).is_empty());
        assert!(collect_chunks(&[&[], &[]], 64).is_empty());
    }

    #[test]
    fn max_write_size_holds_weather_batch_and_is_copy_aligned() {
        assert_eq!(MAX_WRITE_SIZE, 256 * 1024);
        assert_eq!(MAX_WRITE_SIZE as u64 % wgpu::COPY_BUFFER_ALIGNMENT, 0);
        assert_eq!(MAX_WRITE_SIZE as u64 % wgpu::MAP_ALIGNMENT, 0);
    }
}
