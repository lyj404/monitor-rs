use std::io;
use std::os::fd::AsFd;

use memmap2::MmapMut;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};

use super::{DEFAULT_POSITION, Frame, NativeError, Overlay};

mod layer_shell {
    use wayland_client;
    use wayland_client::protocol::*;
    use wayland_protocols::xdg::shell::client::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::xdg::shell::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocol/wlr-layer-shell-v1.xml");
    }

    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocol/wlr-layer-shell-v1.xml");
}

use layer_shell::{zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as layer};

pub struct WaylandOverlay {
    connection: Connection,
    queue: EventQueue<State>,
    compositor: wl_compositor::WlCompositor,
    shell: shell::ZwlrLayerShellV1,
    output: Option<wl_output::WlOutput>,
    shm: wl_shm::WlShm,
    state: State,
    surface: Option<wl_surface::WlSurface>,
    layer: Option<layer::ZwlrLayerSurfaceV1>,
    size: (u16, u16),
    visible: bool,
}

struct State {
    pointer: Option<wl_pointer::WlPointer>,
    position: (i32, i32),
    configured: bool,
    closed: bool,
    pointer_position: (f64, f64),
    committed_position: (i32, i32),
    dragging: bool,
    position_changed: bool,
    position_needs_save: bool,
    output_pixels: (i32, i32),
    output_scale: i32,
    overlay_size: (u16, u16),
}

impl State {
    fn bounds(&self) -> (u16, u16) {
        let (width, height) = self.output_pixels;
        let scale = self.output_scale.max(1);
        (
            (width / scale).clamp(1, 16000) as u16,
            (height / scale).clamp(1, 16000) as u16,
        )
    }

    fn constrain(&mut self) {
        let (width, height) = self.bounds();
        let (overlay_width, overlay_height) = self.overlay_size;
        self.position.0 = self
            .position
            .0
            .clamp(0, i32::from(width.saturating_sub(overlay_width)));
        self.position.1 = self
            .position
            .1
            .clamp(0, i32::from(height.saturating_sub(overlay_height)));
    }
}

impl WaylandOverlay {
    pub fn new(position: Option<(i32, i32)>) -> Result<Self, NativeError> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let compositor = globals.bind(&handle, 1..=4, ())?;
        let shell = globals.bind(&handle, 1..=1, ()).map_err(|error| {
            io::Error::other(format!(
                "KWin 未提供 wlr-layer-shell，无法创建置顶悬浮窗：{error}"
            ))
        })?;
        let output = globals.contents().with_list(|list| {
            list.iter()
                .find(|global| global.interface == "wl_output")
                .map(|global| {
                    globals.registry().bind::<wl_output::WlOutput, _, _>(
                        global.name,
                        global.version.min(3),
                        &handle,
                        (),
                    )
                })
        });
        let shm = globals.bind(&handle, 1..=1, ())?;
        let position = position.unwrap_or(DEFAULT_POSITION);
        let position = (position.0.max(0), position.1.max(0));
        let mut state = State {
            pointer: None,
            position,
            committed_position: position,
            configured: false,
            closed: false,
            pointer_position: (0.0, 0.0),
            dragging: false,
            position_changed: false,
            position_needs_save: false,
            output_pixels: (1920, 1080),
            output_scale: 1,
            overlay_size: (1, 1),
        };
        let _: Result<wl_seat::WlSeat, _> = globals.bind(&handle, 1..=5, ());
        queue.roundtrip(&mut state)?;
        Ok(Self {
            connection,
            queue,
            compositor,
            shell,
            output,
            shm,
            state,
            surface: None,
            layer: None,
            size: (1, 1),
            visible: false,
        })
    }

    fn configure(&mut self) -> Result<(), NativeError> {
        let handle = self.queue.handle();
        let surface = self.compositor.create_surface(&handle, ());
        let layer = self.shell.get_layer_surface(
            &surface,
            self.output.as_ref(),
            shell::Layer::Overlay,
            "monitor-rs".into(),
            &handle,
            (),
        );
        layer.set_anchor(layer::Anchor::Top | layer::Anchor::Left);
        layer.set_exclusive_zone(-1);
        layer.set_size(u32::from(self.size.0), u32::from(self.size.1));
        let (x, y) = self.state.position;
        self.state.committed_position = (x, y);
        layer.set_margin(y, 0, 0, x);
        self.state.configured = false;
        self.state.closed = false;
        surface.commit();
        self.queue.roundtrip(&mut self.state)?;
        self.surface = Some(surface);
        self.layer = Some(layer);
        if self.state.closed || !self.state.configured {
            return Err(io::Error::other("Wayland 合成器未配置悬浮窗").into());
        }
        Ok(())
    }
}

