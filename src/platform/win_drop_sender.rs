use hbb_common::log;
use std::{
    ffi::OsString,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, AtomicIsize, Ordering},
};
use winapi::{
    ctypes::c_void,
    shared::{
        minwindef::{DWORD, FALSE, LPARAM, LRESULT, TRUE, UINT, WPARAM},
        windef::{HFONT, HGDIOBJ, HWND, POINT, RECT, SIZE},
    },
    um::{
        libloaderapi::GetModuleHandleW,
        shellapi::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        wingdi::{
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
            GetDeviceCaps, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY,
            CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, FF_SWISS,
            FW_MEDIUM, FW_SEMIBOLD, LOGPIXELSX, OUT_DEFAULT_PRECIS, RGB, TRANSPARENT,
        },
        winuser::{
            ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DispatchMessageW,
            DrawTextW, FindWindowW, GetAncestor, GetAsyncKeyState, GetClassNameW, GetCursorPos,
            GetDC, GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetMonitorInfoW,
            GetSystemMetrics, GetWindowRect, IsWindowVisible, KillTimer, LoadCursorW,
            MonitorFromPoint, PostMessageW, PtInRect, RegisterClassW, ReleaseDC, SetTimer,
            SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, WindowFromPoint,
            CS_HREDRAW, CS_VREDRAW, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, GA_ROOT,
            GUITHREADINFO, GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE,
            HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, MONITORINFO, MONITOR_DEFAULTTONEAREST, MSG,
            SM_SWAPBUTTON, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
            VK_LBUTTON, VK_RBUTTON, WM_COPYDATA, WM_DESTROY, WM_DROPFILES, WM_ERASEBKGND,
            WM_MOUSEACTIVATE, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_ACCEPTFILES, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
};

const PILL_BASE_WIDTH: i32 = 316;
const PILL_BASE_HEIGHT: i32 = 58;
const PILL_BASE_CORNER_RADIUS: f32 = 14.0;
const SHADOW_BASE_PAD: i32 = 14;
const PILL_BASE_MARGIN: i32 = 24;
const TIMER_ID: usize = 1;
const TIMER_INTERVAL_MS: UINT = 100;
const WM_SYNC_ENABLED: UINT = WM_USER + 41;
const WM_COPYGLOBALDATA: UINT = 0x0049;
const MSGFLT_ALLOW: DWORD = 1;

static ENABLED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);

struct DragWatchState {
    timer_running: bool,
    visible: bool,
    hovered: bool,
    was_down: bool,
    press_pos: POINT,
    press_hwnd: HWND,
    press_root: HWND,
    release_ticks: u8,
    pill_width: i32,
    pill_height: i32,
    shadow_pad: i32,
    dpi_scale: f32,
    font: HFONT,
    brand_font: HFONT,
}

impl DragWatchState {
    fn new() -> Self {
        Self {
            timer_running: false,
            visible: false,
            hovered: false,
            was_down: false,
            press_pos: POINT { x: 0, y: 0 },
            press_hwnd: null_mut(),
            press_root: null_mut(),
            release_ticks: 0,
            pill_width: PILL_BASE_WIDTH,
            pill_height: PILL_BASE_HEIGHT,
            shadow_pad: SHADOW_BASE_PAD,
            dpi_scale: 1.0,
            font: null_mut(),
            brand_font: null_mut(),
        }
    }
}

std::thread_local! {
    static WATCH_STATE: std::cell::RefCell<DragWatchState> =
        std::cell::RefCell::new(DragWatchState::new());
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_ole_drag_capture_class(cls: &str) -> bool {
    matches!(cls, "CLIPBRDWNDCLASS" | "OleMainThreadWndClass")
}

fn is_file_source_window_class(cls: &str) -> bool {
    matches!(
        cls,
        "CabinetWClass"
            | "ExploreWClass"
            | "Progman"
            | "WorkerW"
            | "#32770"
            | "SysListView32"
            | "DirectUIHWND"
            | "SHELLDLL_DefView"
            | "UIItemsView"
            | "Microsoft.UI.Content.DesktopChildSiteBridge"
            | "DesktopWindowXamlSource"
    )
}

unsafe fn window_class_name(hwnd: HWND) -> Option<String> {
    if hwnd.is_null() {
        return None;
    }
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if len <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

unsafe fn current_dpi_scale() -> f32 {
    let hdc = GetDC(null_mut());
    let dpi = if !hdc.is_null() {
        let d = GetDeviceCaps(hdc, LOGPIXELSX);
        ReleaseDC(null_mut(), hdc);
        d
    } else {
        96
    };
    (dpi as f32 / 96.0).clamp(1.0, 3.0)
}

unsafe fn is_primary_mouse_down() -> bool {
    let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
}

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::SeqCst);
    if enabled
        && STARTED
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    {
        std::thread::spawn(run_window_thread);
        return;
    }
    let hwnd = WINDOW_HWND.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_SYNC_ENABLED, enabled as WPARAM, 0);
        }
    }
}

