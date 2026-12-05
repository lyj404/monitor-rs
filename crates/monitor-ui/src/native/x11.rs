use std::borrow::Cow;
use std::io;

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::render::ConnectionExt as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ClipOrdering, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _,
    CreateGCAux, CreateWindowAux, EventMask, ImageFormat, ImageOrder, Pixmap, StackMode, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;

use super::{DEFAULT_POSITION, Frame, NativeError, Overlay};

pub struct X11Overlay {
    connection: RustConnection,
    root: Window,
    window: Window,
    colormap: u32,
    gc: u32,
    pixmap: Option<Pixmap>,
    screen: (u16, u16),
    position: (i32, i32),
    size: (u16, u16),
    drag: Option<Drag>,
    position_changed: bool,
    click_through: bool,
    visible: bool,
}

struct Drag {
    start_pointer: (i32, i32),
    start_position: (i32, i32),
}

impl X11Overlay {
    pub fn new(position: Option<(i32, i32)>) -> Result<Self, NativeError> {
        let (connection, screen_index) = RustConnection::connect(None)?;
        let screen = &connection.setup().roots[screen_index];
        let root = screen.root;
        let bounds = (screen.width_in_pixels, screen.height_in_pixels);
        let formats = connection.render_query_pict_formats()?.reply()?;
        let formats_on_screen = &formats.screens[screen_index];
        let visual = formats_on_screen
            .depths
            .iter()
            .filter(|depth| depth.depth == 32)
            .flat_map(|depth| &depth.visuals)
            .find(|visual| {
                formats.formats.iter().any(|format| {
                    format.id == visual.format
                        && format.direct.alpha_mask == 255
                        && format.direct.alpha_shift == 24
                        && format.direct.red_shift == 16
                        && format.direct.green_shift == 8
                        && format.direct.blue_shift == 0
                })
            })
            .ok_or_else(|| io::Error::other("X11 未提供 ARGB 视觉格式"))?
            .visual;
        let colormap = connection.generate_id()?;
        connection
            .create_colormap(ColormapAlloc::NONE, colormap, root, visual)?
            .check()?;
        let window = connection.generate_id()?;
        let (x, y) = position.unwrap_or(DEFAULT_POSITION);
        let (x, y) = constrain((x, y), bounds, (1, 1));
        connection
            .create_window(
                32,
                window,
                root,
                x as i16,
                y as i16,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                &CreateWindowAux::new()
                    .colormap(colormap)
                    .border_pixel(0)
                    .background_pixel(0)
                    .override_redirect(1)
                    .event_mask(
                        EventMask::BUTTON_PRESS
                            | EventMask::BUTTON_RELEASE
                            | EventMask::BUTTON_MOTION,
                    ),
            )?
            .check()?;
        let gc = connection.generate_id()?;
        connection
            .create_gc(gc, window, &CreateGCAux::new())?
            .check()?;
        connection.shape_query_version()?.reply()?;
        Ok(Self {
            connection,
            root,
            window,
            colormap,
            gc,
            pixmap: None,
            screen: bounds,
            position: (x, y),
            size: (1, 1),
            drag: None,
            position_changed: false,
            click_through: false,
            visible: false,
        })
    }

    fn move_window(&mut self, position: (i32, i32)) -> Result<(), NativeError> {
        let position = constrain(position, self.screen, self.size);
        if position != self.position {
            self.connection.configure_window(
                self.window,
                &ConfigureWindowAux::new().x(position.0).y(position.1),
            )?;
            self.connection.flush()?;
            self.position = position;
            self.position_changed = true;
        }
        Ok(())
    }
}

impl Overlay for X11Overlay {
    fn size_limit(&self) -> (u16, u16) {
        self.screen
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), NativeError> {
        if self.visible == visible {
            return Ok(());
        }
        if visible {
            self.connection.map_window(self.window)?.check()?;
            self.connection.configure_window(
                self.window,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            )?;
        } else {
            self.drag = None;
            self.connection.unmap_window(self.window)?.check()?;
        }
        self.connection.flush()?;
        self.visible = visible;
        Ok(())
    }

