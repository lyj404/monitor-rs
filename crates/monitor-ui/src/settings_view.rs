use std::collections::BTreeSet;

use cpui::{Color, FontKind, IconName, Style, Theme, Ui};
use monitor_collect::{Device, Snapshot};
use monitor_ui::settings::Settings;

use crate::overlay_view::AMBER;

const SIDEBAR: Color = Color::hex(0x12161e);
const PANEL: Color = Color::hex(0x151a22);
const CARD: Color = Color::hex(0x1a202a);
const BORDER: Color = Color::hex(0x2b3441);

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

    fn description(self) -> &'static str {
        match self {
            Self::Cpu => "选择显示整机或逻辑处理器的数据。",
            Self::Memory => "在悬浮窗显示系统内存使用百分比。",
            Self::Disk => "选择要显示的磁盘指标和设备。",
            Self::Network => "查看所选网卡的上传和下载速度。",
            Self::Gpu => "查看所选 GPU 的使用率和采集状态。",
            Self::Overlay => "分别调整背景、文字和数值的显示效果。",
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
        background: PANEL,
        surface: CARD,
        muted: Color::hex(0x31271d),
        foreground: Color::hex(0xf0f3f8),
        muted_foreground: Color::hex(0xa3afc1),
        border: BORDER,
        border_strong: Color::hex(0x748399),
        accent: AMBER,
        accent_hover: Color::hex(0xffd28f),
        accent_active: Color::hex(0xe8a950),
        accent_foreground: Color::hex(0x2b2012),
        ring: AMBER,
        radius_sm: 6.0,
        radius: 8.0,
        radius_lg: 10.0,
        row_height: 37.0,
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
    ui.column().fill().bg(PANEL).children(|ui| {
        ui.row().w_fill().h(51).px(16).gap(10).children(|ui| {
            ui.image(crate::app_logo()).size(24, 24);
            ui.text("监控设置").font_semibold();
            ui.spacer();
            ui.text(concat!("版本 ", env!("CARGO_PKG_VERSION")))
                .text_sm()
                .muted();
        });
        divider(ui);
        ui.row().fill().children(|ui| {
            ui.column()
                .w(150)
                .h_fill()
                .px(10)
                .py(14)
                .gap(4)
                .bg(SIDEBAR)
                .children(|ui| {
                    for item in Page::RESOURCES {
                        sidebar_item(ui, page, item);
                    }
                    ui.column().h(9).children(|_| {});
                    sidebar_item(ui, page, Page::Overlay);
                });
            ui.column().w(1).h_fill().bg(BORDER).children(|_| {});
            ui.key(*page, |ui| {
                ui.scroll().fill().children(|ui| {
                    ui.column().w_fill().p(21).gap(11).children(|ui| {
                        ui.column().w_fill().gap(4).pb(5).children(|ui| {
                            ui.heading(page.label()).text_size(24);
                            ui.text(page.description()).text_size(13).muted();
                        });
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
        });
        divider(ui);
        ui.row().w_fill().h(46).px(16).gap(8).children(|ui| {
            if let Some(error) = error {
                let warning = ui.theme().warning;
                ui.text(error).w_fill().truncate().text_color(warning);
            } else {
                ui.icon(IconName::Check).size(14).text_color(AMBER);
                ui.text("更改自动保存").text_sm().muted();
                ui.spacer();
            }
            if ui.button("完成").primary().small().w(72).clicked() {
                ui.quit();
            }
        });
    });
}

fn sidebar_item(ui: &mut Ui<'_>, current: &mut Page, page: Page) {
    let border = Color::hex(0x654b2d).alpha(f32::from(*current == page));
    ui.column()
        .style(Style::column().w_fill().rounded(7).border(1, border))
        .children(|ui| {
            ui.sidebar_item(current, page, page.label())
                .icon(page.icon());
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
            category(ui, &mut settings.cpu, "显示处理器", None);
            if settings.cpu {
                card(ui, Some("显示指标"), |ui| {
                    checkbox_row(ui, &mut settings.per_core, "按逻辑处理器显示");
                    divider(ui);
                    checkbox_row(ui, &mut settings.cpu_frequency, "CPU 频率");
                    divider(ui);
                    checkbox_row(ui, &mut settings.cpu_temperature, "CPU 温度");
                    #[cfg(target_os = "windows")]
                    if settings.cpu_temperature {
                        divider(ui);
                        ui.column()
                            .w_fill()
                            .p(12)
                            .gap(6)
                            .children(|ui| pawnio_setup.show(ui));
                    }
                });
            }
        }
        Page::Memory => category(ui, &mut settings.memory, "显示内存", None),
        Page::Disk => {
            category(ui, &mut settings.disk, "显示磁盘", None);
            if settings.disk {
                card(ui, Some("显示指标"), |ui| {
                    checkbox_row(ui, &mut settings.disk_busy, "I/O 忙碌率");
                    divider(ui);
                    checkbox_row(ui, &mut settings.disk_read, "读取速度");
                    divider(ui);
                    checkbox_row(ui, &mut settings.disk_write, "写入速度");
                    divider(ui);
                    checkbox_row(ui, &mut settings.volume_usage, "空间占用率");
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
            category(ui, &mut settings.network, "显示网络", None);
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
            category(ui, &mut settings.gpu, "显示图形处理器", None);
            if settings.gpu {
                devices(ui, "GPU 设备", &snapshot.gpus, &mut settings.hidden_gpus);
            }
        }
        Page::Overlay => {
            card(ui, Some("透明度"), |ui| {
                opacity_slider(ui, "窗口背景", &mut settings.background_opacity);
                divider(ui);
                opacity_slider(ui, "文字和数值", &mut settings.content_opacity);
            });
            category(
                ui,
                &mut settings.click_through,
                "鼠标穿透",
                Some("开启后可点击悬浮窗后方的应用。关闭后可拖动悬浮窗。"),
            );
        }
    }
}

fn divider(ui: &mut Ui<'_>) {
    ui.column().w_fill().h(1).bg(BORDER).children(|_| {});
}

fn card(ui: &mut Ui<'_>, title: Option<&str>, contents: impl FnOnce(&mut Ui<'_>)) {
    ui.column()
        .w_fill()
        .bg(CARD)
        .rounded_lg()
        .bordered()
        .children(|ui| {
            if let Some(title) = title {
                ui.row().w_fill().h(41).px(14).children(|ui| {
                    ui.text(title).font_semibold().text_size(13);
                });
                divider(ui);
            }
            contents(ui);
        });
}

fn category(ui: &mut Ui<'_>, enabled: &mut bool, label: &str, description: Option<&str>) {
    card(ui, None, |ui| {
        control_row(ui, label, |ui| ui.switch(enabled, "").changed());
        if let Some(description) = description {
            ui.column().w_fill().px(14).pb(11).children(|ui| {
                ui.text(description).text_sm().muted();
            });
        }
    });
}

fn checkbox_row(ui: &mut Ui<'_>, enabled: &mut bool, label: &str) -> bool {
    control_row(ui, label, |ui| ui.checkbox(enabled, "").changed())
}

fn control_row(ui: &mut Ui<'_>, label: &str, control: impl FnOnce(&mut Ui<'_>) -> bool) -> bool {
    let control_height = ui.theme().control_height;
    ui.row().w_fill().h(40).px(14).children(|ui| {
        ui.form().children(|ui| {
            ui.field(label).children(|ui| {
                ui.row()
                    .style(Style::row().w_fill().h(control_height).justify_end())
                    .children(control)
            })
        })
    })
}

fn opacity_slider(ui: &mut Ui<'_>, label: &str, opacity: &mut u8) {
    ui.column().w_fill().px(14).py(10).gap(5).children(|ui| {
        ui.row().w_fill().children(|ui| {
            ui.text(label);
            ui.spacer();
            ui.text(format!("{opacity}%"))
                .font(FontKind::Mono)
                .font_semibold()
                .text_color(AMBER);
        });
        let mut value = i32::from(*opacity);
        if ui
            .slider(&mut value, 0..=100)
            .w_fill()
            .tooltip(label)
            .changed()
        {
            *opacity = value as u8;
        }
    });
}

fn devices<T>(ui: &mut Ui<'_>, title: &str, devices: &[Device<T>], hidden: &mut BTreeSet<String>) {
    ui.key(title, |ui| {
        card(ui, Some(title), |ui| {
            if devices.is_empty() {
                ui.row().w_fill().h(40).px(14).children(|ui| {
                    ui.text("暂无可用设备").text_sm().muted();
                });
            }
            for (index, device) in devices.iter().enumerate() {
                if index > 0 {
                    divider(ui);
                }
                let mut visible = !hidden.contains(&device.id);
                if ui.key(&device.id, |ui| {
                    checkbox_row(ui, &mut visible, &device.label)
                }) {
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
            assert_eq!(pixels[100 * 580 + 4], 0xff12_161e);
            assert!(
                pixels
                    .chunks_exact(580)
                    .take(360)
                    .skip(60)
                    .any(|row| row[200..550].contains(&0xff1a_202a))
            );
        }
    }
}