fn run_window_thread() {
    unsafe {
        let scale = current_dpi_scale();
        let pill_w = (PILL_BASE_WIDTH as f32 * scale).round() as i32;
        let pill_h = (PILL_BASE_HEIGHT as f32 * scale).round() as i32;
        let pad = (SHADOW_BASE_PAD as f32 * scale).round() as i32;
        let win_w = pill_w + pad * 2;
        let win_h = pill_h + pad * 2;
        let font_height = -(13.5 * scale).round() as i32;
        let brand_font_height = -(11.5 * scale).round() as i32;

        let hinstance = GetModuleHandleW(null());
        let class_name = to_wide("RustDeskRemoteDropSenderPill");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_ACCEPTFILES,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            win_w,
            win_h,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        );
        if hwnd.is_null() {
            log::warn!(
                "Failed to create remote drop sender pill window: {}",
                std::io::Error::last_os_error()
            );
            STARTED.store(false, Ordering::SeqCst);
            return;
        }

        DragAcceptFiles(hwnd, TRUE);
        ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, null_mut());
        ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, null_mut());
        ChangeWindowMessageFilterEx(hwnd, WM_COPYGLOBALDATA, MSGFLT_ALLOW, null_mut());

        let face = to_wide("Microsoft YaHei UI");
        let font = CreateFontW(
            font_height,
            0,
            0,
            0,
            FW_MEDIUM,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS,
            face.as_ptr(),
        );
        let brand_font = CreateFontW(
            brand_font_height,
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS,
            face.as_ptr(),
        );
        WATCH_STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.pill_width = pill_w;
            st.pill_height = pill_h;
            st.shadow_pad = pad;
            st.dpi_scale = scale;
            st.font = font;
            st.brand_font = brand_font;
        });

        WINDOW_HWND.store(hwnd as isize, Ordering::SeqCst);
        sync_timer(hwnd, ENABLED.load(Ordering::SeqCst));

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        WINDOW_HWND.store(0, Ordering::SeqCst);
        STARTED.store(false, Ordering::SeqCst);
    }
}

unsafe fn sync_timer(hwnd: HWND, enabled: bool) {
    let (start_timer, stop_timer, hide_window) = WATCH_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        if enabled {
            let start = !st.timer_running;
            st.timer_running = true;
            (start, false, false)
        } else {
            let stop = st.timer_running;
            st.timer_running = false;
            let hide = st.visible;
            st.visible = false;
            st.hovered = false;
            st.was_down = false;
            st.press_hwnd = null_mut();
            st.press_root = null_mut();
            st.release_ticks = 0;
            (false, stop, hide)
        }
    });
    if start_timer {
        SetTimer(hwnd, TIMER_ID, TIMER_INTERVAL_MS, None);
    }
    if stop_timer {
        KillTimer(hwnd, TIMER_ID);
    }
    if hide_window {
        ShowWindow(hwnd, SW_HIDE);
    }
}

