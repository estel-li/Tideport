use super::{Transfers, TrayEvent};
use anyhow::{Context, Result, ensure};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    rc::{Rc, Weak},
    sync::mpsc::{Sender, SyncSender, sync_channel},
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const RETRY: usize = 1;

// GPUI already pumps the UI thread's Win32 message queue. A hidden top-level
// window also receives TaskbarCreated when Explorer restarts. The weak handle
// avoids passing Rust pointers through window messages or holding a RefCell
// borrow across the nested event loop in TrackPopupMenu.
thread_local! {
    static CURRENT: RefCell<Weak<State>> = const { RefCell::new(Weak::new()) };
}

struct State {
    hwnd: HWND,
    icon: HICON,
    created: u32,
    transfers: Cell<Transfers>,
    sender: Sender<TrayEvent>,
    notices: SyncSender<String>,
}

pub(super) struct Item(Rc<State>);

impl Item {
    pub(super) fn new(sender: Sender<TrayEvent>) -> Result<Self> {
        ensure!(CURRENT.with_borrow(Weak::upgrade).is_none(), "托盘已创建");
        let (notices, messages) = sync_channel::<String>(4);
        // SAFETY: The class name is static, the callback has the required ABI,
        // and resource 1 is the executable's shared icon from assets/windows.rc.
        let (hwnd, icon, created) = unsafe {
            let module = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(dispatch),
                hInstance: module,
                lpszClassName: w!("Tideport.Tray"),
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
                "无法注册托盘窗口"
            );
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let icon = LoadIconW(module, std::ptr::without_provenance(1));
            ensure!(!icon.is_null() && created != 0, "无法加载托盘图标");
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!("Tideport"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            ensure!(!hwnd.is_null(), "无法创建托盘窗口");
            (hwnd, icon, created)
        };
        let state = Rc::new(State {
            hwnd,
            icon,
            created,
            transfers: Cell::default(),
            sender,
            notices,
        });
        ensure!(state.add(), "无法添加托盘图标");
        let id = hwnd as usize;
        std::thread::Builder::new()
            .name("tideport-notifications".into())
            .spawn(move || {
                for message in messages {
                    balloon(id as HWND, &message);
                }
            })
            .context("无法启动系统通知")?;
        CURRENT.set(Rc::downgrade(&state));
        Ok(Self(state))
    }

    pub(super) fn update(&self, transfers: Transfers) {
        self.0.transfers.set(transfers);
        let data = self.0.data();
        // SAFETY: The Shell copies the stack-allocated data during the call.
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn wide<const N: usize>(text: &str) -> [u16; N] {
    let mut buf = [0; N];
    for (dest, unit) in buf.iter_mut().take(N - 1).zip(text.encode_utf16()) {
        *dest = unit;
    }
    buf
}

impl State {
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            uFlags: NIF_ICON | NIF_TIP | NIF_SHOWTIP | NIF_MESSAGE,
            hIcon: self.icon,
            uCallbackMessage: CALLBACK,
            szTip: wide(&format!(
                "汐港 Tideport\n{}",
                self.transfers.get().summary()
            )),
            ..identity(self.hwnd)
        }
    }

    fn add(&self) -> bool {
        let mut data = self.data();
        // SAFETY: Both calls copy the structure synchronously. The shared icon
        // and the hidden HWND remain valid throughout this object's lifetime.
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                return false;
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
        true
    }

    fn menu(&self) -> Option<TrayEvent> {
        let label: [u16; 128] = wide(&self.transfers.get().summary());
        // SAFETY: Each string is NUL-terminated and lives until AppendMenuW
        // copies it. The popup belongs to this call, including on dismissal.
        let command = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            AppendMenuW(menu, MF_GRAYED | MF_STRING, 0, label.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 1, w!("显示汐港"));
            AppendMenuW(menu, MF_STRING, 2, w!("查看下载任务"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 3, w!("退出汐港"));
            let mut point = POINT::default();
            GetCursorPos(&mut point);
            SetForegroundWindow(self.hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                point.x,
                point.y,
                0,
                self.hwnd,
                null(),
            );
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            command
        };
        match command {
            1 => Some(TrayEvent::Show),
            2 => Some(TrayEvent::Tasks),
            3 => Some(TrayEvent::Quit),
            _ => None,
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // SAFETY: State is !Send and is destroyed on its creating UI thread.
        // DestroyWindow also cancels any pending Explorer retry timer.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &identity(self.hwnd));
            DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn dispatch(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(state) = CURRENT
        .with_borrow(Weak::upgrade)
        .filter(|s| s.hwnd == hwnd)
    {
        if message == CALLBACK {
            // Version 4 stores the event in LOWORD(lParam) and the icon ID in
            // HIWORD. Older Shell versions send raw mouse messages instead.
            let event = match (lp as u32) & 0xffff {
                NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => Some(TrayEvent::Show),
                WM_LBUTTONUP if lp == WM_LBUTTONUP as isize => Some(TrayEvent::Show),
                WM_CONTEXTMENU => state.menu(),
                WM_RBUTTONUP if lp == WM_RBUTTONUP as isize => state.menu(),
                _ => None,
            };
            if let Some(event) = event {
                let _ = state.sender.send(event);
            }
            return 0;
        }
        if message == state.created || (message == WM_TIMER && wp == RETRY) {
            // Explorer can broadcast TaskbarCreated before accepting icons.
            // SAFETY: The timer is attached to this live window, without callbacks.
            unsafe {
                if state.add() {
                    KillTimer(hwnd, RETRY);
                } else {
                    SetTimer(hwnd, RETRY, 2000, None);
                }
            }
            return 0;
        }
    }
    // SAFETY: Forward the original parameters for unhandled window messages.
    unsafe { DefWindowProcW(hwnd, message, wp, lp) }
}

pub fn notify(message: &str) {
    if let Some(state) = CURRENT.with_borrow(Weak::upgrade) {
        let _ = state.notices.try_send(message.to_owned());
    }
}

fn balloon(hwnd: HWND, message: &str) {
    let data = NOTIFYICONDATAW {
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
        szInfoTitle: wide("汐港 Tideport"),
        szInfo: wide(message),
        ..identity(hwnd)
    };
    // SAFETY: The HWND is opaque. Ignore pending notifications on shutdown.
    unsafe {
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd, &mut owner);
        if owner == std::process::id() {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

fn handle(window: &gpui::Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

pub fn hide(window: &gpui::Window, _: &gpui::App) {
    if let Some(hwnd) = handle(window) {
        // SAFETY: Post to the owning UI queue to avoid re-entering WM_CLOSE.
        unsafe {
            ShowWindowAsync(hwnd, SW_HIDE);
        }
    }
}

pub fn show(window: &gpui::Window, _: &gpui::App) {
    if let Some(hwnd) = handle(window) {
        // SAFETY: The borrowed GPUI window owns this handle.
        unsafe {
            ShowWindowAsync(hwnd, SW_SHOW);
        }
    }
    window.activate_window();
}
