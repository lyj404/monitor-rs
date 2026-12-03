use std::collections::BTreeSet;

use cpui::{Color, IconName, Theme, Ui};
use monitor_collect::{Device, Snapshot};
use monitor_ui::settings::Settings;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Overlay,
}

impl Page {
    const RESOURCES: [Self; 5] = [
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Gpu,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Cpu => "处理器",
            Self::Memory => "内存",
            Self::Disk => "磁盘",
            Self::Network => "网络",
            Self::Gpu => "图形处理器",
            Self::Overlay => "悬浮窗",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Cpu => IconName::Cpu,
            Self::Memory => IconName::Server,
            Self::Disk => IconName::HardDrive,
            Self::Network => IconName::Wifi,
            Self::Gpu => IconName::Monitor,
            Self::Overlay => IconName::Layers,
        }
    }
}

pub fn theme() -> Theme {
    Theme {
        background: Color::hex(0x101720),
        surface: Color::hex(0x192431),
        muted: Color::hex(0x223245),
        foreground: Color::hex(0xeaf2fa),
        muted_foreground: Color::hex(0x9aafc1),
        border: Color::hex(0x2a3b4c),
        accent: Color::hex(0x6ed9e8),
        accent_hover: Color::hex(0x8de6ef),
        accent_active: Color::hex(0x52bacb),
        accent_foreground: Color::hex(0x102632),
        ring: Color::hex(0x73e5ff),
        ..Theme::dark()
    }
}

pub fn show(
    ui: &mut Ui<'_>,
    page: &mut Page,
    settings: &mut Settings,
    snapshot: &Snapshot,
    error: Option<&str>,
    #[cfg(target_os = "windows")] pawnio_setup: &mut crate::pawnio_setup::Setup,
) {
    let theme = ui.theme();
    ui.row().fill().bg(theme.background).children(|ui| {
        ui.column()
            .w(172)
            .h_fill()
            .p(14)
            .gap(4)
            .bg(Color::hex(0x141e29))
            .children(|ui| {
                ui.row().w_fill().p(8).gap(8).children(|ui| {
                    ui.image(crate::app_logo()).size(24, 24);
                    ui.text("设置").text_size(18).font_bold();
                });
                ui.sidebar_label("监控资源");
                for item in Page::RESOURCES {
                    ui.sidebar_item(page, item, item.label()).icon(item.icon());
                }
                ui.column().w_fill().h(1).bg(theme.border).children(|_| {});
                ui.sidebar_item(page, Page::Overlay, Page::Overlay.label())
                    .icon(Page::Overlay.icon());
            });
        ui.column().fill().children(|ui| {
            ui.column().w_fill().p(20).children(|ui| {
                ui.heading(page.label()).text_size(24);
            });
            ui.key(*page, |ui| {
                ui.scroll().fill().children(|ui| {
                    ui.column().w_fill().px(20).pb(16).gap(12).children(|ui| {
                        page_controls(
                            ui,
                            *page,
                            settings,
                            snapshot,
                            #[cfg(target_os = "windows")]
                            pawnio_setup,
                        );
                    });
                });
            });
            ui.row()
                .w_fill()
                .px(20)
                .py(10)
                .gap(10)
                .bg(Color::hex(0x141e29))
                .children(|ui| {
                    if let Some(error) = error {
                        ui.text(error).w_fill().truncate().text_color(theme.warning);
                    } else {
                        ui.icon(IconName::Check).text_color(theme.accent);
                        ui.text("更改自动保存").text_sm().muted();
                        ui.spacer();
                    }
                    if ui.button("完成").primary().w(72).clicked() {
                        ui.quit();
                    }
                });
        });
    });
}

fn page_controls(
    ui: &mut Ui<'_>,
    page: Page,
    settings: &mut Settings,
    snapshot: &Snapshot,
    #[cfg(target_os = "windows")] pawnio_setup: &mut crate::pawnio_setup::Setup,
) {
    match page {
        Page::Cpu => {
            category(
                ui,
                &mut settings.cpu,
                "显示处理器",
                "查看 CPU 使用率，可按逻辑处理器细分。",
            );
            if settings.cpu {
                card(ui, "显示指标", |ui| {
                    ui.checkbox(&mut settings.per_core, "按逻辑处理器显示");
                    ui.checkbox(&mut settings.cpu_frequency, "CPU 频率");
                    ui.checkbox(&mut settings.cpu_temperature, "CPU 温度");
                    #[cfg(target_os = "windows")]
                    if settings.cpu_temperature {
                        pawnio_setup.show(ui);
                    }
                });
            }
        }
        Page::Memory => category(
            ui,
            &mut settings.memory,
            "显示内存",
            "在悬浮窗显示系统内存使用百分比。",
        ),
        Page::Disk => {
            category(
                ui,
                &mut settings.disk,
                "显示磁盘",
                "查看磁盘活动和已挂载卷的空间占用。",
            );
            if settings.disk {
                card(ui, "显示指标", |ui| {
                    ui.row().w_fill().gap(16).children(|ui| {
                        ui.column().w_fill().gap(8).children(|ui| {
                            ui.checkbox(&mut settings.disk_busy, "I/O 忙碌率");
                            ui.checkbox(&mut settings.disk_read, "读取速度");
                        });
                        ui.column().w_fill().gap(8).children(|ui| {
                            ui.checkbox(&mut settings.volume_usage, "空间占用率");
                            ui.checkbox(&mut settings.disk_write, "写入速度");
                        });
                    });
                });
                devices(ui, "磁盘设备", &snapshot.disks, &mut settings.hidden_disks);
                if settings.volume_usage {
                    devices(
                        ui,
                        "挂载卷",
                        &snapshot.volumes,
                        &mut settings.hidden_volumes,
                    );
                }
            }
        }
        Page::Network => {
            category(
                ui,
                &mut settings.network,
                "显示网络",
                "查看所选网卡的实时上传和下载速度。",
            );
            if settings.network {
                devices(
                    ui,
                    "网卡",
                    &snapshot.networks,
                    &mut settings.hidden_networks,
                );
            }
        }
        Page::Gpu => {
            category(
                ui,
                &mut settings.gpu,
                "显示图形处理器",
                "查看所选 GPU 的使用率和采集状态。",
            );
            if settings.gpu {
                devices(ui, "GPU 设备", &snapshot.gpus, &mut settings.hidden_gpus);
            }
        }
        Page::Overlay => {
            card(ui, "透明度", |ui| {
                opacity_slider(ui, "窗口背景", &mut settings.background_opacity);
                opacity_slider(ui, "文字和数值", &mut settings.content_opacity);
            });
            category(
                ui,
                &mut settings.click_through,
                "鼠标穿透",
                "开启后可点击悬浮窗后方的应用。关闭后可拖动悬浮窗。",
            );
        }
    }
}

