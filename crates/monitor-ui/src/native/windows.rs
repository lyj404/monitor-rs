use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::mpsc::Sender;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetWindowPos,
    SystemParametersInfoW, WM_CANCELMODE,
};

use super::{DEFAULT_POSITION, Frame, MENU_ITEMS, NativeError, Overlay, TrayAction};

type Handle = *mut c_void;
const TRAY_MESSAGE: u32 = 0x8001;
const LAYERED: u32 = 0x0008_0000;
const TRANSPARENT: u32 = 0x20;
const TOOL_WINDOW: u32 = 0x80;
const NO_ACTIVATE: u32 = 0x0800_0000;
const TOPMOST: u32 = 8;
const EXTENDED_STYLE: i32 = -20;
const BASE_STYLE: u32 = LAYERED | TOOL_WINDOW | NO_ACTIVATE | TOPMOST;

thread_local! {
    static ACTIONS: RefCell<Option<Sender<TrayAction>>> = const { RefCell::new(None) };
}

pub struct WindowsOverlay {
    window: Handle,
    tray: NotifyIcon,
    owns_icon: bool,
    position: Option<(i32, i32)>,
    click_through: bool,
}

impl WindowsOverlay {
    pub fn new(
        position: Option<(i32, i32)>,
        actions: Sender<TrayAction>,
    ) -> Result<Self, NativeError> {
        let class = wide("MonitorRsOverlay");
        let title = wide("桌面资源监控");
        // This module owns the HWND and pumps messages on the creating thread.
        unsafe {
            let instance = GetModuleHandleW(null());
            let descriptor = WindowClass {
                style: 0,
                procedure: window_proc,
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: null_mut(),
                cursor: LoadCursorW(null_mut(), 32512 as *const u16),
                background: null_mut(),
                menu_name: null(),
                class_name: class.as_ptr(),
            };
            if RegisterClassW(&descriptor) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let (x, y) = position.unwrap_or(DEFAULT_POSITION);
            let window = CreateWindowExW(
                BASE_STYLE,
                class.as_ptr(),
                title.as_ptr(),
                0x8000_0000,
                x,
                y,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if window.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let mut tray: NotifyIcon = std::mem::zeroed();
            tray.size = std::mem::size_of::<NotifyIcon>() as u32;
            tray.window = window;
            tray.id = 1;
            tray.flags = 1 | 2 | 4;
            tray.message = TRAY_MESSAGE;
            tray.icon = create_tray_icon();
            let owns_icon = !tray.icon.is_null();
            if !owns_icon {
                tray.icon = LoadIconW(null_mut(), 32512 as *const u16);
            }
            tray.tip[..title.len()].copy_from_slice(&title);
            if Shell_NotifyIconW(0, &mut tray) == 0 {
                let error = io::Error::last_os_error();
                if owns_icon {
                    DestroyIcon(tray.icon);
                }
                DestroyWindow(window);
                return Err(io::Error::other(format!("无法注册 Windows 托盘图标：{error}")).into());
            }
            ACTIONS.with(|slot| slot.replace(Some(actions)));
            Ok(Self {
                window,
                tray,
                owns_icon,
                position,
                click_through: false,
            })
        }
    }
}

impl Overlay for WindowsOverlay {
    fn size_limit(&self) -> (u16, u16) {
        unsafe {
            (
                GetSystemMetrics(0).clamp(1, i32::from(u16::MAX)) as u16,
                GetSystemMetrics(1).clamp(1, i32::from(u16::MAX)) as u16,
            )
        }
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), NativeError> {
        unsafe {
            ShowWindow(self.window, if visible { 4 } else { 0 });
        }
        Ok(())
    }

    fn present(&mut self, frame: Frame<'_>, click_through: bool) -> Result<(), NativeError> {
        unsafe {
            if self.click_through != click_through {
                let style = BASE_STYLE | if click_through { TRANSPARENT } else { 0 };
                SetWindowLongW(self.window, EXTENDED_STYLE, style as i32);
                self.click_through = click_through;
            }
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let size = Point {
                x: i32::from(frame.width),
                y: i32::from(frame.height),
            };
            let info = BitmapInfo {
                size: std::mem::size_of::<BitmapInfo>() as u32,
                width: size.x,
                height: -size.y,
                planes: 1,
                bits: 32,
                compression: 0,
                image_size: 0,
                x_pixels_per_meter: 0,
                y_pixels_per_meter: 0,
                used: 0,
                important: 0,
            };
            let mut data = null_mut();
            let bitmap = CreateDIBSection(dc, &info, 0, &mut data, null_mut(), 0);
            if bitmap.is_null() || data.is_null() {
                let error = io::Error::last_os_error();
                DeleteDC(dc);
                return Err(error.into());
            }
            std::ptr::copy_nonoverlapping(frame.pixels.as_ptr(), data.cast(), frame.pixels.len());
            let old = SelectObject(dc, bitmap);
            let source = Point { x: 0, y: 0 };
            let blend = [0, 0, 255, 1];
            let updated = UpdateLayeredWindow(
                self.window,
                null_mut(),
                null(),
                &size,
                dc,
                &source,
                0,
                &blend,
                2,
            );
            let error = (updated == 0).then(io::Error::last_os_error);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            if let Some(error) = error {
                return Err(error.into());
            }
        }
        Ok(())
    }

    fn poll_position(&mut self) -> Result<Option<(i32, i32)>, NativeError> {
        unsafe {
            let mut message: Message = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, 1) != 0 {
                DispatchMessageW(&message);
            }
            let mut rect = [0; 4];
            if GetWindowRect(self.window, &mut rect) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let position = (rect[0], rect[1]);
            Ok((self.position.replace(position) != Some(position)).then_some(position))
        }
    }