unsafe fn is_shell_drag_active(
    pill_hwnd: HWND,
    press_pos: POINT,
    cur_pos: POINT,
    press_hwnd: HWND,
    press_root: HWND,
) -> bool {
    if press_hwnd == pill_hwnd || press_root == pill_hwnd {
        return false;
    }

    let mut gti: GUITHREADINFO = zeroed();
    gti.cbSize = size_of::<GUITHREADINFO>() as DWORD;
    if GetGUIThreadInfo(0, &mut gti) != FALSE {
        if (gti.flags
            & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_SYSTEMMENUMODE | GUI_POPUPMENUMODE))
            != 0
        {
            return false;
        }
        if let Some(cls) = window_class_name(gti.hwndCapture) {
            if is_ole_drag_capture_class(&cls) {
                return true;
            }
        }
    }

    for drag_class in ["SysDragImage", "DragWindow"] {
        let wide = to_wide(drag_class);
        let h = FindWindowW(wide.as_ptr(), null());
        if !h.is_null() && IsWindowVisible(h) != FALSE {
            return true;
        }
    }

    let dx = (cur_pos.x - press_pos.x).abs();
    let dy = (cur_pos.y - press_pos.y).abs();
    if dx < 12 && dy < 12 {
        return false;
    }

    for candidate in [press_hwnd, press_root, GetForegroundWindow()] {
        if candidate.is_null() || candidate == pill_hwnd {
            continue;
        }
        if let Some(cls) = window_class_name(candidate) {
            if is_file_source_window_class(&cls) {
                return true;
            }
        }
    }
    false
}

unsafe fn show_pill_near_bottom_right(
    hwnd: HWND,
    pt: POINT,
    pill_w: i32,
    pill_h: i32,
    pad: i32,
    scale: f32,
) {
    let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as DWORD;
    let work = if !monitor.is_null() && GetMonitorInfoW(monitor, &mut mi) != FALSE {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        }
    };
    let margin = (PILL_BASE_MARGIN as f32 * scale).round() as i32;
    let win_w = pill_w + pad * 2;
    let win_h = pill_h + pad * 2;
    let x = work.right - pill_w - margin - pad;
    let y = work.bottom - pill_h - margin - pad;
    render_layered_pill(hwnd, Some(POINT { x, y }));
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        x,
        y,
        win_w,
        win_h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
}

enum TimerAction {
    None,
    Show {
        pos: POINT,
        pill_w: i32,
        pill_h: i32,
        pad: i32,
        scale: f32,
    },
    Hide,
    Repaint,
}

unsafe fn on_timer(hwnd: HWND) {
    if !ENABLED.load(Ordering::SeqCst) {
        sync_timer(hwnd, false);
        return;
    }
    let is_down = is_primary_mouse_down();
    let mut cur_pos: POINT = zeroed();
    GetCursorPos(&mut cur_pos);

    let (was_visible, was_down, press_pos, press_hwnd, press_root, pad) = WATCH_STATE.with(|cell| {
        let st = cell.borrow();
        (
            st.visible,
            st.was_down,
            st.press_pos,
            st.press_hwnd,
            st.press_root,
            st.shadow_pad,
        )
    });

    let mut now_hovered = false;
    if was_visible {
        let mut rect: RECT = zeroed();
        if GetWindowRect(hwnd, &mut rect) != FALSE {
            let card_rect = RECT {
                left: rect.left + pad,
                top: rect.top + pad,
                right: rect.right - pad,
                bottom: rect.bottom - pad,
            };
            now_hovered = PtInRect(&card_rect, cur_pos) != FALSE;
        }
    }

    let (new_press_hwnd, new_press_root) = if is_down && !was_down {
        let ph = WindowFromPoint(cur_pos);
        let pr = if !ph.is_null() {
            GetAncestor(ph, GA_ROOT)
        } else {
            null_mut()
        };
        (ph, pr)
    } else {
        (null_mut(), null_mut())
    };

    let should_show = is_down
        && was_down
        && !was_visible
        && is_shell_drag_active(hwnd, press_pos, cur_pos, press_hwnd, press_root);

    let action = WATCH_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        let mut action = TimerAction::None;
        if st.visible && now_hovered != st.hovered {
            st.hovered = now_hovered;
            action = TimerAction::Repaint;
        }
        if is_down {
            st.release_ticks = 0;
            if !st.was_down {
                st.was_down = true;
                st.press_pos = cur_pos;
                st.press_hwnd = new_press_hwnd;
                st.press_root = new_press_root;
            } else if !st.visible && should_show {
                st.visible = true;
                action = TimerAction::Show {
                    pos: cur_pos,
                    pill_w: st.pill_width,
                    pill_h: st.pill_height,
                    pad: st.shadow_pad,
                    scale: st.dpi_scale,
                };
            }
        } else {
            st.was_down = false;
            st.press_hwnd = null_mut();
            st.press_root = null_mut();
            if st.visible {
                st.release_ticks = st.release_ticks.saturating_add(1);
                if st.release_ticks >= 4 {
                    st.visible = false;
                    st.hovered = false;
                    st.release_ticks = 0;
                    action = TimerAction::Hide;
                }
            }
        }
        action
    });

    match action {
        TimerAction::None => {}
        TimerAction::Show {
            pos,
            pill_w,
            pill_h,
            pad,
            scale,
        } => {
            show_pill_near_bottom_right(hwnd, pos, pill_w, pill_h, pad, scale);
        }
        TimerAction::Hide => {
            ShowWindow(hwnd, SW_HIDE);
        }
        TimerAction::Repaint => {
            render_layered_pill(hwnd, None);
        }
    }
}

