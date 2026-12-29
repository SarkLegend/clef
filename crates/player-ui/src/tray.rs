use player_core::PlaybackState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Show,
    ToggleWindow,
    TogglePlayback,
    Previous,
    Next,
    Quit,
}

pub(crate) fn format_tooltip(playback: PlaybackState, title: Option<&str>) -> String {
    if matches!(playback, PlaybackState::Playing | PlaybackState::Paused)
        && let Some(title) = crate::library::non_empty(title)
    {
        format!("Clef \u{2014} {title}")
    } else {
        "Clef".to_owned()
    }
}

pub(crate) fn encode_tip_utf16(text: &str) -> [u16; 128] {
    const MAX_UNITS: usize = 127;
    let mut buffer = [0_u16; 128];
    let total_units: usize = text.chars().map(char::len_utf16).sum();
    let limit = if total_units > MAX_UNITS {
        MAX_UNITS - 1
    } else {
        MAX_UNITS
    };
    let mut len = 0;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if len + width > limit {
            break;
        }
        len += ch.encode_utf16(&mut buffer[len..]).len();
    }
    if total_units > MAX_UNITS {
        buffer[len] = 0x2026;
    }
    buffer
}

#[cfg(windows)]
mod platform {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicIsize, Ordering},
            mpsc,
        },
        thread,
    };

    use iced::{Task, futures::channel::mpsc as futures_mpsc};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
            DeleteObject,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CW_USEDEFAULT, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
                DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
                GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW, HICON, ICONINFO,
                IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, MF_SEPARATOR, MF_STRING, MSG,
                PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
                SetForegroundWindow, SetWindowLongPtrW, TPM_NONOTIFY, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
                WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
            },
        },
    };

    use super::{Action, encode_tip_utf16};
    use crate::{Message, icons};

    const TRAY_CALLBACK: u32 = WM_APP + 1;
    const WM_TRAY_UPDATE_TIP: u32 = WM_APP + 2;
    const TRAY_ID: u32 = 1;
    const CMD_TOGGLE_WINDOW: u32 = 1;
    const CMD_TOGGLE_PLAY: u32 = 2;
    const CMD_PREVIOUS: u32 = 3;
    const CMD_NEXT: u32 = 4;
    const CMD_QUIT: u32 = 5;

    struct TrayState {
        sender: futures_mpsc::UnboundedSender<Action>,
        playing: Arc<AtomicBool>,
        hidden: Arc<AtomicBool>,
        tooltip: Arc<Mutex<[u16; 128]>>,
        icon: HICON,
        owned_icon: bool,
        taskbar_created: u32,
    }

    pub struct Bridge {
        hwnd: Arc<AtomicIsize>,
        playing: Arc<AtomicBool>,
        hidden: Arc<AtomicBool>,
        tooltip: Arc<Mutex<[u16; 128]>>,
        last_tooltip: String,
        #[cfg(test)]
        pub tooltip_updates: Vec<String>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl Bridge {
        pub fn start() -> (Option<Self>, Task<Message>) {
            let (sender, receiver) = futures_mpsc::unbounded();
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let hwnd = Arc::new(AtomicIsize::new(0));
            let playing = Arc::new(AtomicBool::new(false));
            let hidden = Arc::new(AtomicBool::new(false));
            let tooltip = Arc::new(Mutex::new(encode_tip_utf16("Clef")));

            let thread_hwnd = hwnd.clone();
            let thread_playing = playing.clone();
            let thread_hidden = hidden.clone();
            let thread_tooltip = tooltip.clone();
            let thread = thread::Builder::new()
                .name("clef-tray".into())
                .spawn(move || {
                    run_tray(
                        sender,
                        &thread_hwnd,
                        thread_playing,
                        thread_hidden,
                        thread_tooltip,
                        &ready_tx,
                    );
                })
                .ok();

            if thread.is_none() || ready_rx.recv().unwrap_or(Err(())).is_err() {
                if let Some(handle) = thread {
                    let _ = handle.join();
                }
                return (None, Task::none());
            }

            (
                Some(Self {
                    hwnd,
                    playing,
                    hidden,
                    tooltip,
                    last_tooltip: "Clef".to_owned(),
                    #[cfg(test)]
                    tooltip_updates: Vec::new(),
                    thread,
                }),
                Task::run(receiver, Message::Tray),
            )
        }

        #[cfg(test)]
        pub fn mock() -> Self {
            Self {
                hwnd: Arc::new(AtomicIsize::new(0)),
                playing: Arc::new(AtomicBool::new(false)),
                hidden: Arc::new(AtomicBool::new(false)),
                tooltip: Arc::new(Mutex::new(encode_tip_utf16("Clef"))),
                last_tooltip: "Clef".to_owned(),
                tooltip_updates: Vec::new(),
                thread: None,
            }
        }

        pub fn sync(&mut self, playing: bool, hidden: bool, tooltip: &str) {
            self.playing.store(playing, Ordering::Relaxed);
            self.hidden.store(hidden, Ordering::Relaxed);
            if self.last_tooltip != tooltip {
                tooltip.clone_into(&mut self.last_tooltip);
                #[cfg(test)]
                self.tooltip_updates.push(tooltip.to_owned());
                let encoded = encode_tip_utf16(tooltip);
                *self
                    .tooltip
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = encoded;
                let raw = self.hwnd.load(Ordering::Acquire);
                if raw != 0 {
                    // SAFETY: `raw` is a valid HWND owned by the live tray thread.
                    unsafe {
                        let _ = PostMessageW(raw as HWND, WM_TRAY_UPDATE_TIP, 0, 0);
                    }
                }
            }
        }

        fn shutdown(&mut self) {
            let raw = self.hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                // SAFETY: `raw` is a valid HWND owned by the live tray thread.
                unsafe {
                    let _ = PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
                }
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    impl Drop for Bridge {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn notify_data(hwnd: HWND, icon: HICON, tip: [u16; 128]) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
            hWnd: hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_CALLBACK,
            hIcon: icon,
            szTip: tip,
            ..Default::default()
        }
    }

    fn current_tip(tooltip: &Mutex<[u16; 128]>) -> [u16; 128] {
        *tooltip
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    unsafe fn create_fallback_icon() -> Option<HICON> {
        let side = i32::from(icons::APP_ICON_SIZE);
        let rgba = icons::app_icon_rgba();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
                biWidth: side,
                biHeight: -side, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };
        let mut bits: *mut c_void = null_mut();
        // SAFETY: Valid BITMAPINFO header; bits pointer receives DIB pixel buffer.
        let color_bmp =
            unsafe { CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if color_bmp.is_null() || bits.is_null() {
            if !color_bmp.is_null() {
                unsafe {
                    let _ = DeleteObject(color_bmp);
                }
            }
            return None;
        }
        let pixels = rgba.len() / 4;
        // SAFETY: DIB section is sized for `side * side` 32-bit BGRA pixels.
        let dst = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), pixels * 4) };
        for i in 0..pixels {
            let off = i * 4;
            dst[off] = rgba[off + 2];
            dst[off + 1] = rgba[off + 1];
            dst[off + 2] = rgba[off];
            dst[off + 3] = rgba[off + 3];
        }
        // SAFETY: Creating a blank 1bpp mask bitmap for alpha-blended icon.
        let mask_bmp = unsafe { CreateBitmap(side, side, 1, 1, null()) };
        if mask_bmp.is_null() {
            unsafe {
                let _ = DeleteObject(color_bmp);
            }
            return None;
        }
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        // SAFETY: Both bitmaps are valid and cleaned up immediately after icon creation.
        let icon = unsafe { CreateIconIndirect(&info) };
        unsafe {
            let _ = DeleteObject(color_bmp);
            let _ = DeleteObject(mask_bmp);
        }
        (!icon.is_null()).then_some(icon)
    }

    unsafe fn load_tray_icon(hinstance: *mut c_void) -> (HICON, bool) {
        // Resource ID 1 matches `1 ICON "clef.ico"` emitted by build.rs.
        // SAFETY: Integer resource ID 1 is passed with LR_SHARED.
        let embedded = unsafe {
            LoadImageW(
                hinstance,
                std::ptr::without_provenance(1),
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            )
        };
        if !embedded.is_null() {
            return (embedded, false);
        }
        // SAFETY: Falls back to procedural RGBA icon if no PE resource is linked.
        if let Some(created) = unsafe { create_fallback_icon() } {
            (created, true)
        } else {
            (null_mut(), false)
        }
    }

    fn run_tray(
        sender: futures_mpsc::UnboundedSender<Action>,
        out_hwnd: &AtomicIsize,
        playing: Arc<AtomicBool>,
        hidden: Arc<AtomicBool>,
        tooltip: Arc<Mutex<[u16; 128]>>,
        ready: &mpsc::SyncSender<Result<(), ()>>,
    ) {
        let class_name = wide("ClefTrayWindow");
        let window_name = wide("Clef");
        let taskbar_name = wide("TaskbarCreated");

        // SAFETY: Standard Win32 hidden top-level window setup on a dedicated message-loop thread.
        let (hwnd, icon, owned_icon, taskbar_created) = unsafe {
            let hinstance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            let _ = RegisterClassW(&class);

            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_name.as_ptr(),
                WS_OVERLAPPED,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            );
            if hwnd.is_null() {
                let _ = ready.send(Err(()));
                return;
            }
            let (icon, owned_icon) = load_tray_icon(hinstance);
            let taskbar_created = RegisterWindowMessageW(taskbar_name.as_ptr());
            (hwnd, icon, owned_icon, taskbar_created)
        };

        let state = Box::new(TrayState {
            sender,
            playing,
            hidden,
            tooltip: tooltip.clone(),
            icon,
            owned_icon,
            taskbar_created,
        });
        // SAFETY: Pointer is reclaimed in WM_DESTROY after the window stops receiving messages.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        }

        let nid = notify_data(hwnd, icon, current_tip(&tooltip));
        // SAFETY: `nid` points to a valid initialized NOTIFYICONDATAW struct.
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if added == 0 {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            let _ = ready.send(Err(()));
            return;
        }

        out_hwnd.store(hwnd as isize, Ordering::Release);
        let _ = ready.send(Ok(()));

        let mut msg = MSG::default();
        // SAFETY: Runs standard message pump until WM_DESTROY posts WM_QUIT.
        unsafe {
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&msg);
            }
        }
        out_hwnd.store(0, Ordering::Release);
    }

    unsafe fn show_context_menu(hwnd: HWND, state: &TrayState) {
        // SAFETY: Menu handle is destroyed before returning.
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        let toggle_label = wide(if state.hidden.load(Ordering::Relaxed) {
            "Show Clef"
        } else {
            "Hide to Tray"
        });
        let play_label = wide(if state.playing.load(Ordering::Relaxed) {
            "Pause"
        } else {
            "Play"
        });
        let prev_label = wide("Previous");
        let next_label = wide("Next");
        let quit_label = wide("Quit");

        let mut pt = POINT::default();
        // SAFETY: All wide strings outlive AppendMenuW; menu is destroyed below.
        let chosen = unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TOGGLE_WINDOW as usize,
                toggle_label.as_ptr(),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TOGGLE_PLAY as usize,
                play_label.as_ptr(),
            );
            let _ = AppendMenuW(menu, MF_STRING, CMD_PREVIOUS as usize, prev_label.as_ptr());
            let _ = AppendMenuW(menu, MF_STRING, CMD_NEXT as usize, next_label.as_ptr());
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, quit_label.as_ptr());

            let _ = SetForegroundWindow(hwnd);
            let _ = GetCursorPos(&mut pt);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                hwnd,
                null(),
            );
            let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
            let _ = DestroyMenu(menu);
            u32::try_from(cmd).unwrap_or(0)
        };

        let action = match chosen {
            CMD_TOGGLE_WINDOW => Some(Action::ToggleWindow),
            CMD_TOGGLE_PLAY => Some(Action::TogglePlayback),
            CMD_PREVIOUS => Some(Action::Previous),
            CMD_NEXT => Some(Action::Next),
            CMD_QUIT => Some(Action::Quit),
            _ => None,
        };
        if let Some(action) = action {
            let _ = state.sender.unbounded_send(action);
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: GWLP_USERDATA is either null or the live Box<TrayState> installed by run_tray.
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayState;
        if let Some(state) = unsafe { ptr.as_ref() } {
            if msg == TRAY_CALLBACK {
                #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                let event = (lparam as u32) & 0xffff;
                match event {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        let _ = state.sender.unbounded_send(Action::Show);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => unsafe {
                        show_context_menu(hwnd, state);
                    },
                    _ => {}
                }
                return 0;
            }
            if msg == WM_TRAY_UPDATE_TIP {
                let nid = NOTIFYICONDATAW {
                    cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
                    hWnd: hwnd,
                    uID: TRAY_ID,
                    uFlags: NIF_TIP,
                    szTip: current_tip(&state.tooltip),
                    ..Default::default()
                };
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
                return 0;
            }
            if state.taskbar_created != 0 && msg == state.taskbar_created {
                let nid = notify_data(hwnd, state.icon, current_tip(&state.tooltip));
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
                }
                return 0;
            }
            if msg == WM_CLOSE {
                let nid = notify_data(hwnd, state.icon, current_tip(&state.tooltip));
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    let _ = DestroyWindow(hwnd);
                }
                return 0;
            }
            if msg == WM_DESTROY {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let state = Box::from_raw(ptr);
                    if state.owned_icon && !state.icon.is_null() {
                        let _ = DestroyIcon(state.icon);
                    }
                    PostQuitMessage(0);
                }
                return 0;
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(not(windows))]
mod platform {
    use iced::Task;

    use crate::Message;

    pub struct Bridge {
        last_tooltip: String,
        #[cfg(test)]
        pub tooltip_updates: Vec<String>,
    }

    impl Bridge {
        pub fn start() -> (Option<Self>, Task<Message>) {
            (None, Task::none())
        }

        #[cfg(test)]
        pub fn mock() -> Self {
            Self {
                last_tooltip: "Clef".to_owned(),
                tooltip_updates: Vec::new(),
            }
        }

        pub fn sync(&mut self, _playing: bool, _hidden: bool, tooltip: &str) {
            if self.last_tooltip != tooltip {
                tooltip.clone_into(&mut self.last_tooltip);
                #[cfg(test)]
                self.tooltip_updates.push(tooltip.to_owned());
            }
        }
    }
}

pub use platform::Bridge;
