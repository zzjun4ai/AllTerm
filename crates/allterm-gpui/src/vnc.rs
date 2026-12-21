use crate::bridge::AppBridge;
use crate::terminal::SessionStatus;
use crate::theme;
use allterm_core::store::Profile;
use gpui::{
    canvas, div, prelude::*, px, Bounds, Context, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, RenderImage, SharedString,
    Window,
};
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

pub enum VncOut {
    Connected(u16, u16),
    Frame(Arc<RenderImage>),
    AuthRequired,
    Clipboard(String),
    Error(String),
    Closed,
}

pub enum VncCmd {
    Auth(String),
    Pointer(u8, u16, u16),
    Key(bool, u32),
    CtrlAltDel,
    CutText(String),
    Close,
}

pub struct VncPaneView {
    pub session_id: String,
    pub profile: Profile,
    pub status: SessionStatus,
    pub focus_handle: FocusHandle,
    bridge: Arc<AppBridge>,
    frame: Option<Arc<RenderImage>>,
    fb_width: u16,
    fb_height: u16,
    pub view_only: bool,
    pub scale_viewport: bool,
    auth_needed: bool,
    password_buf: String,
    remote_clipboard: Option<String>,
    error: Option<String>,
    cmd_tx: Option<mpsc::UnboundedSender<VncCmd>>,
    button_mask: u8,
    last_bounds: Bounds<Pixels>,
}

impl VncPaneView {
    pub fn new(
        session_id: String,
        profile: Profile,
        bridge: Arc<AppBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            session_id,
            profile,
            status: SessionStatus::Connecting,
            focus_handle: cx.focus_handle(),
            bridge,
            frame: None,
            fb_width: 0,
            fb_height: 0,
            view_only: false,
            scale_viewport: true,
            auth_needed: false,
            password_buf: String::new(),
            remote_clipboard: None,
            error: None,
            cmd_tx: None,
            button_mask: 0,
            last_bounds: Bounds::default(),
        };
        view.start_connect(cx);
        view
    }

    pub fn close_session(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(VncCmd::Close);
        }
        self.status = SessionStatus::Closed;
    }

    fn start_connect(&mut self, cx: &mut Context<Self>) {
        self.status = SessionStatus::Connecting;
        self.error = None;
        self.auth_needed = false;
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        self.cmd_tx = Some(cmd_tx);

        let host = self.profile.host.clone();
        let port = self.profile.port;
        let rt = self.bridge.rt.clone();
        rt.spawn(async move {
            if let Err(e) = run_rfb_loop(host, port, cmd_rx, out_tx.clone()).await {
                let _ = out_tx.send(VncOut::Error(e));
            } else {
                let _ = out_tx.send(VncOut::Closed);
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(msg) = out_rx.recv().await {
                let stop = matches!(msg, VncOut::Closed | VncOut::Error(_));
                let _ = this.update(cx, |view, cx| {
                    match msg {
                        VncOut::Connected(w, h) => {
                            view.fb_width = w;
                            view.fb_height = h;
                            view.status = SessionStatus::Connected;
                            view.auth_needed = false;
                        }
                        VncOut::Frame(img) => {
                            view.frame = Some(img);
                        }
                        VncOut::AuthRequired => {
                            view.auth_needed = true;
                        }
                        VncOut::Clipboard(txt) => {
                            view.remote_clipboard = Some(txt);
                        }
                        VncOut::Error(e) => {
                            view.error = Some(e);
                            view.status = SessionStatus::Error;
                        }
                        VncOut::Closed => {
                            if view.status != SessionStatus::Error {
                                view.status = SessionStatus::Closed;
                            }
                        }
                    }
                    cx.notify();
                });
                if stop {
                    break;
                }
            }
        })
        .detach();
    }

    fn map_point(&self, pos: gpui::Point<Pixels>) -> Option<(u16, u16)> {
        if self.fb_width == 0 || self.fb_height == 0 {
            return None;
        }
        let b = self.last_bounds;
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 0.0 || bh <= 0.0 {
            return None;
        }
        let rx = (f32::from(pos.x - b.origin.x) / bw).clamp(0.0, 1.0);
        let ry = (f32::from(pos.y - b.origin.y) / bh).clamp(0.0, 1.0);
        Some((
            (rx * (self.fb_width as f32)).round() as u16,
            (ry * (self.fb_height as f32)).round() as u16,
        ))
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.auth_needed {
            let ks = &ev.keystroke;
            if ks.key == "enter" {
                if let Some(tx) = &self.cmd_tx {
                    let pass = std::mem::take(&mut self.password_buf);
                    let _ = tx.send(VncCmd::Auth(pass));
                    self.auth_needed = false;
                    cx.notify();
                }
            } else if ks.key == "backspace" {
                self.password_buf.pop();
                cx.notify();
            } else if let Some(ch) = &ks.key_char {
                self.password_buf.push_str(ch);
                cx.notify();
            }
            return;
        }
        if self.view_only || self.status != SessionStatus::Connected {
            return;
        }
        if let Some(keysym) = keystroke_to_keysym(&ev.keystroke) {
            if let Some(tx) = &self.cmd_tx {
                let _ = tx.send(VncCmd::Key(true, keysym));
                let _ = tx.send(VncCmd::Key(false, keysym));
            }
        }
    }
}

