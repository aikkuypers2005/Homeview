use crate::core::image;
use crate::core::Size;
use crate::graphics;
use crate::graphics::image::image_rs;
use crate::image::atlas::{self, Atlas};

use rustc_hash::FxHashMap;

/// Homeview: retain recently used raster images across screen switches up to this pixel
/// budget (~10 MB RGBA8, fitting inside one 2048x2048 = 4.19 Mpx atlas layer without forcing
/// a second 16 MB layer allocation) and entry cap. Off-screen covers and album art stay warm
/// in the atlas instead of being purged whenever another screen loads a new image.
const MAX_RETAINED_PIXELS: u64 = 2_500_000;
const MAX_RETAINED_ENTRIES: usize = 64;

/// Entry in cache corresponding to an image handle
#[derive(Debug)]
pub enum Memory {
    /// Image data on host
    Host(image_rs::ImageBuffer<image_rs::Rgba<u8>, image::Bytes>),
    /// Storage entry
    Device(atlas::Entry),
    /// Image not found
    NotFound,
    /// Invalid image data
    Invalid,
}

impl Memory {
    /// Width and height of image
    pub fn dimensions(&self) -> Size<u32> {
        match self {
            Memory::Host(image) => {
                let (width, height) = image.dimensions();

                Size::new(width, height)
            }
            Memory::Device(entry) => entry.size(),
            Memory::NotFound => Size::new(1, 1),
            Memory::Invalid => Size::new(1, 1),
        }
    }
}

#[derive(Debug)]
struct Cached {
    memory: Memory,
    last_used: u64,
    device_pixels: u64,
}

/// Caches image raster data
#[derive(Debug, Default)]
pub struct Cache {
    map: FxHashMap<image::Id, Cached>,
    frame: u64,
    device_pixels: u64,
    should_trim: bool,
}

impl Cache {
    /// Load image
    pub fn load(&mut self, handle: &image::Handle) -> &mut Memory {
        if self.contains(handle) {
            return self.get(handle).unwrap();
        }

        let memory = match graphics::image::load(handle) {
            Ok(image) => Memory::Host(image),
            Err(image_rs::error::ImageError::IoError(_)) => Memory::NotFound,
            Err(_) => Memory::Invalid,
        };

        self.should_trim = true;

        self.insert(handle, memory);
        self.get(handle).unwrap()
    }

