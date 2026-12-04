use std::io;

use cpui::{App, Color, Context, FontKind, Offscreen, Style, Theme, Ui};
use monitor_ui::{
    metrics::{Group, Kind},
    native::Frame,
    settings::Settings,
};

const PADDING: usize = 13;
const GAP: usize = 8;
const HEADER: usize = 30;
const FOOTER: usize = 28;
const EMPTY: usize = 44;
const MIN_CARD: usize = 172;
const DEFAULT_WIDTH: usize = 420;
const BACKGROUND: Color = Color::hex(0x10151e);
const SURFACE: Color = Color::hex(0x253040);
const TEXT: Color = Color::hex(0xf0f3f8);
const MUTED: Color = Color::hex(0xbdc8d9);
pub const AMBER: Color = Color::hex(0xffc26a);

pub struct Renderer {
    context: Context,
    target: Option<Offscreen>,
    size: (u16, u16),
    pixels: Vec<u32>,
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            context: Context::new(Theme {
                background: Color::hex(0),
                ..Theme::dark()
            }),
            target: None,
            size: (0, 0),
            pixels: Vec::new(),
        }
    }

    pub fn frame(
        &mut self,
        groups: Vec<Group>,
        bounds: (u16, u16),
        settings: &Settings,
    ) -> io::Result<Frame<'_>> {
        let grid = Grid::new(groups, bounds);
        let (width, height) = grid.size;
        if self.size != grid.size {
            self.target = Some(
                Offscreen::new(f32::from(width), f32::from(height), 1.0)
                    .map_err(|error| io::Error::other(error.to_string()))?,
            );
            self.size = grid.size;
        }
        let target = self.target.as_mut().expect("offscreen target created");
        let mut view = View {
            grid,
            matte: Color::hex(0),
            background: f32::from(settings.background_opacity.min(100)) / 100.0,
            content: f32::from(settings.content_opacity.min(100)) / 100.0,
        };
        target.invalidate();
        self.context.frame(target, &mut view);
        self.pixels.clear();
        self.pixels.extend_from_slice(&target.snapshot().pixels);
        view.matte = Color::hex(0xffffff);
        target.invalidate();
        self.context.frame(target, &mut view);
        let white = &target.snapshot().pixels;
        if self.pixels.len() != usize::from(width) * usize::from(height)
            || white.len() != self.pixels.len()
        {
            return Err(io::Error::other("CPUI 返回的悬浮窗图像尺寸不正确"));
        }
        // CPUI renders onto an opaque surface. The difference between the two mattes gives
        // the uncovered fraction of each pixel, including rounded edges and antialiased text.
        for (black, white) in self.pixels.iter_mut().zip(white) {
            let green = |pixel: u32| (pixel >> 8) & 255;
            let alpha = 255 - green(*white).saturating_sub(green(*black));
            let channel = |shift: u32| ((*black >> shift) & 255).min(alpha) << shift;
            *black = (alpha << 24) | channel(16) | channel(8) | channel(0);
        }
        Ok(Frame {
            width,
            height,
            pixels: &self.pixels,
        })
    }
}

struct Grid {
    groups: Vec<Group>,
    columns: usize,
    size: (u16, u16),
    hidden: usize,
}

