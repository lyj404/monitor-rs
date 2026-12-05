#[cfg(target_os = "linux")]
pub mod tray;
#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "linux")]
pub mod x11;

pub const DEFAULT_POSITION: (i32, i32) = (32, 64);

#[derive(Clone, Copy)]
pub enum TrayAction {
    ToggleOverlay,
    OpenSettings,
    ResetPosition,
    Quit,
}

const MENU_ITEMS: [(&str, TrayAction); 4] = [
    ("显示／隐藏悬浮窗", TrayAction::ToggleOverlay),
    ("打开设置", TrayAction::OpenSettings),
    ("重置悬浮窗位置", TrayAction::ResetPosition),
    ("退出", TrayAction::Quit),
];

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
    fn reset_position(&mut self) -> Result<(i32, i32), NativeError>;
}