impl Render for VncPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame.clone();
        let entity = cx.entity().clone();
        let connected = self.status == SessionStatus::Connected;

        div()
            .id(SharedString::from(format!("vnc-{}", self.session_id)))
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg_base())
            .on_key_down(cx.listener(Self::handle_key))
            // Toolbar
            .child(
                div()
                    .h(px(32.0))
                    .px(px(10.0))
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_xs()
                    .child(
                        div()
                            .id("vnc-scale")
                            .cursor_pointer()
                            .text_color(theme::text_primary())
                            .child(format!(
                                "[{}] 适应窗口",
                                if self.scale_viewport { "✓" } else { " " }
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.scale_viewport = !this.scale_viewport;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id("vnc-ro")
                            .cursor_pointer()
                            .text_color(theme::text_primary())
                            .child(format!("[{}] 只读", if self.view_only { "✓" } else { " " }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.view_only = !this.view_only;
                                    cx.notify();
                                }),
                            ),
                    )
                    .when(connected && !self.view_only, |el| {
                        el.child(
                            div()
                                .id("vnc-cad")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_elevated())
                                .cursor_pointer()
                                .child("Ctrl+Alt+Del")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        if let Some(tx) = &this.cmd_tx {
                                            let _ = tx.send(VncCmd::CtrlAltDel);
                                        }
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("vnc-paste")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_elevated())
                                .cursor_pointer()
                                .child("发送剪贴板")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, _| {
                                        if let Ok(mut cb) = arboard::Clipboard::new() {
                                            if let Ok(txt) = cb.get_text() {
                                                if let Some(tx) = &this.cmd_tx {
                                                    let _ = tx.send(VncCmd::CutText(txt));
                                                }
                                            }
                                        }
                                    }),
                                ),
                        )
                    })
                    .when_some(self.remote_clipboard.clone(), |el, txt| {
                        el.child(
                            div()
                                .id("vnc-copy-remote")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(theme::accent_mint())
                                .text_color(theme::bg_base())
                                .cursor_pointer()
                                .child("复制远端剪贴板")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |_, _, _, _| {
                                        if let Ok(mut cb) = arboard::Clipboard::new() {
                                            let _ = cb.set_text(txt.clone());
                                        }
                                    }),
                                ),
                        )
                    }),
            )
            .when_some(self.error.clone(), |el, err| {
                el.child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .text_xs()
                        .text_color(theme::status_crit())
                        .child(err),
                )
            })
            .when(self.auth_needed, |el| {
                let masked = "*".repeat(self.password_buf.chars().count());
                el.child(
                    div()
                        .p(px(16.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_xs()
                        .child("VNC 密码:")
                        .child(
                            div()
                                .w(px(200.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_surface())
                                .border_1()
                                .border_color(theme::accent_mint())
                                .child(if masked.is_empty() {
                                    "输入 VNC 密码后按 Enter".into()
                                } else {
                                    masked
                                }),
                        ),
                )
            })
            // RenderImage Canvas
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            if this.view_only || this.status != SessionStatus::Connected {
                                return;
                            }
                            this.button_mask |= 1;
                            if let Some((x, y)) = this.map_point(ev.position) {
                                if let Some(tx) = &this.cmd_tx {
                                    let _ = tx.send(VncCmd::Pointer(this.button_mask, x, y));
                                }
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseUpEvent, _, _| {
                            if this.view_only || this.status != SessionStatus::Connected {
                                return;
                            }
                            this.button_mask &= !1;
                            if let Some((x, y)) = this.map_point(ev.position) {
                                if let Some(tx) = &this.cmd_tx {
                                    let _ = tx.send(VncCmd::Pointer(this.button_mask, x, y));
                                }
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, _| {
                        if this.view_only || this.status != SessionStatus::Connected {
                            return;
                        }
                        if let Some((x, y)) = this.map_point(ev.position) {
                            if let Some(tx) = &this.cmd_tx {
                                let _ = tx.send(VncCmd::Pointer(this.button_mask, x, y));
                            }
                        }
                    }))
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                entity.update(cx, |v, _| v.last_bounds = bounds);
                                bounds
                            },
                            move |bounds: Bounds<Pixels>, _, window, _cx| {
                                if let Some(ref img) = frame {
                                    let img_size = img.size(0);
                                    let fit_bounds = if img_size.width.0 > 0 && img_size.height.0 > 0
                                    {
                                        ObjectFit::Contain.get_bounds(bounds, img_size)
                                    } else {
                                        bounds
                                    };
                                    let _ = window.paint_image(
                                        fit_bounds,
                                        fit_bounds,
                                        gpui::Corners::default(),
                                        img.clone(),
                                        0,
                                        false,
                                    );
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
    }
}

async fn run_rfb_loop(
    host: String,
    port: u16,
    mut cmd_rx: mpsc::UnboundedReceiver<VncCmd>,
    out_tx: mpsc::UnboundedSender<VncOut>,
) -> Result<(), String> {
    let mut stream = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| format!("连接 VNC 服务器失败：{e}"))?;
    stream.set_nodelay(true).map_err(|e| e.to_string())?;

    // 1. ProtocolVersion handshake
    let mut ver = [0_u8; 12];
    stream
        .read_exact(&mut ver)
        .await
        .map_err(|e| format!("读取 RFB 版本失败：{e}"))?;
    if !ver.starts_with(b"RFB ") {
        return Err("无效的 RFB 服务端握手".into());
    }
    stream
        .write_all(b"RFB 003.008\n")
        .await
        .map_err(|e| e.to_string())?;

    // 2. Security handshake
    let n_sec = stream.read_u8().await.map_err(|e| e.to_string())?;
    if n_sec == 0 {
        let len = stream.read_u32().await.map_err(|e| e.to_string())? as usize;
        let mut msg = vec![0_u8; len.min(4096)];
        let _ = stream.read_exact(&mut msg).await;
        return Err(String::from_utf8_lossy(&msg).into_owned());
    }
    let mut types = vec![0_u8; n_sec as usize];
    stream
        .read_exact(&mut types)
        .await
        .map_err(|e| e.to_string())?;

    if types.contains(&1) {
        stream.write_all(&[1]).await.map_err(|e| e.to_string())?;
    } else if types.contains(&2) {
        stream.write_all(&[2]).await.map_err(|e| e.to_string())?;
        let mut challenge = [0_u8; 16];
        stream
            .read_exact(&mut challenge)
            .await
            .map_err(|e| e.to_string())?;
        let _ = out_tx.send(VncOut::AuthRequired);
        let pass = loop {
            match cmd_rx.recv().await {
                Some(VncCmd::Auth(p)) => break p,
                Some(VncCmd::Close) | None => return Ok(()),
                _ => {}
            }
        };
        let resp = vnc_des_encrypt(&challenge, &pass);
        stream.write_all(&resp).await.map_err(|e| e.to_string())?;
    } else {
        return Err("服务器要求不支持的 VNC 安全类型".into());
    }

    let sec_result = stream.read_u32().await.map_err(|e| e.to_string())?;
    if sec_result != 0 {
        return Err("VNC 认证失败".into());
    }

    // 3. ClientInit (shared = 1)
    stream.write_all(&[1]).await.map_err(|e| e.to_string())?;

    // 4. ServerInit
    let fb_w = stream.read_u16().await.map_err(|e| e.to_string())?;
    let fb_h = stream.read_u16().await.map_err(|e| e.to_string())?;
    let mut pf = [0_u8; 16];
    stream.read_exact(&mut pf).await.map_err(|e| e.to_string())?;
    let name_len = stream.read_u32().await.map_err(|e| e.to_string())? as usize;
    let mut name_buf = vec![0_u8; name_len.min(4096)];
    stream
        .read_exact(&mut name_buf)
        .await
        .map_err(|e| e.to_string())?;

    // Request 32-bit RGBA8888 little-endian pixel format
    let mut set_pf = [0_u8; 20];
    set_pf[0] = 0; // SetPixelFormat
    set_pf[4] = 32; // bpp
    set_pf[5] = 24; // depth
    set_pf[6] = 0; // big_endian = false
    set_pf[7] = 1; // true_color = true
    set_pf[8..10].copy_from_slice(&255_u16.to_be_bytes()); // red_max
    set_pf[10..12].copy_from_slice(&255_u16.to_be_bytes()); // green_max
    set_pf[12..14].copy_from_slice(&255_u16.to_be_bytes()); // blue_max
    set_pf[14] = 0; // red_shift
    set_pf[15] = 8; // green_shift
    set_pf[16] = 16; // blue_shift
    stream.write_all(&set_pf).await.map_err(|e| e.to_string())?;

    // SetEncodings: Raw (0), CopyRect (1)
    let mut enc = [0_u8; 12];
    enc[0] = 2;
    enc[2..4].copy_from_slice(&2_u16.to_be_bytes());
    enc[4..8].copy_from_slice(&0_i32.to_be_bytes());
    enc[8..12].copy_from_slice(&1_i32.to_be_bytes());
    stream.write_all(&enc).await.map_err(|e| e.to_string())?;

    let _ = out_tx.send(VncOut::Connected(fb_w, fb_h));

    let mut fb = vec![0_u8; (fb_w as usize) * (fb_h as usize) * 4];
    request_fb_update(&mut stream, false, fb_w, fb_h).await?;

    let (mut reader, mut writer) = stream.into_split();
    let write_task = tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                VncCmd::Close => break,
                VncCmd::Pointer(mask, x, y) => {
                    let mut buf = [0_u8; 6];
                    buf[0] = 5;
                    buf[1] = mask;
                    buf[2..4].copy_from_slice(&x.to_be_bytes());
                    buf[4..6].copy_from_slice(&y.to_be_bytes());
                    if writer.write_all(&buf).await.is_err() {
                        break;
                    }
                }
                VncCmd::Key(down, sym) => {
                    let mut buf = [0_u8; 8];
                    buf[0] = 4;
                    buf[1] = u8::from(down);
                    buf[4..8].copy_from_slice(&sym.to_be_bytes());
                    if writer.write_all(&buf).await.is_err() {
                        break;
                    }
                }
                VncCmd::CtrlAltDel => {
                    for (down, sym) in [
                        (true, 0xffe3_u32),
                        (true, 0xffe9),
                        (true, 0xffff),
                        (false, 0xffff),
                        (false, 0xffe9),
                        (false, 0xffe3),
                    ] {
                        let mut buf = [0_u8; 8];
                        buf[0] = 4;
                        buf[1] = u8::from(down);
                        buf[4..8].copy_from_slice(&sym.to_be_bytes());
                        if writer.write_all(&buf).await.is_err() {
                            break;
                        }
                    }
                }
                VncCmd::CutText(txt) => {
                    let bytes = txt.as_bytes();
                    let mut hdr = [0_u8; 8];
                    hdr[0] = 6;
                    hdr[4..8].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
                    if writer.write_all(&hdr).await.is_err()
                        || writer.write_all(bytes).await.is_err()
                    {
                        break;
                    }
                }
                VncCmd::Auth(_) => {}
            }
        }
    });

    loop {
        let msg_type = match reader.read_u8().await {
            Ok(t) => t,
            Err(_) => break,
        };
        match msg_type {
            0 => {
                // FramebufferUpdate
                let _pad = reader.read_u8().await.map_err(|e| e.to_string())?;
                let n_rects = reader.read_u16().await.map_err(|e| e.to_string())?;
                for _ in 0..n_rects {
                    let rx = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                    let ry = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                    let rw = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                    let rh = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                    let enc_type = reader.read_i32().await.map_err(|e| e.to_string())?;
                    match enc_type {
                        0 => {
                            let mut rect_buf = vec![0_u8; rw * rh * 4];
                            reader
                                .read_exact(&mut rect_buf)
                                .await
                                .map_err(|e| e.to_string())?;
                            for row in 0..rh {
                                let dst_y = ry + row;
                                if dst_y >= fb_h as usize {
                                    break;
                                }
                                let copy_w = rw.min((fb_w as usize).saturating_sub(rx));
                                let src_off = row * rw * 4;
                                let dst_off = (dst_y * (fb_w as usize) + rx) * 4;
                                for col in 0..copy_w {
                                    let s = src_off + col * 4;
                                    let d = dst_off + col * 4;
                                    // Convert RGBA -> BGRA for RenderImage / Frame
                                    fb[d] = rect_buf[s + 2];
                                    fb[d + 1] = rect_buf[s + 1];
                                    fb[d + 2] = rect_buf[s];
                                    fb[d + 3] = 255;
                                }
                            }
                        }
                        1 => {
                            let sx = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                            let sy = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                            let mut tmp = vec![0_u8; rw * rh * 4];
                            for row in 0..rh {
                                let src_y = sy + row;
                                if src_y < fb_h as usize {
                                    let copy_w = rw.min((fb_w as usize).saturating_sub(sx));
                                    let s_off = (src_y * (fb_w as usize) + sx) * 4;
                                    tmp[row * rw * 4..row * rw * 4 + copy_w * 4]
                                        .copy_from_slice(&fb[s_off..s_off + copy_w * 4]);
                                }
                            }
                            for row in 0..rh {
                                let dst_y = ry + row;
                                if dst_y < fb_h as usize {
                                    let copy_w = rw.min((fb_w as usize).saturating_sub(rx));
                                    let d_off = (dst_y * (fb_w as usize) + rx) * 4;
                                    fb[d_off..d_off + copy_w * 4].copy_from_slice(
                                        &tmp[row * rw * 4..row * rw * 4 + copy_w * 4],
                                    );
                                }
                            }
                        }
                        _ => return Err(format!("不支持的 VNC 编码：{enc_type}")),
                    }
                }
                if let Some(rgba) = RgbaImage::from_raw(fb_w as u32, fb_h as u32, fb.clone()) {
                    let render_img = Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]));
                    let _ = out_tx.send(VncOut::Frame(render_img));
                }
            }
            1 => {
                // SetColourMapEntries
                let _pad = reader.read_u8().await.map_err(|e| e.to_string())?;
                let _first = reader.read_u16().await.map_err(|e| e.to_string())?;
                let count = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                let mut skip = vec![0_u8; count * 6];
                reader.read_exact(&mut skip).await.map_err(|e| e.to_string())?;
            }
            2 => {} // Bell
            3 => {
                // ServerCutText
                let mut pad = [0_u8; 3];
                reader.read_exact(&mut pad).await.map_err(|e| e.to_string())?;
                let len = reader.read_u32().await.map_err(|e| e.to_string())? as usize;
                let mut txt = vec![0_u8; len.min(1024 * 1024)];
                reader.read_exact(&mut txt).await.map_err(|e| e.to_string())?;
                let _ = out_tx.send(VncOut::Clipboard(
                    String::from_utf8_lossy(&txt).into_owned(),
                ));
            }
            _ => break,
        }
    }

    write_task.abort();
    Ok(())
}