fn card(ui: &mut Ui<'_>, title: &str, contents: impl FnOnce(&mut Ui<'_>)) {
    let surface = ui.theme().surface;
    ui.column()
        .w_fill()
        .p(16)
        .gap(10)
        .bg(surface)
        .rounded_lg()
        .bordered()
        .children(|ui| {
            ui.text(title).font_bold();
            contents(ui);
        });
}

fn category(ui: &mut Ui<'_>, enabled: &mut bool, label: &str, description: &str) {
    let surface = ui.theme().surface;
    ui.column()
        .w_fill()
        .p(16)
        .gap(6)
        .bg(surface)
        .rounded_lg()
        .bordered()
        .children(|ui| {
            ui.switch(enabled, label).changed();
            ui.text(description).text_sm().muted();
        });
}

fn opacity_slider(ui: &mut Ui<'_>, label: &str, opacity: &mut u8) {
    let accent = ui.theme().accent;
    ui.row().w_fill().children(|ui| {
        ui.text(label);
        ui.spacer();
        ui.text(format!("{opacity}%"))
            .font_bold()
            .text_color(accent);
    });
    let mut value = i32::from(*opacity);
    if ui.slider(&mut value, 0..=100).changed() {
        *opacity = value as u8;
    }
}

fn devices<T>(ui: &mut Ui<'_>, title: &str, devices: &[Device<T>], hidden: &mut BTreeSet<String>) {
    ui.key(title, |ui| {
        card(ui, title, |ui| {
            if devices.is_empty() {
                ui.text("暂无可用设备").text_sm().muted();
            } else {
                ui.text("勾选要在悬浮窗显示的设备").text_sm().muted();
            }
            for device in devices {
                let mut visible = !hidden.contains(&device.id);
                let changed = ui.key(&device.id, |ui| {
                    ui.checkbox(&mut visible, &device.label).changed()
                });
                if changed {
                    if visible {
                        hidden.remove(&device.id);
                    } else {
                        hidden.insert(device.id.clone());
                    }
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{App, Context, Offscreen};

    #[test]
    fn settings_sections_render_at_the_minimum_window_size() {
        struct View {
            page: Page,
            settings: Settings,
            snapshot: Snapshot,
            #[cfg(target_os = "windows")]
            pawnio_setup: crate::pawnio_setup::Setup,
        }
        impl App for View {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                show(
                    ui,
                    &mut self.page,
                    &mut self.settings,
                    &self.snapshot,
                    None,
                    #[cfg(target_os = "windows")]
                    &mut self.pawnio_setup,
                );
            }
        }

        let mut view = View {
            page: Page::Cpu,
            settings: Settings {
                volume_usage: true,
                gpu: true,
                cpu_temperature: true,
                ..Settings::default()
            },
            snapshot: Snapshot {
                disks: vec![Device {
                    id: "disk".into(),
                    label: "nvme0n1".into(),
                    metrics: Default::default(),
                }],
                volumes: vec![Device {
                    id: "mount".into(),
                    label: "/".into(),
                    metrics: Default::default(),
                }],
                ..Snapshot::default()
            },
            #[cfg(target_os = "windows")]
            pawnio_setup: crate::pawnio_setup::Setup::default(),
        };
        let mut context = Context::new(theme());
        let mut target = Offscreen::new(580.0, 420.0, 1.0).unwrap();
        for page in Page::RESOURCES.into_iter().chain([Page::Overlay]) {
            view.page = page;
            target.invalidate();
            assert!(context.frame(&mut target, &mut view).drawn);
            let pixels = &target.snapshot().pixels;
            assert_eq!(pixels[100 * 580 + 4], 0xff14_1e29);
            assert!(
                pixels
                    .chunks_exact(580)
                    .take(360)
                    .skip(60)
                    .any(|row| row[200..550].contains(&0xff19_2431))
            );
        }
    }
}
