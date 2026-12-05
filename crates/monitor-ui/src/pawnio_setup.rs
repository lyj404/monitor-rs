use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use cpui::Ui;
use monitor_collect::{PawnIoStatus, pawnio_status};

const SETUP_SCRIPT: &str = include_str!("pawnio_install.ps1");

#[derive(Default)]
pub(crate) struct Setup {
    status: Option<PawnIoStatus>,
    pending: Option<Receiver<(InstallResult, PawnIoStatus)>>,
    result: Option<InstallResult>,
}

impl Setup {
    pub(crate) fn show(&mut self, ui: &mut Ui<'_>) {
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok((result, status)) => {
                    self.result = Some(result);
                    self.status = Some(status);
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {
                    ui.text("正在准备安装 PawnIO，请留意 Windows 权限提示。")
                        .text_sm()
                        .muted();
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.result = Some(InstallResult::Failed(None));
                    self.pending = None;
                }
            }
        }

        if let Some(result) = self.result {
            ui.text(result.message()).text_sm().muted();
        }
        match *self.status.get_or_insert_with(pawnio_status) {
            PawnIoStatus::Missing
                if !matches!(
                    self.result,
                    Some(InstallResult::RestartRequired | InstallResult::AlreadyInstalled)
                ) =>
            {
                if ui.button("安装 PawnIO").clicked() {
                    let (sender, receiver) = mpsc::channel();
                    let wake = ui.waker();
                    self.pending = Some(receiver);
                    self.result = None;
                    std::thread::spawn(move || {
                        let result = install();
                        let _ = sender.send((result, pawnio_status()));
                        wake.wake();
                    });
                    ui.text("正在准备安装 PawnIO，请留意 Windows 权限提示。")
                        .text_sm()
                        .muted();
                }
            }
            PawnIoStatus::AccessDenied => {
                ui.text("当前账户无权读取 PawnIO。程序会尝试读取 ACPI CPU 温度。如需 PawnIO 读数，可手动以管理员身份启动程序。")
                    .text_sm()
                    .muted();
            }
            PawnIoStatus::Ready => {
                ui.text("PawnIO 已就绪").text_sm().muted();
            }
            PawnIoStatus::Unavailable => {
                ui.text("PawnIO 已安装，暂时无法读取 CPU 封装温度。")
                    .text_sm()
                    .muted();
            }
            PawnIoStatus::Missing | PawnIoStatus::Unsupported => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallResult {
    Completed,
    RestartRequired,
    AlreadyInstalled,
    DownloadFailed,
    VerificationFailed,
    Cancelled,
    Busy,
    Failed(Option<i32>),
}

impl InstallResult {
    fn from_exit_code(code: Option<i32>) -> Self {
        match code {
            Some(0) => Self::Completed,
            Some(3010) => Self::RestartRequired,
            Some(1223) => Self::Cancelled,
            Some(10001) => Self::DownloadFailed,
            Some(10002) => Self::VerificationFailed,
            Some(10003) => Self::Busy,
            Some(10004) => Self::AlreadyInstalled,
            code => Self::Failed(code),
        }
    }

    fn message(self) -> String {
        let message = match self {
            Self::Completed => "PawnIO 安装完成。",
            Self::RestartRequired => "PawnIO 安装完成，请重启 Windows。",
            Self::AlreadyInstalled => "系统已有 PawnIO 安装记录。",
            Self::DownloadFailed => "PawnIO 下载失败，请检查网络后重试。",
            Self::VerificationFailed => "PawnIO 安装器校验失败，请重试。",
            Self::Cancelled => "已取消 PawnIO 安装。",
            Self::Busy => "另一个窗口正在安装 PawnIO。",
            Self::Failed(Some(code)) => {
                return format!("PawnIO 安装失败（退出代码 {code}）。");
            }
            Self::Failed(None) => "无法启动 PawnIO 安装程序。",
        };
        message.into()
    }
}

fn install() -> InstallResult {
    if pawnio_status() != PawnIoStatus::Missing {
        return InstallResult::AlreadyInstalled;
    }
    let status = (|| {
        let powershell = system_powershell()?;
        let directory = tempfile::tempdir().ok()?;
        Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command", SETUP_SCRIPT])
            .env("MONITOR_RS_PAWNIO_TEMP", directory.path())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status()
            .ok()?
            .code()
    })();
    InstallResult::from_exit_code(status)
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, capacity: u32) -> u32;
}

fn system_powershell() -> Option<PathBuf> {
    let mut buffer = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    Some(
        PathBuf::from(OsString::from_wide(&buffer[..length]))
            .join(r"WindowsPowerShell\v1.0\powershell.exe"),
    )
}

#[cfg(test)]
mod tests {
    use super::InstallResult;

    #[test]
    fn distinguishes_cancellation_and_restart_from_failure() {
        assert_eq!(
            InstallResult::from_exit_code(Some(1223)),
            InstallResult::Cancelled
        );
        assert_eq!(
            InstallResult::from_exit_code(Some(3010)),
            InstallResult::RestartRequired
        );
        assert_eq!(
            InstallResult::from_exit_code(Some(10002)),
            InstallResult::VerificationFailed
        );
        assert_eq!(
            InstallResult::from_exit_code(Some(5)),
            InstallResult::Failed(Some(5))
        );
    }
}
