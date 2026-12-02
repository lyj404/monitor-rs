#[cfg(target_os = "linux")]
pub mod tray;
#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "linux")]
pub mod x11;

#[derive(Clone, Copy)]
pub enum TrayAction {
    ToggleOverlay,
    OpenSettings,
    Quit,
}

pub type NativeError = Box<dyn std::error::Error + Send + Sync>;

pub struct Frame<'a> {
    pub width: u16,
    pub height: u16,
    /// Premultiplied ARGB, stored as native-endian u32 pixels.
    pub pixels: &'a [u32],
}

pub trait Overlay {
    fn size_limit(&self) -> (u16, u16);
    fn set_visible(&mut self, visible: bool) -> Result<(), NativeError>;
    fn present(&mut self, frame: Frame<'_>, click_through: bool) -> Result<(), NativeError>;
    fn poll_position(&mut self) -> Result<Option<(i32, i32)>, NativeError>;
}

pub fn compose_overlay(
    source: &[u32],
    width: usize,
    background_opacity: u8,
    content_opacity: u8,
) -> Vec<u32> {
    let background = u32::from(background_opacity.min(100)) * 255 / 100;
    let height = source.len() / width;
    let radius = 14.min(width / 2).min(height / 2);
    source
        .iter()
        .enumerate()
        .map(|(index, pixel)| {
            // The brightest component of a saturated color gives its coverage on black.
            let rgb = [(*pixel >> 16) & 255, (*pixel >> 8) & 255, *pixel & 255]
                .map(|channel| channel * u32::from(content_opacity.min(100)) / 100);
            let foreground = rgb[0].max(rgb[1]).max(rgb[2]);
            let x = index % width;
            let y = index / width;
            let dx = radius.saturating_sub(x.min(width - 1 - x));
            let dy = radius.saturating_sub(y.min(height - 1 - y));
            let background = if dx > 0 && dy > 0 {
                let distance = ((dx * dx + dy * dy) as f64).sqrt();
                (f64::from(background) * (radius as f64 + 0.5 - distance).clamp(0.0, 1.0)) as u32
            } else {
                background
            };
            let remaining_background = background * (255 - foreground) / 255;
            let channel =
                |index: usize, component: u32| rgb[index] + component * remaining_background / 255;
            ((foreground + remaining_background) << 24)
                | (channel(0, 16) << 16)
                | (channel(1, 24) << 8)
                | channel(2, 32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::compose_overlay;

    #[test]
    fn background_and_glyph_opacity_are_independent() {
        let pixels = [0xff00_0000, 0xffff_ffff];
        assert_eq!(compose_overlay(&pixels, 2, 0, 100), [0, 0xffff_ffff]);
        assert_eq!(compose_overlay(&pixels, 2, 100, 0), [0xff10_1820; 2]);
        assert_eq!(compose_overlay(&pixels, 2, 0, 50), [0, 0x7f7f_7f7f]);
        assert_eq!(compose_overlay(&[0xff70_eaff], 1, 0, 100), [0xff70_eaff]);
    }
}