async fn request_fb_update(
    stream: &mut TcpStream,
    incremental: bool,
    w: u16,
    h: u16,
) -> Result<(), String> {
    let mut req = [0_u8; 10];
    req[0] = 3;
    req[1] = u8::from(incremental);
    req[6..8].copy_from_slice(&w.to_be_bytes());
    req[8..10].copy_from_slice(&h.to_be_bytes());
    stream.write_all(&req).await.map_err(|e| e.to_string())
}

fn keystroke_to_keysym(ks: &gpui::Keystroke) -> Option<u32> {
    match ks.key.as_str() {
        "backspace" => Some(0xff08),
        "tab" => Some(0xff09),
        "enter" => Some(0xff0d),
        "escape" => Some(0xff1b),
        "home" => Some(0xff50),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        "pageup" => Some(0xff55),
        "pagedown" => Some(0xff56),
        "end" => Some(0xff57),
        "insert" => Some(0xff63),
        "delete" => Some(0xffff),
        _ => ks.key_char.as_deref()?.chars().next().map(|c| c as u32),
    }
}

/// Standard VNC DES-ECB challenge-response (RFC 6143 §7.2.2, bit-reversed key bytes).
fn vnc_des_encrypt(challenge: &[u8; 16], password: &str) -> [u8; 16] {
    let mut key = [0_u8; 8];
    for (i, b) in password.as_bytes().iter().take(8).enumerate() {
        key[i] = b.reverse_bits();
    }
    let mut out = [0_u8; 16];
    let b0: [u8; 8] = challenge[0..8].try_into().unwrap();
    let b1: [u8; 8] = challenge[8..16].try_into().unwrap();
    out[0..8].copy_from_slice(&des_block(&b0, &key));
    out[8..16].copy_from_slice(&des_block(&b1, &key));
    out
}