impl Grid {
    fn new(mut groups: Vec<Group>, (max_width, max_height): (u16, u16)) -> Self {
        let available = usize::from(max_height).saturating_sub(2 * PADDING + HEADER);
        let max_columns =
            ((usize::from(max_width).saturating_sub(2 * PADDING) + GAP) / (MIN_CARD + GAP)).max(1);
        let mut columns = max_columns.min(2);
        while columns < max_columns.min(groups.len()) && grid_height(&groups, columns) > available {
            columns += 1;
        }
        let mut shown = groups.len();
        if grid_height(&groups, columns) > available {
            let mut used = 0;
            shown = groups
                .chunks(columns)
                .take_while(|row| {
                    used += row_height(row) + GAP;
                    used + FOOTER <= available
                })
                .map(<[Group]>::len)
                .sum();
        }
        let hidden = groups.len() - shown;
        groups.truncate(shown);
        let content_height = if hidden > 0 {
            grid_height(&groups, columns) + FOOTER
        } else if groups.is_empty() {
            EMPTY
        } else {
            grid_height(&groups, columns)
        };
        let width = (DEFAULT_WIDTH + columns.saturating_sub(2) * (MIN_CARD + GAP))
            .min(usize::from(max_width));
        let height = (2 * PADDING + HEADER + content_height).min(usize::from(max_height));
        Self {
            groups,
            columns,
            size: (width as u16, height as u16),
            hidden,
        }
    }
}

fn grid_height(groups: &[Group], columns: usize) -> usize {
    groups
        .chunks(columns)
        .map(|row| row_height(row) + GAP)
        .sum::<usize>()
        .saturating_sub(GAP)
}

fn row_height(groups: &[Group]) -> usize {
    112 + groups
        .iter()
        .map(|group| {
            group
                .rows
                .iter()
                .skip(1)
                .map(|metric| if metric.is_rate { 24 } else { 19 })
                .sum::<usize>()
        })
        .max()
        .unwrap_or(0)
}

struct View {
    grid: Grid,
    matte: Color,
    background: f32,
    content: f32,
}

impl App for View {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let width = usize::from(self.grid.size.0);
        let card_width = width.saturating_sub(2 * PADDING + (self.grid.columns - 1) * GAP) as f32
            / self.grid.columns as f32;
        ui.column().fill().bg(self.matte).children(|ui| {
            ui.column()
                .style(
                    Style::column()
                        .fill()
                        .p(PADDING as f32)
                        .rounded(13)
                        .bg(BACKGROUND.alpha(self.background))
                        .border(1, Color::hex(0x526074).alpha(self.background)),
                )
                .children(|ui| {
                    ui.row()
                        .w_fill()
                        .h(HEADER as f32)
                        .px(4)
                        .gap(6)
                        .children(|ui| {
                            ui.text("资源概览")
                                .font_semibold()
                                .text_color(TEXT.alpha(self.content));
                            ui.spacer();
                            ui.column()
                                .style(
                                    Style::default()
                                        .w(6)
                                        .h(6)
                                        .rounded(3)
                                        .bg(AMBER.alpha(self.content)),
                                )
                                .children(|_| {});
                            ui.text("实时监控")
                                .text_size(11)
                                .text_color(MUTED.alpha(self.content));
                        });
                    ui.column().w_fill().gap(GAP as f32).children(|ui| {
                        for row in self.grid.groups.chunks(self.grid.columns) {
                            ui.row().w_fill().gap(GAP as f32).children(|ui| {
                                let height = row_height(row) as f32;
                                for group in row {
                                    self.card(ui, group, card_width, height);
                                }
                            });
                        }
                        if self.grid.hidden > 0 {
                            ui.text(format!("还有 {} 项 · 可在托盘设置中调整", self.grid.hidden))
                                .text_size(12)
                                .text_color(MUTED.alpha(self.content));
                        } else if self.grid.groups.is_empty() {
                            ui.column()
                                .style(
                                    Style::column()
                                        .w_fill()
                                        .h(EMPTY as f32)
                                        .center()
                                        .rounded(9)
                                        .bg(SURFACE.alpha(0.65 * self.background)),
                                )
                                .children(|ui| {
                                    ui.text("暂无显示指标，可从托盘打开设置")
                                        .text_size(12)
                                        .text_color(MUTED.alpha(self.content));
                                });
                        }
                    });
                });
        });
    }
}

