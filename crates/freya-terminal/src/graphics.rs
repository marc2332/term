use freya_engine::prelude::{
    AlphaType, Canvas, ClipOp, ColorType, Data, FilterMode, Image, ImageInfo, MipmapMode, Paint,
    SamplingOptions, SkRect, raster_from_data,
};
use rio_graphics::{ColorType as PixelFormat, GraphicData, atlas_image_key, kitty_image_key};
use rio_vt::ansi::graphics::{
    Graphics, KittyOverlayGeometry, OverlayViewport, UpdateQueues, atlas_overlay_geometry,
    kitty_overlay_geometry,
};
use rustc_hash::FxHashMap;

#[derive(Default)]
pub(crate) struct TerminalImages {
    images: FxHashMap<u64, Image>,
}

impl TerminalImages {
    pub(crate) fn apply(&mut self, updates: &UpdateQueues) {
        for key in &updates.remove_queue {
            self.images.remove(key);
        }
        for graphic in &updates.pending {
            self.insert(atlas_image_key(graphic.id.0), graphic);
        }
        for (id, graphic) in &updates.pending_images {
            self.insert(kitty_image_key(*id), graphic);
        }
    }

    fn insert(&mut self, key: u64, graphic: &GraphicData) {
        if let Some(image) = Self::raster(graphic) {
            self.images.insert(key, image);
        } else {
            self.images.remove(&key);
        }
    }

    fn raster(graphic: &GraphicData) -> Option<Image> {
        let width = i32::try_from(graphic.width).ok()?;
        let height = i32::try_from(graphic.height).ok()?;
        let pixel_count = graphic.width.checked_mul(graphic.height)?;
        let data = match graphic.color_type {
            PixelFormat::Rgb if graphic.pixels.len() == pixel_count.checked_mul(3)? => {
                let mut rgba = Vec::with_capacity(pixel_count.checked_mul(4)?);
                for pixel in graphic.pixels.chunks_exact(3) {
                    rgba.extend_from_slice(pixel);
                    rgba.push(255);
                }
                Data::new_copy(&rgba)
            }
            PixelFormat::Rgba if graphic.pixels.len() == pixel_count.checked_mul(4)? => {
                Data::new_copy(&graphic.pixels)
            }
            _ => return None,
        };
        let info = ImageInfo::new(
            (width, height),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        );
        raster_from_data(&info, data, graphic.width.checked_mul(4)?)
    }

    pub(crate) fn visible<'a>(
        &'a self,
        graphics: &Graphics,
        columns: usize,
        viewport: &OverlayViewport,
    ) -> Vec<PlacedImage<'a>> {
        let mut images = Vec::new();
        for placement in graphics.atlas_placements.iter() {
            if let Some(image) = self.images.get(&placement.image_key)
                && let Some(geometry) = atlas_overlay_geometry(placement, viewport)
            {
                images.push(PlacedImage {
                    image,
                    geometry,
                    order: (-1, 0, 0),
                });
            }
        }
        for placement in graphics.kitty_placements.values() {
            if let Some(image) = self.images.get(&kitty_image_key(placement.image_id))
                && let Some(mut geometry) = kitty_overlay_geometry(
                    placement,
                    image.width() as usize,
                    image.height() as usize,
                    viewport,
                )
            {
                // Full-grid frames use integer PTY pixels, but pointer hit testing uses fractional cells.
                if geometry.x == viewport.origin_x
                    && geometry.y == viewport.origin_y
                    && geometry.width == columns as f32 * graphics.cell_width
                    && geometry.height == viewport.screen_lines as f32 * graphics.cell_height
                {
                    geometry.width = columns as f32 * viewport.cell_width;
                    geometry.height = viewport.screen_lines as f32 * viewport.cell_height;
                }

                images.push(PlacedImage {
                    image,
                    geometry,
                    order: (
                        placement.z_index,
                        placement.image_id,
                        placement.placement_id,
                    ),
                });
            }
        }
        images.sort_by_key(|image| image.order);
        images
    }
}

pub(crate) struct PlacedImage<'a> {
    image: &'a Image,
    geometry: KittyOverlayGeometry,
    order: (i32, u32, u32),
}

impl PlacedImage<'_> {
    pub(crate) fn z_index(&self) -> i32 {
        self.order.0
    }

    pub(crate) fn draw_layer(images: &[Self], canvas: &Canvas, clip: SkRect) {
        if images.is_empty() {
            return;
        }
        canvas.save();
        canvas.clip_rect(clip, ClipOp::Intersect, false);
        let paint = Paint::default();
        for image in images {
            image.draw(canvas, &paint);
        }
        canvas.restore();
    }

    fn draw(&self, canvas: &Canvas, paint: &Paint) {
        let geometry = self.geometry;
        let [left, top, right, bottom] = geometry.source_rect;
        let width = geometry.width / (right - left);
        let height = geometry.height / (bottom - top);
        let x = geometry.x - left * width;
        let y = geometry.y - top * height;

        canvas.save();
        canvas.clip_rect(
            SkRect::from_xywh(geometry.x, geometry.y, geometry.width, geometry.height),
            ClipOp::Intersect,
            false,
        );
        canvas.draw_image_rect_with_sampling_options(
            self.image,
            None,
            SkRect::from_xywh(x, y, width, height),
            SamplingOptions::new(FilterMode::Linear, MipmapMode::None),
            paint,
        );
        canvas.restore();
    }
}
