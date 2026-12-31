use std::borrow::Cow;
use std::sync::Arc;

use anyhow::Result;
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Hsla, LineLayout, MissingGlyphSink, Pixels,
    PlatformTextSystem, RenderGlyphParams, Size, TextRenderingMode,
};
use gpui_renderer_wgpu::CosmicTextSystem;

pub struct Letters {
    inner: CosmicTextSystem,
    system: &'static str,
}

impl Letters {
    pub fn new(system: &'static str) -> Self {
        Self { inner: CosmicTextSystem::new_without_system_fonts(system), system }
    }
}

impl PlatformTextSystem for Letters {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.inner.add_fonts(fonts)
    }

    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.inner.set_missing_glyph_sink(sink);
    }

    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        self.inner.font_id(font).or_else(|_| self.inner.font_id(&Font { family: self.system.into(), ..font.clone() }))
    }

    fn prewarm_fonts(&self, fonts: &[FontId]) {
        self.inner.prewarm_fonts(fonts);
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        self.inner.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        self.inner.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        self.inner.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, letter: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(font, letter)
    }

    fn glyph_raster_bounds(&self, glyph: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.inner.glyph_raster_bounds(glyph)
    }

    fn rasterize_glyph(
        &self,
        glyph: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.inner.rasterize_glyph(glyph, bounds)
    }

    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.inner.layout_line(text, size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(font, size)
    }

    fn glyph_dilation_for_color(&self, colour: Hsla) -> u8 {
        self.inner.glyph_dilation_for_color(colour)
    }
}