    fn present(&mut self, frame: Frame<'_>, click_through: bool) -> Result<(), NativeError> {
        let size = (frame.width, frame.height);
        let size_changed = size != self.size;
        if size_changed {
            self.connection
                .configure_window(
                    self.window,
                    &ConfigureWindowAux::new()
                        .width(u32::from(size.0))
                        .height(u32::from(size.1)),
                )?
                .check()?;
            self.size = size;
            self.move_window(self.position)?;
        }
        if click_through != self.click_through {
            self.drag = None;
            if click_through {
                self.connection
                    .shape_rectangles(
                        SO::SET,
                        SK::INPUT,
                        ClipOrdering::UNSORTED,
                        self.window,
                        0,
                        0,
                        &[],
                    )?
                    .check()?;
            } else {
                self.connection
                    .shape_mask(SO::SET, SK::INPUT, self.window, 0, 0, x11rb::NONE)?
                    .check()?;
            }
            self.click_through = click_through;
        }
        self.connection.configure_window(
            self.window,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        )?;
        let recreate = self.pixmap.is_none() || size_changed;
        let pixmap = if recreate {
            let pixmap = self.connection.generate_id()?;
            self.connection
                .create_pixmap(32, pixmap, self.window, frame.width, frame.height)?
                .check()?;
            pixmap
        } else {
            self.pixmap.expect("pixmap already allocated")
        };

        let stride = usize::from(frame.width);
        let max_rows =
            ((self.connection.maximum_request_bytes().saturating_sub(32) / 4) / stride).max(1);
        let lsb = self.connection.setup().image_byte_order == ImageOrder::LSB_FIRST;
        for (index, pixels) in frame.pixels.chunks(stride * max_rows).enumerate() {
            let height = pixels.len() / stride;
            let bytes = image_bytes(pixels, lsb);
            self.connection.put_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                self.gc,
                frame.width,
                height as u16,
                0,
                (index * max_rows) as i16,
                0,
                32,
                &bytes,
            )?;
        }
        if recreate {
            self.connection.change_window_attributes(
                self.window,
                &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
            )?;
            if let Some(old) = self.pixmap.replace(pixmap) {
                self.connection.free_pixmap(old)?;
            }
        }
        self.connection.clear_area(false, self.window, 0, 0, 0, 0)?;
        self.connection.flush()?;
        Ok(())
    }

    fn poll_position(&mut self) -> Result<Option<(i32, i32)>, NativeError> {
        while let Some(event) = self.connection.poll_for_event()? {
            match event {
                Event::ButtonPress(event) if event.detail == 1 && !self.click_through => {
                    self.drag = Some(Drag {
                        start_pointer: (i32::from(event.root_x), i32::from(event.root_y)),
                        start_position: self.position,
                    });
                }
                Event::MotionNotify(event) => {
                    if let Some(drag) = &self.drag {
                        self.move_window((
                            drag.start_position.0 + i32::from(event.root_x) - drag.start_pointer.0,
                            drag.start_position.1 + i32::from(event.root_y) - drag.start_pointer.1,
                        ))?;
                    }
                }
                Event::ButtonRelease(event) if event.detail == 1 => self.drag = None,
                Event::Error(error) => {
                    return Err(io::Error::other(format!("X11 返回错误 {error:?}")).into());
                }
                _ => {}
            }
        }
        Ok(
            (self.drag.is_none() && std::mem::take(&mut self.position_changed))
                .then_some(self.position),
        )
    }

    fn reset_position(&mut self) -> Result<(i32, i32), NativeError> {
        self.drag = None;
        let geometry = self.connection.get_geometry(self.root)?.reply()?;
        self.screen = (geometry.width, geometry.height);
        self.move_window(DEFAULT_POSITION)?;
        self.position_changed = false;
        Ok(self.position)
    }
}

impl Drop for X11Overlay {
    fn drop(&mut self) {
        let _ = self.connection.free_gc(self.gc);
        if let Some(pixmap) = self.pixmap {
            let _ = self.connection.free_pixmap(pixmap);
        }
        let _ = self.connection.destroy_window(self.window);
        let _ = self.connection.free_colormap(self.colormap);
        let _ = self.connection.flush();
    }
}

fn constrain(position: (i32, i32), screen: (u16, u16), window: (u16, u16)) -> (i32, i32) {
    let max_x = i32::from(screen.0.saturating_sub(window.0)).min(i32::from(i16::MAX));
    let max_y = i32::from(screen.1.saturating_sub(window.1)).min(i32::from(i16::MAX));
    (position.0.clamp(0, max_x), position.1.clamp(0, max_y))
}

fn image_bytes(pixels: &[u32], little_endian: bool) -> Cow<'_, [u8]> {
    if little_endian == cfg!(target_endian = "little") {
        // The ARGB image has the same layout as the aligned u32 pixel slice.
        let (prefix, bytes, suffix) = unsafe { pixels.align_to::<u8>() };
        debug_assert!(prefix.is_empty() && suffix.is_empty());
        Cow::Borrowed(bytes)
    } else if little_endian {
        Cow::Owned(
            pixels
                .iter()
                .flat_map(|pixel| pixel.to_le_bytes())
                .collect(),
        )
    } else {
        Cow::Owned(
            pixels
                .iter()
                .flat_map(|pixel| pixel.to_be_bytes())
                .collect(),
        )
    }
}