impl Overlay for WaylandOverlay {
    fn size_limit(&self) -> (u16, u16) {
        self.state.bounds()
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), NativeError> {
        self.visible = visible;
        if !visible {
            self.state.dragging = false;
            if let Some(layer) = self.layer.take() {
                layer.destroy();
            }
            if let Some(surface) = self.surface.take() {
                surface.destroy();
            }
            self.connection.flush()?;
        }
        Ok(())
    }

    fn present(&mut self, frame: Frame<'_>, click_through: bool) -> Result<(), NativeError> {
        self.size = (frame.width, frame.height);
        self.state.overlay_size = self.size;
        let previous_position = self.state.position;
        self.state.constrain();
        self.state.position_needs_save |= self.state.position != previous_position;
        if !self.visible {
            return Ok(());
        }
        if self.surface.is_none() {
            self.configure()?;
        }
        let surface = self.surface.as_ref().unwrap();
        let layer = self.layer.as_ref().unwrap();
        layer.set_size(u32::from(frame.width), u32::from(frame.height));
        let (x, y) = self.state.position;
        if self.state.committed_position != (x, y) {
            layer.set_margin(y, 0, 0, x);
            self.state.committed_position = (x, y);
        }
        let handle = self.queue.handle();
        if click_through {
            self.state.dragging = false;
            let empty_region = self.compositor.create_region(&handle, ());
            surface.set_input_region(Some(&empty_region));
            empty_region.destroy();
        } else {
            surface.set_input_region(None);
        }

        let file = tempfile::tempfile()?;
        let length = frame.pixels.len() * 4;
        file.set_len(length as u64)?;
        // The temporary file is private and kept at the same size while mapped.
        let mut mapping = unsafe { MmapMut::map_mut(&file)? };
        for (bytes, &pixel) in mapping.chunks_exact_mut(4).zip(frame.pixels) {
            bytes.copy_from_slice(&pixel.to_ne_bytes());
        }
        let pool = self
            .shm
            .create_pool(file.as_fd(), i32::try_from(length)?, &handle, ());
        let buffer = pool.create_buffer(
            0,
            i32::from(frame.width),
            i32::from(frame.height),
            i32::from(frame.width) * 4,
            wl_shm::Format::Argb8888,
            &handle,
            (),
        );
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, i32::from(frame.width), i32::from(frame.height));
        surface.commit();
        pool.destroy();
        self.connection.flush()?;
        Ok(())
    }

    fn poll_position(&mut self) -> Result<Option<(i32, i32)>, NativeError> {
        if let Some(read) = self.queue.prepare_read() {
            match read.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(error))
                    if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        if self.state.closed {
            return Err(io::Error::other("Wayland 合成器关闭了悬浮窗").into());
        }
        if std::mem::take(&mut self.state.position_changed)
            && let (Some(layer), Some(surface)) = (&self.layer, &self.surface)
        {
            let (x, y) = self.state.position;
            layer.set_margin(y, 0, 0, x);
            surface.commit();
            self.state.committed_position = self.state.position;
        }
        self.connection.flush()?;
        Ok(std::mem::take(&mut self.state.position_needs_save).then_some(self.state.position))
    }

    fn reset_position(&mut self) -> Result<(i32, i32), NativeError> {
        self.state.dragging = false;
        self.state.position_changed = false;
        self.state.position_needs_save = false;
        self.state.position = DEFAULT_POSITION;
        self.state.constrain();
        Ok(self.state.position)
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<layer::ZwlrLayerSurfaceV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &layer::ZwlrLayerSurfaceV1,
        event: layer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            layer::Event::Configure { serial, .. } => {
                proxy.ack_configure(serial);
                state.configured = true;
            }
            layer::Event::Closed => state.closed = true,
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        {
            if capabilities.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(proxy.get_pointer(handle, ()));
            } else if !capabilities.contains(wl_seat::Capability::Pointer)
                && let Some(pointer) = state.pointer.take()
            {
                use wayland_client::Proxy;
                if pointer.version() >= 3 {
                    pointer.release();
                }
                state.dragging = false;
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_position = (surface_x, surface_y);
            }
            wl_pointer::Event::Button {
                button: 0x110,
                state: WEnum::Value(button),
                ..
            } => {
                let pressed = button == wl_pointer::ButtonState::Pressed;
                state.position_needs_save |= state.dragging && !pressed;
                state.dragging = pressed;
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if state.dragging {
                    let x = (surface_x - state.pointer_position.0).round() as i32;
                    let y = (surface_y - state.pointer_position.1).round() as i32;
                    state.position.0 = state.committed_position.0.saturating_add(x).clamp(0, 16000);
                    state.position.1 = state.committed_position.1.saturating_add(y).clamp(0, 16000);
                    state.constrain();
                    state.position_changed = true;
                } else {
                    state.pointer_position = (surface_x, surface_y);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => state.output_pixels = (width, height),
            wl_output::Event::Scale { factor } => state.output_scale = factor,
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        buffer.destroy();
    }
}

delegate_noop!(State: ignore shell::ZwlrLayerShellV1);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_surface::WlSurface);
