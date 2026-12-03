#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use cpui::{App, Bitmap, Color, Context, Offscreen, Options, Theme, Ui};
use monitor_collect::{Collector, Snapshot};
use monitor_ui::{
    metrics,
    native::{Frame, NativeError, Overlay, TrayAction, compose_overlay},
    settings::Settings,
};

#[cfg(target_os = "windows")]
mod elevation;
#[cfg(target_os = "windows")]
mod pawnio_setup;
mod settings_view;

fn main() -> Result<(), NativeError> {
    let settings_only =
        std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--settings"));
    #[cfg(target_os = "windows")]
    match elevation::continue_running(settings_only) {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(error) => {
            elevation::show_error(&error);
            return Err(error.into());
        }
    }
    let path = Settings::path()?;
    let settings = Settings::load(&path)?;
    if settings_only {
        cpui::run(
            Options::new("资源监控设置")
                .size(760, 600)
                .min_size(580, 420)
                .icon(app_logo().clone())
                .theme(settings_view::theme()),
            Monitor {
                path,
                settings,
                snapshot: Snapshot::default(),
                sampler: None,
                settings_error: None,
                page: settings_view::Page::default(),
                #[cfg(target_os = "windows")]
                pawnio_setup: pawnio_setup::Setup::default(),
            },
        )
        .map_err(|error| std::io::Error::other(error.to_string()))?;
        return Ok(());
    }

    let position_path = path.with_file_name("position.json");
    let position = monitor_ui::settings::load_position(&position_path)?.or(settings.position);
    let (actions, commands) = mpsc::channel();
    #[cfg(target_os = "linux")]
    let (mut overlay, _tray) = {
        use monitor_ui::native::{tray::Tray, wayland::WaylandOverlay, x11::X11Overlay};
        let wayland = std::env::var_os("XDG_SESSION_TYPE").is_some_and(|value| value == "wayland")
            || (std::env::var_os("XDG_SESSION_TYPE").is_none()
                && std::env::var_os("WAYLAND_DISPLAY").is_some());
        let overlay: Box<dyn Overlay> = if wayland {
            Box::new(WaylandOverlay::new(position)?)
        } else {
            Box::new(X11Overlay::new(position)?)
        };
        (overlay, Tray::new(actions)?)
    };
    #[cfg(target_os = "windows")]
    let mut overlay: Box<dyn Overlay> = Box::new(monitor_ui::native::windows::WindowsOverlay::new(
        position, actions,
    )?);

    let sampler = Sampler::spawn(|| {});
    let mut context = Context::new(Theme::dark());
    let mut target = None;
    let mut snapshot = Snapshot::default();
    let mut settings = settings;
    let mut settings_window = None::<Child>;
    let mut visible = true;
    let mut redraw = true;
    loop {
        if let Some(position) = overlay.poll_position()? {
            monitor_ui::settings::save_position(&position_path, position)?;
        }
        for command in commands.try_iter() {
            match command {
                TrayAction::ToggleOverlay => {
                    visible = !visible;
                    if !visible {
                        overlay.set_visible(false)?;
                    }
                    redraw = true;
                }
                TrayAction::OpenSettings => {
                    if settings_window
                        .as_mut()
                        .map(Child::try_wait)
                        .transpose()?
                        .flatten()
                        .is_some()
                    {
                        settings_window = None;
                    }
                    if settings_window.is_none() {
                        settings_window = Some(
                            Command::new(std::env::current_exe()?)
                                .arg("--settings")
                                .spawn()?,
                        );
                    }
                }
                TrayAction::Quit => {
                    if let Some(mut child) = settings_window {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return Ok(());
                }
            }
        }
        if let Ok(latest) = Settings::load(&path)
            && latest != settings
        {
            settings = latest;
            redraw = true;
        }
        if let Some(sample) = sampler.samples.try_iter().last() {
            snapshot = sample;
            redraw = true;
        }
        if visible && redraw {
            let groups = metrics::groups(&snapshot, &settings);
            let (max_width, max_height) = overlay.size_limit();
            let columns = metric_columns(groups, max_height);
            let column_count = columns.len().max(1);
            let width = (column_count * 306 + 24).min(usize::from(max_width)) as u16;
            let height = (columns
                .iter()
                .map(|column| column.iter().map(card_height).sum::<usize>())
                .max()
                .unwrap_or(32)
                + 58)
                .min(usize::from(max_height)) as u16;
            if target
                .as_ref()
                .is_none_or(|(w, h, _)| (*w, *h) != (width, height))
            {
                let offscreen = Offscreen::new(f32::from(width), f32::from(height), 1.0)
                    .map_err(|error| std::io::Error::other(error.to_string()))?;
                target = Some((width, height, offscreen));
            }
            let (_, _, offscreen) = target.as_mut().expect("offscreen target created");
            offscreen.invalidate();
            context.frame(
                offscreen,
                &mut MetricsView {
                    columns,
                    column_width: (f32::from(width) - 24.0 - (column_count - 1) as f32 * 14.0)
                        .max(1.0)
                        / column_count as f32,
                },
            );
            let image = offscreen.snapshot();
            if image.pixels.len() != usize::from(width) * usize::from(height) {
                return Err(std::io::Error::other("CPUI 返回的悬浮窗图像尺寸不正确").into());
            }
            let pixels = compose_overlay(
                &image.pixels,
                usize::from(width),
                settings.background_opacity,
                settings.content_opacity,
            );
            overlay.set_visible(true)?;
            overlay.present(
                Frame {
                    width,
                    height,
                    pixels: &pixels,
                },
                settings.click_through,
            )?;
            redraw = false;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn app_logo() -> &'static Bitmap {
    use monitor_ui::logo::{RGBA, SIZE};
    static LOGO: std::sync::OnceLock<Bitmap> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| {
        Bitmap::from_rgba(SIZE as u32, SIZE as u32, &RGBA[..]).expect("valid app logo")
    })
}

struct MetricsView {
    columns: Vec<Vec<metrics::Group>>,
    column_width: f32,
}

fn card_height(group: &metrics::Group) -> usize {
    36 + group.rows.len().saturating_sub(1) * 18
}

fn metric_columns(groups: Vec<metrics::Group>, screen_height: u16) -> Vec<Vec<metrics::Group>> {
    let available = usize::from(screen_height.saturating_sub(58));
    let mut columns = vec![Vec::new()];
    let mut used = 0;
    for group in groups {
        let height = card_height(&group);
        if used > 0 && used + height > available {
            columns.push(Vec::new());
            used = 0;
        }
        columns.last_mut().unwrap().push(group);
        used += height;
    }
    columns
}

impl App for MetricsView {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let heading = Color::hex(0xf4f8ff);
        let secondary = Color::hex(0x9db5cd);
        let accent = Color::hex(0x73e5ff);
        let rule = Color::hex(0x32465a);
        ui.column()
            .fill()
            .p(12)
            .gap(8)
            .bg(Color::hex(0x000000))
            .children(|ui| {
                ui.text("资源监控").text_size(16).text_color(heading);
                ui.row().w_fill().gap(14).children(|ui| {
                    for column in &self.columns {
                        ui.column().w(self.column_width).children(|ui| {
                            if column.is_empty() {
                                ui.text("从托盘打开设置，选择要监控的资源。")
                                    .text_color(secondary);
                            }
                            for group in column {
                                ui.column()
                                    .w_fill()
                                    .h(card_height(group) as f32)
                                    .gap(2)
                                    .children(|ui| {
                                        let mut rows = group.rows.iter();
                                        ui.row().w_fill().gap(8).children(|ui| {
                                            ui.text(&group.label)
                                                .text_size(13)
                                                .text_color(heading)
                                                .w_fill()
                                                .truncate();
                                            if let Some((label, value)) = rows.next() {
                                                if matches!(
                                                    *label,
                                                    "上传"
                                                        | "下载"
                                                        | "读取"
                                                        | "写入"
                                                        | "I/O 忙碌率"
                                                ) {
                                                    ui.text(*label)
                                                        .text_size(11)
                                                        .text_color(secondary);
                                                }
                                                ui.text(value).text_size(15).text_color(accent);
                                            }
                                        });
                                        for (label, value) in rows {
                                            ui.row().w_fill().gap(8).children(|ui| {
                                                ui.text(*label).text_size(11).text_color(secondary);
                                                ui.spacer();
                                                ui.text(value)
                                                    .text_size(12)
                                                    .text_color(heading)
                                                    .truncate();
                                            });
                                        }
                                        ui.column().w_fill().h(1).bg(rule).children(|_| {});
                                    });
                            }
                        });
                    }
                });
            });
    }
}

struct Monitor {
    path: PathBuf,
    settings: Settings,
    snapshot: Snapshot,
    sampler: Option<Sampler>,
    settings_error: Option<String>,
    page: settings_view::Page,
    #[cfg(target_os = "windows")]
    pawnio_setup: pawnio_setup::Setup,
}

impl App for Monitor {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let sampler = self.sampler.get_or_insert_with(|| {
            let wake = ui.waker();
            Sampler::spawn(move || {
                wake.wake();
            })
        });
        if let Some(snapshot) = sampler.samples.try_iter().last() {
            self.snapshot = snapshot;
        }
        self.render_settings(ui);
    }
}

