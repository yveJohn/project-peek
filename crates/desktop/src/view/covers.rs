//! Local thumbnails are always 640 × 360 RGBA. Keep at most 48 decoded covers
//! (~42 MiB), cancel evicted pending loads and release the corresponding GPU images.
use gpui_kit::*;
use std::{collections::VecDeque, sync::Arc};

#[derive(Default)]
pub(super) struct Covers(VecDeque<(Resource, ImageCacheItem)>);

impl Covers {
    pub(super) fn new(cx: &mut App) -> Entity<Self> {
        let cache = cx.new(|_| Self::default());
        cx.observe_release(&cache, |cache, cx| {
            for (_, item) in cache.0.drain(..) {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        cache
    }
}
impl ImageCache for Covers {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let item = if let Some(i) = self.0.iter().position(|(source, _)| source == resource) {
            self.0.remove(i).unwrap()
        } else {
            if self.0.len() >= 48
                && let Some((_, entry)) = self.0.pop_front()
                && let Some(Ok(image)) = entry.get()
            {
                cx.drop_image(image, Some(window));
            }
            (resource.clone(), ImageCacheItem::new(resource, cx))
        };
        let image = item.1.use_image(window);
        self.0.push_back(item);
        image
    }
}
