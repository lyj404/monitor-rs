# 桌面资源监控

使用 Rust 和 CPUI。`monitor-collect` 提供系统指标，`monitor-ui` 负责悬浮窗、托盘和图形设置。首版功能和验收范围见 [REQUIREMENTS.md](REQUIREMENTS.md)。

## 构建与运行

```sh
cargo build --release --workspace
cargo run --release --bin monitor-rs
```

在系统托盘菜单中显示或隐藏悬浮窗、打开设置或退出程序。选择「重置悬浮窗位置」可将悬浮窗移回默认位置并显示。关闭鼠标穿透后，可用鼠标左键拖动悬浮窗。设置与位置分别保存在用户配置目录的 `monitor-rs/settings.json` 和 `monitor-rs/position.json` 中。

- Windows 10 和 Windows 11 可以用普通权限启动悬浮窗和设置。程序通过 Windows 性能计数器和 Win32 API 采集当前账户可读取的指标，速率类指标需要两次采样才会显示。在支持 Intel 封装温度传感器的机器上，在 CPU 设置中开启温度并使用整机视图。如果缺少 [PawnIO 驱动](https://pawnio.eu/)，点击「安装 PawnIO」，启动安装器时 Windows 会请求管理员权限，取消后可继续使用程序。安装完成后程序会重新检测驱动。驱动或读数不可用时，尝试读取固件明确标为 CPU 的 ACPI 热区。没有可用读数时显示「不可用」。如果当前账户无权读取 PawnIO 且需要其读数，可以手动以管理员身份启动程序。
- KDE Plasma X11 需要启用桌面合成以显示背景透明效果。KDE Plasma Wayland 使用 KWin 提供的 `zwlr_layer_shell_v1` 协议。两个会话均使用 KDE 的 StatusNotifierItem 托盘。原生 Wayland 悬浮窗使用首个枚举到的输出。
- Linux 使用内核提供的 GPU 忙碌率。Intel i915 优先读取受系统 perf 权限控制的设备级引擎计数器。设备级计数器不可用时，尝试根据当前用户可读取的 DRM 客户端估算最忙引擎类别的使用率，界面标为「估算」。NVIDIA 通过 `nvidia-smi` 读取。采集失败时悬浮窗显示原因。

## 发布打包

在 GitHub Actions 中手动运行 **Package and Release**，可从该次运行下载 Windows x64 的 ZIP 和安装程序，以及 Linux x64 的 tar.gz 和 DEB。Linux 构建以 Ubuntu 22.04 为基础，DEB 会安装应用菜单入口和图标。

Windows 安装程序根据 Windows 显示语言自动选择简体中文或繁体中文，未匹配的语言使用英语。

推送 `v0.1.0` 这类版本标签会将四个安装包和 `SHA256SUMS` 发布到 GitHub Releases。`v0.1.0-rc.1` 这类标签标记为预发布。普通分支推送不会触发打包工作流。

## 验收

```sh
cargo fmt --all --check
cargo test --workspace
```

在 KDE Plasma X11 和原生 Wayland 会话中分别执行需求文档的桌面验收场景。Windows 专用用例在 Windows 10 和 Windows 11 实机执行。

Windows 构建包含 namazso 发布的 [PawnIO IntelMSR 模块 0.2.12](https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12)。该模块采用 LGPL-2.1-or-later，许可见 [COPYING](crates/monitor-collect/assets/pawnio/COPYING)，源码见 [IntelMSR.p](https://github.com/namazso/PawnIO.Modules/blob/0.2.12/IntelMSR.p)。可以用兼容的签名模块替换 `crates/monitor-collect/assets/pawnio/IntelMSR.bin` 后重新构建。
