use crate::terminal::SessionStatus;
use crate::theme;
use allterm_core::store::Profile;
use gpui::{
    canvas, div, prelude::*, px, Bounds, Context, FocusHandle, KeyDownEvent, MouseButton,
    Pixels, SharedString, Window,
};

#[cfg(windows)]
mod win_rdp {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;
    use windows::core::{BSTR, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Com::{
        CoInitializeEx, IDispatch, COINIT_APARTMENTTHREADED, DISPATCH_METHOD,
        DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
    use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_I4};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, MoveWindow, ShowWindow, SW_HIDE, SW_SHOW, WS_CHILD,
        WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_VISIBLE,
    };

    const MSTSC_CLSID: &str = "{7cacbd7b-0d99-468f-ac33-22e495c0afe5}";

    static ATL_INIT: OnceLock<Result<(), String>> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn ensure_atl() -> Result<(), String> {
        ATL_INIT
            .get_or_init(|| unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let atl_name = wide("atl.dll");
                let hmod = LoadLibraryW(PCWSTR(atl_name.as_ptr()))
                    .map_err(|e| format!("加载 atl.dll 失败：{e}"))?;
                type AtlAxWinInitFn = unsafe extern "system" fn() -> i32;
                type AtlAxGetControlFn =
                    unsafe extern "system" fn(HWND, *mut *mut std::ffi::c_void) -> HRESULT;
                let init_proc = GetProcAddress(hmod, windows::core::s!("AtlAxWinInit"))
                    .ok_or("找不到 AtlAxWinInit")?;
                let init: AtlAxWinInitFn = std::mem::transmute(init_proc);
                if init() == 0 {
                    return Err("AtlAxWinInit 初始化失败".into());
                }
                let _get_ctrl = GetProcAddress(hmod, windows::core::s!("AtlAxGetControl"))
                    .ok_or("找不到 AtlAxGetControl")?;
                let _: AtlAxGetControlFn = std::mem::transmute(_get_ctrl);
                Ok(())
            })
            .clone()
    }

    pub fn parent_hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(w) => Some(HWND(w.hwnd.get() as *mut std::ffi::c_void)),
            _ => None,
        }
    }

    unsafe fn get_control_dispatch(host_hwnd: HWND) -> Result<IDispatch, String> {
        let atl_name = wide("atl.dll");
        let hmod = LoadLibraryW(PCWSTR(atl_name.as_ptr()))
            .map_err(|e| format!("加载 atl.dll 失败：{e}"))?;
        type AtlAxGetControlFn =
            unsafe extern "system" fn(HWND, *mut *mut std::ffi::c_void) -> HRESULT;
        let proc = GetProcAddress(hmod, windows::core::s!("AtlAxGetControl"))
            .ok_or("找不到 AtlAxGetControl")?;
        let get_ctrl: AtlAxGetControlFn = std::mem::transmute(proc);
        let mut unk_raw: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr = get_ctrl(host_hwnd, &mut unk_raw);
        if hr.is_err() || unk_raw.is_null() {
            return Err(format!("获取 RDP ActiveX 控件失败（0x{:08x}）", hr.0 as u32));
        }
        use windows::core::Interface;
        let unk = windows::core::IUnknown::from_raw(unk_raw);
        unk.cast::<IDispatch>()
            .map_err(|e| format!("RDP 控件不支持 IDispatch：{e}"))
    }

    unsafe fn disp_id(disp: &IDispatch, name: &str) -> Result<i32, String> {
        let w = wide(name);
        let mut id = 0_i32;
        let ptr = PCWSTR(w.as_ptr());
        disp.GetIDsOfNames(&windows::core::GUID::zeroed(), &ptr, 1, 0x0400, &mut id)
            .map_err(|e| format!("查找 RDP 属性/方法 {name} 失败：{e}"))?;
        Ok(id)
    }

    unsafe fn put_bstr(disp: &IDispatch, name: &str, val: &str) -> Result<(), String> {
        let id = disp_id(disp, name)?;
        let mut var = VARIANT::default();
        (*var.Anonymous.Anonymous).vt = VT_BSTR;
        (*var.Anonymous.Anonymous).Anonymous.bstrVal = std::mem::ManuallyDrop::new(BSTR::from(val));
        let mut named = DISPID_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: &mut var,
            rgdispidNamedArgs: &mut named,
            cArgs: 1,
            cNamedArgs: 1,
        };
        disp.Invoke(
            id,
            &windows::core::GUID::zeroed(),
            0x0400,
            DISPATCH_PROPERTYPUT,
            &params,
            None,
            None,
            None,
        )
        .map_err(|e| format!("设置 RDP {name} 失败：{e}"))?;
        Ok(())
    }

    unsafe fn put_i4(disp: &IDispatch, name: &str, val: i32) -> Result<(), String> {
        let id = disp_id(disp, name)?;
        let mut var = VARIANT::default();
        (*var.Anonymous.Anonymous).vt = VT_I4;
        (*var.Anonymous.Anonymous).Anonymous.lVal = val;
        let mut named = DISPID_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: &mut var,
            rgdispidNamedArgs: &mut named,
            cArgs: 1,
            cNamedArgs: 1,
        };
        disp.Invoke(
            id,
            &windows::core::GUID::zeroed(),
            0x0400,
            DISPATCH_PROPERTYPUT,
            &params,
            None,
            None,
            None,
        )
        .map_err(|e| format!("设置 RDP {name} 失败：{e}"))?;
        Ok(())
    }

    unsafe fn put_bool(disp: &IDispatch, name: &str, val: bool) -> Result<(), String> {
        let id = disp_id(disp, name)?;
        let mut var = VARIANT::default();
        (*var.Anonymous.Anonymous).vt = VT_BOOL;
        (*var.Anonymous.Anonymous).Anonymous.boolVal =
            windows::Win32::Foundation::VARIANT_BOOL(if val { -1 } else { 0 });
        let mut named = DISPID_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: &mut var,
            rgdispidNamedArgs: &mut named,
            cArgs: 1,
            cNamedArgs: 1,
        };
        disp.Invoke(
            id,
            &windows::core::GUID::zeroed(),
            0x0400,
            DISPATCH_PROPERTYPUT,
            &params,
            None,
            None,
            None,
        )
        .map_err(|e| format!("设置 RDP {name} 失败：{e}"))?;
        Ok(())
    }

    unsafe fn get_dispatch(disp: &IDispatch, name: &str) -> Result<IDispatch, String> {
        let id = disp_id(disp, name)?;
        let params = DISPPARAMS::default();
        let mut out = VARIANT::default();
        disp.Invoke(
            id,
            &windows::core::GUID::zeroed(),
            0x0400,
            DISPATCH_PROPERTYGET,
            &params,
            Some(&mut out),
            None,
            None,
        )
        .map_err(|e| format!("读取 RDP {name} 失败：{e}"))?;
        let pdisp = &(*out.Anonymous.Anonymous).Anonymous.pdispVal;
        pdisp
            .as_ref()
            .cloned()
            .ok_or_else(|| format!("RDP {name} 为空"))
    }

    unsafe fn call_method(disp: &IDispatch, name: &str) -> Result<(), String> {
        let id = disp_id(disp, name)?;
        let params = DISPPARAMS::default();
        disp.Invoke(
            id,
            &windows::core::GUID::zeroed(),
            0x0400,
            DISPATCH_METHOD,
            &params,
            None,
            None,
            None,
        )
        .map_err(|e| format!("调用 RDP {name} 失败：{e}"))?;
        Ok(())
    }

    pub struct NativeRdpHost {
        hwnd: HWND,
        disp: IDispatch,
    }

    impl NativeRdpHost {
        pub fn create(
            parent: HWND,
            host: &str,
            port: u16,
            username: &str,
            password: &str,
            clipboard: bool,
        ) -> Result<Self, String> {
            ensure_atl()?;
            unsafe {
                let class_name = wide("AtlAxWin");
                let title = wide(MSTSC_CLSID);
                let hwnd = CreateWindowExW(
                    Default::default(),
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    0,
                    800,
                    600,
                    Some(parent),
                    None,
                    None,
                    None,
                )
                .map_err(|e| format!("创建原生 RDP 子窗口失败：{e}"))?;

                let disp = get_control_dispatch(hwnd)?;
                put_bstr(&disp, "Server", host)?;
                put_bstr(&disp, "UserName", username)?;
                if let Ok(adv) = get_dispatch(&disp, "AdvancedSettings2") {
                    let _ = put_i4(&adv, "RDPPort", port as i32);
                    let _ = put_bool(&adv, "RedirectClipboard", clipboard);
                    let _ = put_bool(&adv, "EnableCredSspSupport", true);
                    if !password.is_empty() {
                        let _ = put_bstr(&adv, "ClearTextPassword", password);
                    }
                }
                call_method(&disp, "Connect")?;
                let _ = (WPARAM(0), LPARAM(0));
                Ok(Self { hwnd, disp })
            }
        }

        pub fn set_bounds(&self, x: i32, y: i32, w: i32, h: i32, visible: bool) {
            unsafe {
                if visible && w > 0 && h > 0 {
                    let _ = MoveWindow(self.hwnd, x, y, w, h, true);
                    let _ = ShowWindow(self.hwnd, SW_SHOW);
                } else {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
        }
    }

    impl Drop for NativeRdpHost {
        fn drop(&mut self) {
            unsafe {
                let _ = call_method(&self.disp, "Disconnect");
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RdpField {
    Username,
    Password,
}

pub struct RdpPaneView {
    pub session_id: String,
    pub profile: Profile,
    pub status: SessionStatus,
    pub focus_handle: FocusHandle,
    username: String,
    password: String,
    clipboard: bool,
    active_field: RdpField,
    error: Option<String>,
    #[cfg(windows)]
    host: Option<win_rdp::NativeRdpHost>,
}

impl RdpPaneView {
    pub fn new(session_id: String, profile: Profile, cx: &mut Context<Self>) -> Self {
        Self {
            session_id,
            profile,
            status: SessionStatus::Closed,
            focus_handle: cx.focus_handle(),
            username: String::new(),
            password: String::new(),
            clipboard: true,
            active_field: RdpField::Username,
            error: None,
            #[cfg(windows)]
            host: None,
        }
    }

    pub fn close_session(&mut self) {
        #[cfg(windows)]
        {
            self.host = None;
        }
        self.status = SessionStatus::Closed;
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.username.trim().is_empty() {
            self.error = Some("请输入 RDP 用户名".into());
            cx.notify();
            return;
        }
        #[cfg(windows)]
        {
            let Some(parent) = win_rdp::parent_hwnd(window) else {
                self.error = Some("无法获取主窗口 HWND".into());
                cx.notify();
                return;
            };
            match win_rdp::NativeRdpHost::create(
                parent,
                &self.profile.host,
                self.profile.port,
                self.username.trim(),
                &self.password,
                self.clipboard,
            ) {
                Ok(host) => {
                    self.host = Some(host);
                    self.password.clear();
                    self.status = SessionStatus::Connected;
                    self.error = None;
                }
                Err(e) => {
                    self.status = SessionStatus::Error;
                    self.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    pub fn sync_visibility(&self, visible: bool) {
        #[cfg(windows)]
        if let Some(ref host) = self.host {
            if !visible {
                host.set_bounds(0, 0, 0, 0, false);
            }
        }
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.status == SessionStatus::Connected {
            return;
        }
        let ks = &ev.keystroke;
        if ks.key == "tab" {
            self.active_field = match self.active_field {
                RdpField::Username => RdpField::Password,
                _ => RdpField::Username,
            };
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            self.connect(window, cx);
            return;
        }
        let buf = match self.active_field {
            RdpField::Username => &mut self.username,
            RdpField::Password => &mut self.password,
        };
        if ks.key == "backspace" {
            buf.pop();
            cx.notify();
        } else if let Some(ch) = &ks.key_char {
            buf.push_str(ch);
            cx.notify();
        }
    }
}

impl Render for RdpPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().clone();
        let connected = self.status == SessionStatus::Connected;

        div()
            .id(SharedString::from(format!("rdp-{}", self.session_id)))
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg_base())
            .on_key_down(cx.listener(Self::handle_key))
            .when(!connected, |el| {
                let masked = "*".repeat(self.password.chars().count());
                el.items_center().justify_center().child(
                    div()
                        .w(px(360.0))
                        .p(px(18.0))
                        .rounded(px(8.0))
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .text_xs()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(format!(
                                    "原生 RDP 桌面 · {}:{}",
                                    self.profile.host, self.profile.port
                                )),
                        )
                        .child(
                            div()
                                .id("rdp-user")
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(if self.active_field == RdpField::Username {
                                    theme::accent_mint()
                                } else {
                                    theme::border_subtle()
                                })
                                .cursor_pointer()
                                .child(if self.username.is_empty() {
                                    "RDP 用户名（如 Administrator）".into()
                                } else {
                                    self.username.clone()
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.active_field = RdpField::Username;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("rdp-pass")
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(if self.active_field == RdpField::Password {
                                    theme::accent_mint()
                                } else {
                                    theme::border_subtle()
                                })
                                .cursor_pointer()
                                .child(if masked.is_empty() {
                                    "RDP 密码（可留空）".into()
                                } else {
                                    masked
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.active_field = RdpField::Password;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("rdp-clip")
                                .cursor_pointer()
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "[{}] 共享本机剪贴板",
                                    if self.clipboard { "✓" } else { " " }
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.clipboard = !this.clipboard;
                                        cx.notify();
                                    }),
                                ),
                        )
                        .when_some(self.error.clone(), |el, err| {
                            el.child(div().text_color(theme::status_crit()).child(err))
                        })
                        .child(
                            div()
                                .id("rdp-connect")
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(theme::accent_mint())
                                .text_color(theme::bg_base())
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_center()
                                .cursor_pointer()
                                .child("连接原生桌面")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.connect(window, cx);
                                    }),
                                ),
                        ),
                )
            })
            .when(connected, |el| {
                el.child(
                    canvas(
                        move |bounds: Bounds<Pixels>, window, cx| {
                            let scale = window.scale_factor();
                            let x = (f32::from(bounds.origin.x) * scale).round() as i32;
                            let y = (f32::from(bounds.origin.y) * scale).round() as i32;
                            let w = (f32::from(bounds.size.width) * scale).round() as i32;
                            let h = (f32::from(bounds.size.height) * scale).round() as i32;
                            entity.update(cx, |view, _| {
                                #[cfg(windows)]
                                if let Some(ref host) = view.host {
                                    host.set_bounds(x, y, w, h, true);
                                }
                            });
                            bounds
                        },
                        |_, _, _, _| {},
                    )
                    .size_full(),
                )
            })
    }
}