    fn reset_position(&mut self) -> Result<(i32, i32), NativeError> {
        let mut area = RECT::default();
        let mut rect = [0; 4];
        unsafe {
            SendMessageW(self.window, WM_CANCELMODE, 0, 0);
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, std::ptr::from_mut(&mut area).cast(), 0)
                == 0
                || GetWindowRect(self.window, &mut rect) == 0
            {
                return Err(io::Error::last_os_error().into());
            }

            let width = rect[2] - rect[0];
            let height = rect[3] - rect[1];
            let x = (area.left + DEFAULT_POSITION.0).min((area.right - width).max(area.left));
            let y = (area.top + DEFAULT_POSITION.1).min((area.bottom - height).max(area.top));
            if SetWindowPos(
                self.window,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            self.position = Some((x, y));
            Ok((x, y))
        }
    }
}

impl Drop for WindowsOverlay {
    fn drop(&mut self) {
        ACTIONS.with(|slot| slot.replace(None));
        unsafe {
            Shell_NotifyIconW(2, &mut self.tray);
            if self.owns_icon {
                DestroyIcon(self.tray.icon);
            }
            DestroyWindow(self.window);
        }
    }
}

fn create_tray_icon() -> Handle {
    use crate::logo::{RGBA, SIZE};
    let side = SIZE as u32;
    // A 32-bit RT_ICON DIB contains a header, bottom-up BGRA pixels, and an AND mask.
    let mut resource = vec![40_u32, side, side * 2, (32 << 16) | 1, 0, 0, 0, 0, 0, 0];
    let mut mask = Vec::with_capacity(SIZE);
    for row in RGBA.chunks_exact(SIZE * 4).rev() {
        let mut mask_bytes = [0_u8; 4];
        for (x, pixel) in row.chunks_exact(4).enumerate() {
            resource.push(u32::from_le_bytes([pixel[2], pixel[1], pixel[0], pixel[3]]));
            if pixel[3] == 0 {
                mask_bytes[x / 8] |= 1 << (7 - x % 8);
            }
        }
        mask.push(u32::from_le_bytes(mask_bytes));
    }
    resource.extend(mask);
    // Vec<u32> gives the DWORD alignment required by Win32.
    unsafe {
        CreateIconFromResourceEx(
            resource.as_mut_ptr().cast(),
            (resource.len() * 4) as u32,
            1,
            0x0003_0000,
            side as i32,
            side as i32,
            0,
        )
    }
}

unsafe extern "system" fn window_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match message {
        TRAY_MESSAGE => {
            match lparam {
                0x0202 => send(TrayAction::ToggleOverlay),
                0x0205 => unsafe { show_tray_menu(window) },
                _ => {}
            }
            0
        }
        0x0084 => 2, // HTCAPTION lets Windows handle capture and dragging.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

unsafe fn show_tray_menu(window: Handle) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (index, (label, _)) in MENU_ITEMS.iter().enumerate() {
            AppendMenuW(menu, 0, index + 1, wide(label).as_ptr());
        }
        let mut cursor = Point { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        SetForegroundWindow(window);
        let command = TrackPopupMenu(menu, 0x102, cursor.x, cursor.y, 0, window, null());
        PostMessageW(window, 0, 0, 0);
        DestroyMenu(menu);
        if let Some(index) = (command as usize).checked_sub(1)
            && let Some((_, action)) = MENU_ITEMS.get(index)
        {
            send(*action);
        }
    }
}

fn send(action: TrayAction) {
    ACTIONS.with(|slot| {
        if let Some(actions) = slot.borrow().as_ref() {
            let _ = actions.send(action);
        }
    });
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct WindowClass {
    style: u32,
    procedure: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu_name: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct Message {
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: Point,
    private: u32,
}

#[repr(C)]
struct NotifyIcon {
    size: u32,
    window: Handle,
    id: u32,
    flags: u32,
    message: u32,
    icon: Handle,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u32; 4],
    balloon_icon: Handle,
}

#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_size: u32,
    x_pixels_per_meter: i32,
    y_pixels_per_meter: i32,
    used: u32,
    important: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn CreateWindowExW(
        ext: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: Handle,
    ) -> Handle;
    fn DestroyWindow(window: Handle) -> i32;
    fn DefWindowProcW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn ShowWindow(window: Handle, command: i32) -> i32;
    fn SetWindowLongW(window: Handle, index: i32, value: i32) -> i32;
    fn GetWindowRect(window: Handle, rect: *mut [i32; 4]) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn LoadIconW(instance: Handle, name: *const u16) -> Handle;
    fn CreateIconFromResourceEx(
        bits: *mut u8,
        len: u32,
        icon: i32,
        version: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Handle;
    fn DestroyIcon(icon: Handle) -> i32;
    fn PeekMessageW(message: *mut Message, window: Handle, min: u32, max: u32, remove: u32) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn UpdateLayeredWindow(
        window: Handle,
        dst: Handle,
        point: *const Point,
        size: *const Point,
        src: Handle,
        source: *const Point,
        key: u32,
        blend: *const [u8; 4],
        flags: u32,
    ) -> i32;
    fn CreatePopupMenu() -> Handle;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, text: *const u16) -> i32;
    fn DestroyMenu(menu: Handle) -> i32;
    fn SetForegroundWindow(window: Handle) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        window: Handle,
        rect: *const [i32; 4],
    ) -> u32;
    fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn DeleteDC(dc: Handle) -> i32;
    fn DeleteObject(object: Handle) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut Handle,
        section: Handle,
        offset: u32,
    ) -> Handle;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *mut NotifyIcon) -> i32;
}