impl View {
    fn card(&self, ui: &mut Ui<'_>, group: &Group, width: f32, height: f32) {
        let color = match group.kind {
            Kind::Cpu => AMBER,
            Kind::Memory => Color::hex(0x7bb4fa),
            Kind::Disk => Color::hex(0xbea5fb),
            Kind::Network => Color::hex(0x71dcb6),
            Kind::Gpu => Color::hex(0xfda4af),
        }
        .alpha(self.content);
        let text = TEXT.alpha(self.content);
        let muted = MUTED.alpha(self.content);
        ui.column()
            .style(
                Style::column()
                    .w(width)
                    .h(height)
                    .p(11)
                    .gap(3)
                    .rounded(9)
                    .bg(SURFACE.alpha(0.65 * self.background))
                    .border(1, Color::hex(0x8ba0bf).alpha(0.24 * self.background)),
            )
            .children(|ui| {
                ui.row().w_fill().gap(6).children(|ui| {
                    ui.column()
                        .style(Style::default().w(2).h(10).rounded(1).bg(color))
                        .children(|_| {});
                    ui.text(&group.label)
                        .w_fill()
                        .truncate()
                        .text_size(12)
                        .font_semibold()
                        .text_color(text);
                });
                let mut metrics = group.rows.iter().peekable();
                if let Some(primary) = metrics.next_if(|metric| !metric.is_rate) {
                    ui.text(primary.label).text_size(11).text_color(muted);
                    if let Some((value, unit)) = primary.value.rsplit_once(' ') {
                        ui.row()
                            .style(Style::row().w_fill().gap(5).items_baseline())
                            .children(|ui| {
                                ui.text(value)
                                    .text_size(30)
                                    .font(FontKind::Mono)
                                    .font_semibold()
                                    .text_color(text)
                                    .truncate();
                                ui.text(unit)
                                    .text_size(11)
                                    .font(FontKind::Mono)
                                    .text_color(muted);
                            });
                    } else {
                        ui.text(&primary.value)
                            .text_size(18)
                            .font_semibold()
                            .text_color(muted)
                            .truncate();
                    }
                    if let Some(fraction) = primary.fraction {
                        ui.column().h(3).children(|_| {});
                        ui.column()
                            .style(
                                Style::column()
                                    .w_fill()
                                    .h(4)
                                    .rounded(2)
                                    .bg(Color::hex(0x495468).alpha(self.content)),
                            )
                            .children(|ui| {
                                if fraction > 0.0 {
                                    ui.column()
                                        .style(
                                            Style::default()
                                                .w((width - 22.0).max(0.0) * fraction)
                                                .h(4)
                                                .rounded(2)
                                                .bg(color),
                                        )
                                        .children(|_| {});
                                }
                            });
                    }
                }
                for metric in metrics {
                    ui.row()
                        .style(Style::row().w_fill().gap(5).items_baseline())
                        .children(|ui| {
                            ui.text(metric.label).text_size(11).text_color(muted);
                            ui.spacer();
                            if metric.is_rate {
                                let (value, unit) =
                                    metric.value.rsplit_once(' ').unwrap_or((&metric.value, ""));
                                ui.text(value)
                                    .text_size(16)
                                    .font(FontKind::Mono)
                                    .font_semibold()
                                    .text_color(text)
                                    .truncate();
                                if !unit.is_empty() {
                                    ui.text(unit)
                                        .w(34)
                                        .text_size(11)
                                        .font(FontKind::Mono)
                                        .text_color(muted);
                                }
                            } else {
                                ui.text(&metric.value)
                                    .text_size(11)
                                    .font(FontKind::Mono)
                                    .text_color(text)
                                    .truncate();
                            }
                        });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use monitor_collect::Snapshot;
    use monitor_ui::metrics;

    #[test]
    fn paired_rates_render_at_the_same_size() {
        let snapshot = Snapshot {
            disks: vec![monitor_collect::Device {
                id: "disk".into(),
                label: "0".into(),
                metrics: monitor_collect::Disk {
                    read_bytes_per_second: Some(128.0),
                    write_bytes_per_second: Some(128.0),
                    ..Default::default()
                },
            }],
            networks: vec![monitor_collect::Device {
                id: "net".into(),
                label: "0".into(),
                metrics: monitor_collect::Network {
                    download_bytes_per_second: Some(128.0),
                    upload_bytes_per_second: Some(128.0),
                },
            }],
            ..Snapshot::default()
        };
        let settings = Settings {
            cpu: false,
            memory: false,
            disk_busy: false,
            disk_read: true,
            disk_write: true,
            background_opacity: 0,
            ..Settings::default()
        };
        let mut renderer = Renderer::new();
        let frame = renderer
            .frame(metrics::groups(&snapshot, &settings), (420, 300), &settings)
            .unwrap();
        let width = usize::from(frame.width);
        let card_width = (width - 2 * PADDING - GAP) / 2;
        for right in [PADDING + card_width, width - PADDING] {
            // Inspect the number column, past the labels and before the unit column.
            let ink: Vec<_> = frame
                .pixels
                .chunks_exact(width)
                .skip(PADDING + HEADER)
                .map(|row| {
                    row[right - 100..right - 47]
                        .iter()
                        .filter(|pixel| **pixel >> 24 != 0)
                        .count()
                })
                .collect();
            let rates: Vec<_> = ink
                .split(|&count| count == 0)
                .filter(|row| !row.is_empty())
                .collect();
            assert_eq!(rates.len(), 2);
            assert_eq!(rates[0], rates[1]);
        }
    }

    #[test]
    fn card_background_and_readout_opacity_are_independent() {
        let snapshot = Snapshot {
            cpu: monitor_collect::Cpu {
                usage_percent: Some(34.4),
                ..Default::default()
            },
            memory_percent: Some(62.8),
            ..Default::default()
        };
        let mut settings = Settings {
            background_opacity: 0,
            ..Settings::default()
        };
        let mut renderer = Renderer::new();
        let frame = renderer
            .frame(
                metrics::groups(&snapshot, &settings),
                (1440, 900),
                &settings,
            )
            .unwrap();
        assert_eq!(frame.width, 420);
        assert_eq!(frame.pixels[0], 0);
        assert_eq!(frame.pixels[65 * 420 + 100], 0);
        assert!(frame.pixels.contains(&0xffff_c26a));
        assert!(frame.pixels.contains(&0xff7b_b4fa));
        assert!(
            frame
                .pixels
                .iter()
                .any(|pixel| (pixel >> 24) > 0 && (pixel >> 24) < 255)
        );

        settings.background_opacity = 100;
        settings.content_opacity = 0;
        let frame = renderer
            .frame(
                metrics::groups(&snapshot, &settings),
                (1440, 900),
                &settings,
            )
            .unwrap();
        assert_eq!(frame.pixels[0], 0);
        assert_ne!(frame.pixels[65 * 420 + 100], frame.pixels[65 * 420 + 10]);
        assert!(!frame.pixels.contains(&0xffff_c26a));
        assert!(!frame.pixels.contains(&0xff7b_b4fa));
    }

    #[test]
    fn grid_uses_extra_columns_before_limiting_visible_cards() {
        let groups = || {
            (0..12)
                .map(|index| Group {
                    kind: Kind::Cpu,
                    label: format!("CPU {index}"),
                    rows: Vec::new(),
                })
                .collect()
        };
        let wide = Grid::new(groups(), (900, 500));
        assert_eq!(wide.columns, 4);
        assert_eq!(wide.hidden, 0);
        let narrow = Grid::new(groups(), (350, 450));
        assert_eq!(narrow.columns, 1);
        assert_eq!(narrow.size.0, 350);
        assert!(narrow.size.1 <= 450);
        assert_eq!(narrow.groups.len() + narrow.hidden, 12);
        assert!(narrow.hidden > 0);
    }
}