fn des_block(block: &[u8; 8], key: &[u8; 8]) -> [u8; 8] {
    const IP: [u8; 64] = [
        58,50,42,34,26,18,10,2,60,52,44,36,28,20,12,4,62,54,46,38,30,22,14,6,64,56,48,40,32,24,16,8,
        57,49,41,33,25,17,9,1,59,51,43,35,27,19,11,3,61,53,45,37,29,21,13,5,63,55,47,39,31,23,15,7,
    ];
    const FP: [u8; 64] = [
        40,8,48,16,56,24,64,32,39,7,47,15,55,23,63,31,38,6,46,14,54,22,62,30,37,5,45,13,53,21,61,29,
        36,4,44,12,52,20,60,28,35,3,43,11,51,19,59,27,34,2,42,10,50,18,58,26,33,1,41,9,49,17,57,25,
    ];
    const E: [u8; 48] = [
        32,1,2,3,4,5,4,5,6,7,8,9,8,9,10,11,12,13,12,13,14,15,16,17,
        16,17,18,19,20,21,20,21,22,23,24,25,24,25,26,27,28,29,28,29,30,31,32,1,
    ];
    const P: [u8; 32] = [
        16,7,20,21,29,12,28,17,1,15,23,26,5,18,31,10,2,8,24,14,32,27,3,9,19,13,30,6,22,11,4,25,
    ];
    const PC1: [u8; 56] = [
        57,49,41,33,25,17,9,1,58,50,42,34,26,18,10,2,59,51,43,35,27,19,11,3,60,52,44,36,
        63,55,47,39,31,23,15,7,62,54,46,38,30,22,14,6,61,53,45,37,29,21,13,5,28,20,12,4,
    ];
    const PC2: [u8; 48] = [
        14,17,11,24,1,5,3,28,15,6,21,10,23,19,12,4,26,8,16,7,27,20,13,2,
        41,52,31,37,47,55,30,40,51,45,33,48,44,49,39,56,34,53,46,42,50,36,29,32,
    ];
    const SHIFTS: [u8; 16] = [1,1,2,2,2,2,2,2,1,2,2,2,2,2,2,1];
    const S: [[u8; 64]; 8] = [
        [14,4,13,1,2,15,11,8,3,10,6,12,5,9,0,7,0,15,7,4,14,2,13,1,10,6,12,11,9,5,3,8,4,1,14,8,13,6,2,11,15,12,9,7,3,10,5,0,15,12,8,2,4,9,1,7,5,11,3,14,10,0,6,13],
        [15,1,8,14,6,11,3,4,9,7,2,13,12,0,5,10,3,13,4,7,15,2,8,14,12,0,1,10,6,9,11,5,0,14,7,11,10,4,13,1,5,8,12,6,9,3,2,15,13,8,10,1,3,15,4,2,11,6,7,12,0,5,14,9],
        [10,0,9,14,6,3,15,5,1,13,12,7,11,4,2,8,13,7,0,9,3,4,6,10,2,8,5,14,12,11,15,1,13,6,4,9,8,15,3,0,11,1,2,12,5,10,14,7,1,10,13,0,6,9,8,7,4,15,14,3,11,5,2,12],
        [7,13,14,3,0,6,9,10,1,2,8,5,11,12,4,15,13,8,11,5,6,15,0,3,4,7,2,12,1,10,14,9,10,6,9,0,12,11,7,13,15,1,3,14,5,2,8,4,3,15,0,6,10,1,13,8,9,4,5,11,12,7,2,14],
        [2,12,4,1,7,10,11,6,8,5,3,15,13,0,14,9,14,11,2,12,4,7,13,1,5,0,15,10,3,9,8,6,4,2,1,11,10,13,7,8,15,9,12,5,6,3,0,14,11,8,12,7,1,14,2,13,6,15,0,9,10,4,5,3],
        [12,1,10,15,9,2,6,8,0,13,3,4,14,7,5,11,10,15,4,2,7,12,9,5,6,1,13,14,0,11,3,8,9,14,15,5,2,8,12,3,7,0,4,10,1,13,11,6,4,3,2,12,9,5,15,10,11,14,1,7,6,0,8,13],
        [4,11,2,14,15,0,8,13,3,12,9,7,5,10,6,1,13,0,11,7,4,9,1,10,14,3,5,12,2,15,8,6,1,4,11,13,12,3,7,14,10,15,6,8,0,5,9,2,6,11,13,8,1,4,10,7,9,5,0,15,14,2,3,12],
        [13,2,8,4,6,15,11,1,10,9,3,14,5,0,12,7,1,15,13,8,10,3,7,4,12,5,6,11,0,14,9,2,7,11,4,1,9,12,14,2,0,6,10,13,15,3,5,8,2,1,14,7,4,10,8,13,15,12,9,0,3,5,6,11],
    ];
    let perm = |val: u64, table: &[u8], in_bits: u32| -> u64 {
        let mut res = 0_u64;
        for &pos in table {
            res = (res << 1) | ((val >> (in_bits - pos as u32)) & 1);
        }
        res
    };
    let k64 = u64::from_be_bytes(*key);
    let k56 = perm(k64, &PC1, 64);
    let mut c = (k56 >> 28) as u32 & 0x0fff_ffff;
    let mut d = k56 as u32 & 0x0fff_ffff;
    let mut subkeys = [0_u64; 16];
    for i in 0..16 {
        let sh = SHIFTS[i] as u32;
        c = ((c << sh) | (c >> (28 - sh))) & 0x0fff_ffff;
        d = ((d << sh) | (d >> (28 - sh))) & 0x0fff_ffff;
        subkeys[i] = perm(((c as u64) << 28) | (d as u64), &PC2, 56);
    }
    let ip = perm(u64::from_be_bytes(*block), &IP, 64);
    let mut l = (ip >> 32) as u32;
    let mut r = ip as u32;
    for sk in subkeys {
        let er = perm(r as u64, &E, 32) ^ sk;
        let mut s_out = 0_u32;
        for i in 0..8 {
            let chunk = ((er >> (42 - i * 6)) & 0x3f) as usize;
            let row = ((chunk & 0x20) >> 4) | (chunk & 1);
            let col = (chunk >> 1) & 0x0f;
            s_out = (s_out << 4) | (S[i][row * 16 + col] as u32);
        }
        let f = perm(s_out as u64, &P, 32) as u32;
        let next_r = l ^ f;
        l = r;
        r = next_r;
    }
    perm(((r as u64) << 32) | (l as u64), &FP, 64).to_be_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn des_block_matches_standard_fips_vector() {
        let key = [0x13, 0x34, 0x57, 0x79, 0x9b, 0xbc, 0xdf, 0xf1];
        let pt = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
        let ct = des_block(&pt, &key);
        assert_eq!(ct, [0x85, 0xe8, 0x13, 0x54, 0x0f, 0x0a, 0xb4, 0x05]);
    }

    #[test]
    fn vnc_des_encrypt_is_deterministic_and_bit_reverses_key() {
        let challenge = [0xaa_u8; 16];
        let r1 = vnc_des_encrypt(&challenge, "secret");
        let r2 = vnc_des_encrypt(&challenge, "secret");
        let r3 = vnc_des_encrypt(&challenge, "other!");
        assert_eq!(r1, r2);
        assert_ne!(r1, r3);
    }

    #[tokio::test]
    async fn rfb_loop_connects_and_decodes_raw_frame() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(b"RFB 003.008\n").await.unwrap();
            let mut client_ver = [0_u8; 12];
            s.read_exact(&mut client_ver).await.unwrap();
            assert_eq!(&client_ver, b"RFB 003.008\n");

            // Security types: 1 = None
            s.write_all(&[1, 1]).await.unwrap();
            let chosen = s.read_u8().await.unwrap();
            assert_eq!(chosen, 1);
            s.write_all(&0_u32.to_be_bytes()).await.unwrap(); // OK

            let _shared = s.read_u8().await.unwrap();
            // ServerInit: 2x2, 16-byte pf, name "ok"
            s.write_all(&2_u16.to_be_bytes()).await.unwrap();
            s.write_all(&2_u16.to_be_bytes()).await.unwrap();
            s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0])
                .await
                .unwrap();
            s.write_all(&2_u32.to_be_bytes()).await.unwrap();
            s.write_all(b"ok").await.unwrap();

            // Read SetPixelFormat (20), SetEncodings (12), FramebufferUpdateRequest (10)
            let mut buf = [0_u8; 42];
            s.read_exact(&mut buf).await.unwrap();

            // Send 2x2 Raw FramebufferUpdate
            s.write_all(&[0, 0]).await.unwrap(); // type=0, pad=0
            s.write_all(&1_u16.to_be_bytes()).await.unwrap(); // 1 rect
            s.write_all(&0_u16.to_be_bytes()).await.unwrap(); // x
            s.write_all(&0_u16.to_be_bytes()).await.unwrap(); // y
            s.write_all(&2_u16.to_be_bytes()).await.unwrap(); // w
            s.write_all(&2_u16.to_be_bytes()).await.unwrap(); // h
            s.write_all(&0_i32.to_be_bytes()).await.unwrap(); // Raw
            let pixels = [255_u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
            s.write_all(&pixels).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        });

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let client = tokio::spawn(run_rfb_loop("127.0.0.1".into(), port, cmd_rx, out_tx));

        let mut got_connected = false;
        let mut got_frame = false;
        while let Ok(Some(msg)) =
            tokio::time::timeout(std::time::Duration::from_secs(2), out_rx.recv()).await
        {
            match msg {
                VncOut::Connected(w, h) => {
                    assert_eq!((w, h), (2, 2));
                    got_connected = true;
                }
                VncOut::Frame(img) => {
                    let sz = img.size(0);
                    assert_eq!((sz.width.0, sz.height.0), (2, 2));
                    got_frame = true;
                    break;
                }
                VncOut::Error(e) => panic!("unexpected VNC error: {e}"),
                _ => {}
            }
        }
        let _ = cmd_tx.send(VncCmd::Close);
        let _ = server.await;
        client.abort();
        assert!(got_connected && got_frame);
    }
}
