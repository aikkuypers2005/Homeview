//! A geometry cache that redraws only when its inputs change.
//!
//! The view tree is rebuilt on every frame, and without this every icon and gauge would be
//! re-tessellated 60 times a second. Each canvas program keeps a `Cached<K>` in its widget state
//! and passes a key describing everything the drawing depends on.

use std::cell::RefCell;

use iced::widget::canvas::{Cache, Frame, Geometry};
use iced::{Renderer, Size};

pub struct Cached<K> {
    cache: Cache,
    key: RefCell<Option<K>>,
}

impl<K> Default for Cached<K> {
    fn default() -> Self {
        Self {
            cache: Cache::new(),
            key: RefCell::new(None),
        }
    }
}

impl<K> Cached<K> {
    /// Returns the cached geometry, redrawing first if `same` reports the stored key no longer
    /// matches or the canvas has been resized. Lets callers with heap-owned keys (such as a
    /// `Vec<f32>`) compare by reference without allocating on cache hits.
    pub fn draw_by(
        &self,
        renderer: &Renderer,
        size: Size,
        same: impl FnOnce(&K) -> bool,
        make_key: impl FnOnce() -> K,
        draw: impl FnOnce(&mut Frame),
    ) -> Geometry {
        {
            let mut current = self.key.borrow_mut();
            if !current.as_ref().is_some_and(same) {
                self.cache.clear();
                *current = Some(make_key());
            }
        }
        self.cache.draw(renderer, size, draw)
    }
}

impl<K: PartialEq> Cached<K> {
    /// Returns the cached geometry, redrawing first if `key` differs from the last call or the
    /// canvas has been resized.
    pub fn draw(
        &self,
        renderer: &Renderer,
        size: Size,
        key: K,
        draw: impl FnOnce(&mut Frame),
    ) -> Geometry {
        {
            let mut current = self.key.borrow_mut();
            if current.as_ref() != Some(&key) {
                self.cache.clear();
                *current = Some(key);
            }
        }
        self.cache.draw(renderer, size, draw)
    }
}