    /// Load image and upload raster data
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        handle: &image::Handle,
        atlas: &mut Atlas,
    ) -> Option<&atlas::Entry> {
        let id = handle.id();
        let _ = self.load(handle);

        let host_pixels = match self.map.get(&id).map(|c| &c.memory) {
            Some(Memory::Host(image)) => {
                let (width, height) = image.dimensions();
                Some(u64::from(width) * u64::from(height))
            }
            _ => None,
        };

        if let Some(pixels) = host_pixels {
            // Homeview: evict oldest off-screen entries before allocating in the atlas so
            // staying within `MAX_RETAINED_PIXELS` keeps Layer 0 from spilling to Layer 1.
            if self.device_pixels + pixels > MAX_RETAINED_PIXELS
                || self.map.len() > MAX_RETAINED_ENTRIES
            {
                self.evict_lru_with(
                    MAX_RETAINED_PIXELS.saturating_sub(pixels),
                    MAX_RETAINED_ENTRIES,
                    |memory| {
                        if let Memory::Device(entry) = memory {
                            atlas.remove(entry);
                        }
                    },
                );
            }

            let cached = self.map.get_mut(&id)?;
            if let Memory::Host(image) = &cached.memory {
                let (width, height) = image.dimensions();
                let entry =
                    atlas.upload(device, encoder, width, height, image)?;
                cached.memory = Memory::Device(entry);
                cached.device_pixels = pixels;
                self.device_pixels += pixels;
            }
        }

        match self.map.get(&id).map(|c| &c.memory) {
            Some(Memory::Device(allocation)) => Some(allocation),
            _ => None,
        }
    }

    /// Trim cache misses from cache
    pub fn trim(&mut self, atlas: &mut Atlas) {
        self.trim_with(|memory| {
            if let Memory::Device(entry) = memory {
                atlas.remove(entry);
            }
        });
    }

    fn trim_with(&mut self, mut on_evict: impl FnMut(&Memory)) {
        if self.should_trim {
            let current = self.frame;

            // Drop any non-atlas entries (un-uploaded Host buffers, NotFound, Invalid) from
            // earlier frames so host memory never lingers.
            self.map.retain(|_, cached| {
                cached.last_used == current
                    || matches!(cached.memory, Memory::Device(_))
            });

            self.evict_lru_with(
                MAX_RETAINED_PIXELS,
                MAX_RETAINED_ENTRIES,
                &mut on_evict,
            );

            // Re-check next frame if any Host entry is still waiting to be uploaded or dropped.
            self.should_trim = self
                .map
                .values()
                .any(|cached| !matches!(cached.memory, Memory::Device(_)));
        }

        self.frame = self.frame.wrapping_add(1);
    }

    fn evict_lru_with(
        &mut self,
        pixel_budget: u64,
        entry_budget: usize,
        mut on_evict: impl FnMut(&Memory),
    ) {
        while self.device_pixels > pixel_budget || self.map.len() > entry_budget
        {
            let Some(&victim) = self
                .map
                .iter()
                .filter(|(_, cached)| cached.last_used != self.frame)
                .min_by_key(|(_, cached)| cached.last_used)
                .map(|(id, _)| id)
            else {
                break;
            };

            if let Some(removed) = self.map.remove(&victim) {
                self.device_pixels =
                    self.device_pixels.saturating_sub(removed.device_pixels);
                on_evict(&removed.memory);
            }
        }
    }

    fn get(&mut self, handle: &image::Handle) -> Option<&mut Memory> {
        let cached = self.map.get_mut(&handle.id())?;
        cached.last_used = self.frame;
        Some(&mut cached.memory)
    }

    fn insert(&mut self, handle: &image::Handle, memory: Memory) {
        let _ = self.map.insert(
            handle.id(),
            Cached {
                memory,
                last_used: self.frame,
                device_pixels: 0,
            },
        );
    }

    fn contains(&self, handle: &image::Handle) -> bool {
        self.map.contains_key(&handle.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba_handle(w: u32, h: u32, tag: u8) -> image::Handle {
        let mut bytes = vec![tag; (w * h * 4) as usize];
        if !bytes.is_empty() {
            bytes[0] = tag;
        }
        image::Handle::from_rgba(w, h, bytes)
    }

    fn insert_fake_device(
        cache: &mut Cache,
        handle: &image::Handle,
        pixels: u64,
    ) {
        let _ = cache.map.insert(
            handle.id(),
            Cached {
                memory: Memory::NotFound,
                last_used: cache.frame,
                device_pixels: pixels,
            },
        );
        cache.device_pixels += pixels;
        cache.should_trim = true;
    }

    #[test]
    fn off_screen_images_stay_cached_across_new_loads_within_budget() {
        let mut cache = Cache::default();
        let cover_a = rgba_handle(160, 160, 1);
        let cover_b = rgba_handle(160, 160, 2);
        let cam = rgba_handle(640, 360, 3);

        // Frame 0: Spotify covers uploaded (simulating Device entries via device_pixels).
        let _ = cache.map.insert(
            cover_a.id(),
            Cached {
                memory: Memory::Invalid,
                last_used: 0,
                device_pixels: 160 * 160,
            },
        );
        cache.device_pixels += 160 * 160;
        let _ = cache.map.insert(
            cover_b.id(),
            Cached {
                memory: Memory::Invalid,
                last_used: 0,
                device_pixels: 160 * 160,
            },
        );
        cache.device_pixels += 160 * 160;
        cache.frame = 1;

        // Frame 1: a new camera image loads; covers are NOT drawn on this frame.
        // Using evict_lru_with directly (without dropping non-Device stand-ins):
        insert_fake_device(&mut cache, &cam, 640 * 360);
        let mut evicted = 0usize;
        cache.evict_lru_with(
            MAX_RETAINED_PIXELS,
            MAX_RETAINED_ENTRIES,
            |_| evicted += 1,
        );
        assert_eq!(evicted, 0);
        assert!(cache.contains(&cover_a));
        assert!(cache.contains(&cover_b));
        assert!(cache.contains(&cam));
    }

    #[test]
    fn exceeding_budget_evicts_oldest_off_screen_entries_and_protects_current_frame()
    {
        let mut cache = Cache::default();
        let old = rgba_handle(100, 100, 1);
        let mid = rgba_handle(100, 100, 2);
        let cur = rgba_handle(100, 100, 3);

        cache.frame = 1;
        insert_fake_device(&mut cache, &old, 1_500_000);
        cache.frame = 2;
        insert_fake_device(&mut cache, &mid, 1_200_000);
        cache.frame = 3;
        insert_fake_device(&mut cache, &cur, 1_000_000);

        let mut evicted = 0usize;
        cache.evict_lru_with(
            MAX_RETAINED_PIXELS,
            MAX_RETAINED_ENTRIES,
            |_| evicted += 1,
        );

        // `old` (frame 1) must be evicted first; `mid` + `cur` = 2.2M <= 2.5M stay resident.
        assert_eq!(evicted, 1);
        assert!(!cache.contains(&old));
        assert!(cache.contains(&mid));
        assert!(cache.contains(&cur));
        assert_eq!(cache.device_pixels, 2_200_000);

        // Even if budget is 0, current-frame entries are never evicted.
        cache.evict_lru_with(0, 0, |_| evicted += 1);
        assert!(!cache.contains(&mid));
        assert!(cache.contains(&cur));
        assert_eq!(cache.device_pixels, 1_000_000);
    }

    #[test]
    fn unused_host_buffers_are_dropped_on_the_next_frame() {
        let mut cache = Cache::default();
        let host_only = rgba_handle(16, 16, 7);

        let _ = cache.load(&host_only);
        assert!(cache.contains(&host_only));

        // End of frame 0: still kept for frame 0, schedules re-check for frame 1.
        cache.trim_with(|_| {});
        assert!(cache.contains(&host_only));
        assert!(cache.should_trim);

        // End of frame 1 (not touched on frame 1): host buffer is dropped cleanly.
        cache.trim_with(|_| {});
        assert!(!cache.contains(&host_only));
        assert!(!cache.should_trim);
    }
}