unsafe fn on_drop_files(hwnd: HWND, hdrop: HDROP) {
    let count = DragQueryFileW(hdrop, 0xFFFFFFFF, null_mut(), 0);
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        let len = DragQueryFileW(hdrop, i, null_mut(), 0);
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let written = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
        if written > 0 {
            let os = OsString::from_wide(&buf[..written as usize]);
            if let Some(s) = os.to_str() {
                paths.push(s.to_string());
            }
        }
    }
    DragFinish(hdrop);
    let hide_window = WATCH_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        let was_visible = st.visible;
        st.visible = false;
        st.hovered = false;
        st.release_ticks = 0;
        was_visible
    });
    if hide_window {
        ShowWindow(hwnd, SW_HIDE);
    }
    if !paths.is_empty() {
        crate::ui_cm_interface::send_remote_drop_files(0, paths);
    }
}

#[inline]
fn sd_rounded_rect(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

#[inline]
fn aa_coverage(signed_dist: f32) -> f32 {
    (0.5 - signed_dist).clamp(0.0, 1.0)
}

#[inline]
fn blend_over(dst: &mut [f32; 4], src_rgb: [f32; 3], src_a: f32) {
    let a = src_a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    dst[0] = src_rgb[0] * a + dst[0] * inv;
    dst[1] = src_rgb[1] * a + dst[1] * inv;
    dst[2] = src_rgb[2] * a + dst[2] * inv;
    dst[3] = a + dst[3] * inv;
}

/// Renders the drop-sender card, soft shadow, crisp antialiased border, icon badge, and upload
/// glyph into a top-down 32-bit premultiplied BGRA buffer (suitable for `UpdateLayeredWindow`).
fn render_pill_pixels(
    buf: &mut [u8],
    win_w: i32,
    win_h: i32,
    pill_w: i32,
    pill_h: i32,
    pad: i32,
    scale: f32,
    hovered: bool,
) {
    let card_hw = pill_w as f32 * 0.5;
    let card_hh = pill_h as f32 * 0.5;
    let card_cx = pad as f32 + card_hw;
    let card_cy = pad as f32 + card_hh;
    let card_r = (PILL_BASE_CORNER_RADIUS * scale).min(card_hh);

    let border_w = (if hovered { 1.75 } else { 1.25 }) * scale;
    let bg_rgb = if hovered {
        [238.0, 242.0, 255.0]
    } else {
        [255.0, 255.0, 255.0]
    };
    let border_rgb = if hovered {
        [34.0, 62.0, 244.0]
    } else {
        [203.0, 213.0, 225.0]
    };
    let badge_rgb = if hovered {
        [34.0, 62.0, 244.0]
    } else {
        [238.0, 242.0, 255.0]
    };
    let icon_rgb = if hovered {
        [255.0, 255.0, 255.0]
    } else {
        [34.0, 62.0, 244.0]
    };
    let shadow_rgb = [15.0, 23.0, 42.0];

    let badge_size = 36.0 * scale;
    let badge_half = badge_size * 0.5;
    let badge_cx = pad as f32 + 12.0 * scale + badge_half;
    let badge_cy = card_cy;
    let badge_r = 10.0 * scale;
    let stroke_half = 0.9 * scale;

    let shadow_dy = 3.0 * scale;
    let shadow_blur = 5.5 * scale;
    let contact_dy = 1.0 * scale;
    let contact_blur = 2.0 * scale;

    for y in 0..win_h {
        let py = y as f32 + 0.5;
        let row_off = (y * win_w * 4) as usize;
        for x in 0..win_w {
            let px = x as f32 + 0.5;
            let mut pixel = [0.0f32; 4];

            let d_card = sd_rounded_rect(px - card_cx, py - card_cy, card_hw, card_hh, card_r);
            if d_card > -1.0 {
                let d_amb =
                    sd_rounded_rect(px - card_cx, py - (card_cy + shadow_dy), card_hw, card_hh, card_r)
                        .max(0.0);
                let t_amb = d_amb / shadow_blur;
                let a_amb = 0.16 * (-t_amb * t_amb).exp();

                let d_con =
                    sd_rounded_rect(px - card_cx, py - (card_cy + contact_dy), card_hw, card_hh, card_r)
                        .max(0.0);
                let t_con = d_con / contact_blur;
                let a_con = 0.08 * (-t_con * t_con).exp();

                blend_over(&mut pixel, shadow_rgb, a_amb + a_con);
            }

            let card_cov = aa_coverage(d_card);
            if card_cov > 0.0 {
                blend_over(&mut pixel, border_rgb, card_cov);
                let inner_cov = aa_coverage(d_card + border_w);
                if inner_cov > 0.0 {
                    blend_over(&mut pixel, bg_rgb, inner_cov);
                }

                // Left rounded icon badge and vector upload glyph
                let bdx = px - badge_cx;
                let bdy = py - badge_cy;
                if bdx.abs() <= badge_half + 1.5 && bdy.abs() <= badge_half + 1.5 {
                    let d_badge = sd_rounded_rect(bdx, bdy, badge_half, badge_half, badge_r);
                    let badge_cov = aa_coverage(d_badge);
                    if badge_cov > 0.0 {
                        blend_over(&mut pixel, badge_rgb, badge_cov);
                        let s = scale;
                        let d_shaft = sd_segment(bdx, bdy, 0.0, 2.0 * s, 0.0, -6.0 * s);
                        let d_lhead = sd_segment(bdx, bdy, -3.8 * s, -2.2 * s, 0.0, -6.0 * s);
                        let d_rhead = sd_segment(bdx, bdy, 3.8 * s, -2.2 * s, 0.0, -6.0 * s);
                        let d_lwall = sd_segment(bdx, bdy, -5.8 * s, 2.4 * s, -5.8 * s, 5.6 * s);
                        let d_base = sd_segment(bdx, bdy, -5.8 * s, 5.6 * s, 5.8 * s, 5.6 * s);
                        let d_rwall = sd_segment(bdx, bdy, 5.8 * s, 5.6 * s, 5.8 * s, 2.4 * s);
                        let d_icon = d_shaft
                            .min(d_lhead)
                            .min(d_rhead)
                            .min(d_lwall)
                            .min(d_base)
                            .min(d_rwall)
                            - stroke_half;
                        let icon_cov = aa_coverage(d_icon) * badge_cov;
                        if icon_cov > 0.0 {
                            blend_over(&mut pixel, icon_rgb, icon_cov);
                        }
                    }
                }
            }

            let alpha = (pixel[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            let r = (pixel[0].clamp(0.0, 255.0).round() as u8).min(alpha);
            let g = (pixel[1].clamp(0.0, 255.0).round() as u8).min(alpha);
            let b = (pixel[2].clamp(0.0, 255.0).round() as u8).min(alpha);
            let off = row_off + (x * 4) as usize;
            buf[off] = b;
            buf[off + 1] = g;
            buf[off + 2] = r;
            buf[off + 3] = alpha;
        }
    }
}

unsafe fn render_layered_pill(hwnd: HWND, dst_pos: Option<POINT>) {
    let (pill_w, pill_h, pad, font, brand_font, hovered, scale) = WATCH_STATE.with(|s| {
        let st = s.borrow();
        (
            st.pill_width,
            st.pill_height,
            st.shadow_pad,
            st.font,
            st.brand_font,
            st.hovered,
            st.dpi_scale,
        )
    });
    let win_w = pill_w + pad * 2;
    let win_h = pill_h + pad * 2;
    if win_w <= 0 || win_h <= 0 {
        return;
    }

    let screen_dc = GetDC(null_mut());
    if screen_dc.is_null() {
        return;
    }
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        ReleaseDC(null_mut(), screen_dc);
        return;
    }

    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as DWORD;
    bmi.bmiHeader.biWidth = win_w;
    bmi.bmiHeader.biHeight = -win_h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits: *mut c_void = null_mut();
    let dib = CreateDIBSection(
        mem_dc,
        &bmi,
        DIB_RGB_COLORS as UINT,
        &mut bits,
        null_mut(),
        0,
    );
    if dib.is_null() || bits.is_null() {
        if !dib.is_null() {
            DeleteObject(dib as HGDIOBJ);
        }
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        return;
    }

    let old_bmp = SelectObject(mem_dc, dib as HGDIOBJ);
    let byte_len = (win_w as usize) * (win_h as usize) * 4;
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, byte_len);
    render_pill_pixels(pixels, win_w, win_h, pill_w, pill_h, pad, scale, hovered);

    let beacon_blue = RGB(34, 62, 244);
    let primary_ink = RGB(17, 19, 24);
    let badge_right = pad + (48.0 * scale).round() as i32;
    let text_left = badge_right + (10.0 * scale).round() as i32;
    let text_right = pad + pill_w - (14.0 * scale).round() as i32;
    let brand_top = pad + (9.0 * scale).round() as i32;
    let brand_bottom = pad + (26.0 * scale).round() as i32;
    let label_top = brand_bottom;
    let label_bottom = pad + pill_h - (8.0 * scale).round() as i32;

    SetBkMode(mem_dc, TRANSPARENT as i32);
    let mut brand_rect = RECT {
        left: text_left,
        top: brand_top,
        right: text_right,
        bottom: brand_bottom,
    };
    SetTextColor(mem_dc, beacon_blue);
    let old_brand_font = if !brand_font.is_null() {
        SelectObject(mem_dc, brand_font as HGDIOBJ)
    } else {
        null_mut()
    };
    let brand_wide = to_wide("BeamDesk");
    DrawTextW(
        mem_dc,
        brand_wide.as_ptr(),
        -1,
        &mut brand_rect,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    if !old_brand_font.is_null() {
        SelectObject(mem_dc, old_brand_font);
    }

    let mut label_rect = RECT {
        left: text_left,
        top: label_top,
        right: text_right,
        bottom: label_bottom,
    };
    SetTextColor(mem_dc, primary_ink);
    let old_font = if !font.is_null() {
        SelectObject(mem_dc, font as HGDIOBJ)
    } else {
        null_mut()
    };
    let text = crate::lang::translate("Drop files here to send to controller".to_string());
    let wide = to_wide(&text);
    DrawTextW(
        mem_dc,
        wide.as_ptr(),
        -1,
        &mut label_rect,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    if !old_font.is_null() {
        SelectObject(mem_dc, old_font);
    }

    // GDI DrawTextW clears the alpha byte on touched pixels; restore opaque alpha inside
    // the flat interior text region so UpdateLayeredWindow renders crisp ClearType text.
    GdiFlush();
    let inset = (4.0 * scale).ceil() as i32;
    let x0 = (text_left - 2).clamp(pad + inset, pad + pill_w - inset);
    let x1 = (text_right + 2).clamp(pad + inset, pad + pill_w - inset);
    let y0 = (brand_top - 2).clamp(pad + inset, pad + pill_h - inset);
    let y1 = (label_bottom + 2).clamp(pad + inset, pad + pill_h - inset);
    for y in y0..y1 {
        let row = (y * win_w * 4) as usize;
        for x in x0..x1 {
            pixels[row + (x * 4) as usize + 3] = 255;
        }
    }

    let mut size = SIZE {
        cx: win_w,
        cy: win_h,
    };
    let mut src_pt = POINT { x: 0, y: 0 };
    let mut blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA,
    };
    let mut dst = dst_pos.unwrap_or(POINT { x: 0, y: 0 });
    let dst_ptr = if dst_pos.is_some() {
        &mut dst as *mut POINT
    } else {
        null_mut()
    };
    UpdateLayeredWindow(
        hwnd,
        screen_dc,
        dst_ptr,
        &mut size,
        mem_dc,
        &mut src_pt,
        0,
        &mut blend,
        ULW_ALPHA,
    );

    SelectObject(mem_dc, old_bmp);
    DeleteObject(dib as HGDIOBJ);
    DeleteDC(mem_dc);
    ReleaseDC(null_mut(), screen_dc);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_SYNC_ENABLED => {
            sync_timer(hwnd, wparam != 0);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ID {
                on_timer(hwnd);
            }
            0
        }
        WM_DROPFILES => {
            on_drop_files(hwnd, wparam as HDROP);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_DESTROY => {
            let (font, brand_font) = WATCH_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                (
                    std::mem::replace(&mut st.font, null_mut()),
                    std::mem::replace(&mut st.brand_font, null_mut()),
                )
            });
            if !font.is_null() {
                DeleteObject(font as HGDIOBJ);
            }
            if !brand_font.is_null() {
                DeleteObject(brand_font as HGDIOBJ);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    })) {
        Ok(res) => res,
        Err(_) => {
            log::error!("Unexpected panic in Windows remote drop sender wnd_proc");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_file_source_window_class, is_ole_drag_capture_class, render_pill_pixels,
        PILL_BASE_HEIGHT, PILL_BASE_WIDTH, SHADOW_BASE_PAD,
    };

    #[test]
    fn recognizes_windows_ole_and_shell_drag_classes() {
        assert!(is_ole_drag_capture_class("CLIPBRDWNDCLASS"));
        assert!(is_ole_drag_capture_class("OleMainThreadWndClass"));
        assert!(!is_ole_drag_capture_class("Notepad"));

        assert!(is_file_source_window_class("CabinetWClass"));
        assert!(is_file_source_window_class("WorkerW"));
        assert!(is_file_source_window_class("SysListView32"));
        assert!(is_file_source_window_class("Microsoft.UI.Content.DesktopChildSiteBridge"));
        assert!(!is_file_source_window_class("FLUTTER_RUNNER_WIN32_WINDOW"));
    }

    #[test]
    fn layered_pill_pixels_are_antialiased_and_premultiplied() {
        let win_w = PILL_BASE_WIDTH + SHADOW_BASE_PAD * 2;
        let win_h = PILL_BASE_HEIGHT + SHADOW_BASE_PAD * 2;
        let mut buf = vec![0u8; (win_w * win_h * 4) as usize];
        render_pill_pixels(
            &mut buf,
            win_w,
            win_h,
            PILL_BASE_WIDTH,
            PILL_BASE_HEIGHT,
            SHADOW_BASE_PAD,
            1.0,
            false,
        );

        let px = |x: i32, y: i32| -> [u8; 4] {
            let off = ((y * win_w + x) * 4) as usize;
            [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
        };

        // Premultiplied alpha invariant holds for every pixel
        for chunk in buf.chunks_exact(4) {
            assert!(chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3]);
        }

        // Far corner outside shadow is transparent; card interior is opaque white
        assert_eq!(px(0, 0)[3], 0);
        assert_eq!(px(win_w / 2, win_h / 2), [255, 255, 255, 255]);

        // Soft drop shadow exists right below card bottom edge
        let shadow_px = px(win_w / 2, SHADOW_BASE_PAD + PILL_BASE_HEIGHT + 3);
        assert!(shadow_px[3] > 0 && shadow_px[3] < 120);

        // Rounded corner has smooth partial-alpha antialiasing pixels
        let mut partial_corner_pixels = 0;
        for y in SHADOW_BASE_PAD..(SHADOW_BASE_PAD + 14) {
            for x in SHADOW_BASE_PAD..(SHADOW_BASE_PAD + 14) {
                let a = px(x, y)[3];
                if a > 20 && a < 245 {
                    partial_corner_pixels += 1;
                }
            }
        }
        assert!(partial_corner_pixels > 0);
    }
}