impl Monitor {
    fn render_settings(&mut self, ui: &mut Ui<'_>) {
        let mut draft = self.settings.clone();
        settings_view::show(
            ui,
            &mut self.page,
            &mut draft,
            &self.snapshot,
            self.settings_error.as_deref(),
            #[cfg(target_os = "windows")]
            &mut self.pawnio_setup,
        );
        if draft != self.settings {
            match draft.save(&self.path) {
                Ok(()) => {
                    self.settings = draft;
                    self.settings_error = None;
                }
                Err(error) => self.settings_error = Some(format!("无法保存设置：{error}")),
            }
        }
    }
}

struct Sampler {
    samples: Receiver<Snapshot>,
    _stop: Sender<()>,
}

impl Sampler {
    fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let (sender, samples) = mpsc::sync_channel(1);
        let (stop, stopped) = mpsc::channel();
        std::thread::spawn(move || {
            let mut collector = Collector::default();
            loop {
                if sender.try_send(collector.sample()).is_ok() {
                    wake();
                }
                if stopped.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Self {
            samples,
            _stop: stop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpui_renders_glyph_coverage_for_transparent_overlay() {
        let mut surface = Offscreen::new(400.0, 110.0, 1.0).unwrap();
        let mut context = Context::new(Theme::dark());
        let mut view = MetricsView {
            columns: vec![
                vec![metrics::Group {
                    label: "CPU".into(),
                    rows: vec![("Usage", "37.0 %".into())],
                }],
                vec![metrics::Group {
                    label: "DISK".into(),
                    rows: vec![("Busy", "12.0 %".into())],
                }],
            ],
            column_width: 181.0,
        };
        assert!(context.frame(&mut surface, &mut view).drawn);
        let pixels = &surface.snapshot().pixels;
        assert_eq!(pixels.len(), 400 * 110);
        let overlay = compose_overlay(pixels, 400, 0, 100);
        assert_eq!(overlay[0], 0);
        assert!(overlay.chunks_exact(400).any(|row| {
            row[10..199].iter().any(|&pixel| pixel != 0)
                && row[201..390].iter().any(|&pixel| pixel != 0)
        }));
        assert!(overlay.iter().any(|&pixel| {
            let red = (pixel >> 16) & 255;
            let blue = pixel & 255;
            blue > 200 && blue > red + 70
        }));
    }
}
