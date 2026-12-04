#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use cpui::{App, Bitmap, Options, Ui};
use monitor_collect::{Collector, Snapshot};
use monitor_ui::{
    metrics,
    native::{NativeError, Overlay, TrayAction},
    settings::Settings,
};

#[cfg(target_os = "windows")]
mod elevation;
mod overlay_view;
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
            Options::new("桌面资源监控")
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
    let mut renderer = overlay_view::Renderer::new();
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
            let frame = renderer.frame(groups, overlay.size_limit(), &settings)?;
            overlay.set_visible(true)?;
            overlay.present(frame, settings.click_through)?;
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
        #[cfg(target_os = "windows")]
        {
            draft.hidden_networks = self.settings.resolved_hidden_networks(&self.snapshot);
        }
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
