#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnipModifierMode {
    NormalText,
    TableTsv,
    SaveImageAndOcr,
}

#[derive(Debug, Clone)]
pub struct SnipCaptureResult {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub modifier: SnipModifierMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorPickerResult {
    pub hex: String,
    pub rgb: String,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[must_use]
pub fn format_picked_color(r: u8, g: u8, b: u8) -> ColorPickerResult {
    ColorPickerResult {
        hex: format!("#{r:02X}{g:02X}{b:02X}"),
        rgb: format!("rgb({r}, {g}, {b})"),
        r,
        g,
        b,
    }
}

#[must_use]
pub fn sample_bgra_pixel(bgra: &[u8], width: i32, height: i32, x: i32, y: i32) -> Option<(u8, u8, u8)> {
    if width <= 0 || height <= 0 || x < 0 || y < 0 || x >= width || y >= height {
        return None;
    }
    let idx = usize::try_from(y)
        .ok()?
        .checked_mul(usize::try_from(width).ok()?)?
        .checked_add(usize::try_from(x).ok()?)?
        .checked_mul(4)?;
    let px = bgra.get(idx..idx + 4)?;
    Some((px[2], px[1], px[0]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnipAbortReason {
    AlreadyActive,
    Cancelled,
    Unavailable,
}

/// Crops a `(rx, ry, rw, rh)` rectangle cleanly from a packed top-down `BGRA` image, clamping out-of-bounds.
#[must_use]
pub fn crop_bgra_rect(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
) -> Option<(Vec<u8>, u32, u32)> {
    if src_w == 0 || src_h == 0 || rw <= 0 || rh <= 0 {
        return None;
    }
    let sw = i32::try_from(src_w).ok()?;
    let sh = i32::try_from(src_h).ok()?;

    let x0 = rx.clamp(0, sw);
    let y0 = ry.clamp(0, sh);
    let x1 = rx.saturating_add(rw).clamp(0, sw);
    let y1 = ry.saturating_add(rh).clamp(0, sh);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }

    let cw = u32::try_from(x1 - x0).ok()?;
    let ch = u32::try_from(y1 - y0).ok()?;
    let src_stride = usize::try_from(src_w).ok()?.checked_mul(4)?;
    let expected_src = src_stride.checked_mul(usize::try_from(src_h).ok()?)?;
    if src_bgra.len() < expected_src {
        return None;
    }
    let dst_stride = usize::try_from(cw).ok()?.checked_mul(4)?;
    let x0_bytes = usize::try_from(x0).ok()?.checked_mul(4)?;
    let mut out = vec![0_u8; dst_stride.checked_mul(usize::try_from(ch).ok()?)?];
    for row in 0..usize::try_from(ch).ok()? {
        let sy = usize::try_from(y0).ok()? + row;
        let s_start = sy * src_stride + x0_bytes;
        let d_start = row * dst_stride;
        out[d_start..d_start + dst_stride].copy_from_slice(&src_bgra[s_start..s_start + dst_stride]);
    }
    Some((out, cw, ch))
}

#[cfg(target_os = "windows")]
mod overlay_impl {
    use std::ptr::{copy_nonoverlapping, null_mut};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DT_LEFT,
        DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
        GetMonitorInfoW, GetStockObject, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, InvalidateRect,
        MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, NULL_BRUSH, OPAQUE, PAINTSTRUCT,
        PS_SOLID, ReleaseDC, Rectangle, SRCCOPY, SelectObject, SetBkColor, SetBkMode,
        SetTextColor, StretchBlt,
    };

    #[inline]
    const fn gdi_rgb(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
    }
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_ESCAPE, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
        GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
        GetWindowThreadProcessId, IDC_CROSS, KillTimer, LoadCursorW, MSG, PostQuitMessage,
        RegisterClassExW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SW_SHOW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
        ShowWindow, TranslateMessage, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_POPUP,
    };

    use super::{
        ColorPickerResult, SnipAbortReason, SnipCaptureResult, SnipModifierMode, crop_bgra_rect,
        format_picked_color, sample_bgra_pixel,
    };

    static SNIP_ACTIVE: AtomicBool = AtomicBool::new(false);
    static REGISTER_SNIP_CLASS: OnceLock<u16> = OnceLock::new();

    struct SnipActiveGuard;
    impl Drop for SnipActiveGuard {
        fn drop(&mut self) {
            SNIP_ACTIVE.store(false, Ordering::Release);
        }
    }

    struct OverlayState {
        vx: i32,
        vy: i32,
        vw: i32,
        vh: i32,
        dpi: i32,
        eyedropper_mode: bool,
        frozen_pixels: Vec<u8>,
        frozen_dc: HDC,
        frozen_bmp: HBITMAP,
        dimmed_dc: HDC,
        dimmed_bmp: HBITMAP,
        back_dc: HDC,
        back_bmp: HBITMAP,
        font: HFONT,
        dragging: bool,
        start_x: i32,
        start_y: i32,
        cur_x: i32,
        cur_y: i32,
        completed_rect: Option<(i32, i32, i32, i32)>,
        picked_color: Option<(u8, u8, u8)>,
        modifier: SnipModifierMode,
    }

    impl OverlayState {
        const fn scale_px(&self, dip: i32) -> i32 {
            (dip * self.dpi + 48) / 96
        }

        fn sel_rect(&self) -> (i32, i32, i32, i32) {
            let x = self.start_x.min(self.cur_x).clamp(0, self.vw);
            let y = self.start_y.min(self.cur_y).clamp(0, self.vh);
            let x2 = self.start_x.max(self.cur_x).clamp(0, self.vw);
            let y2 = self.start_y.max(self.cur_y).clamp(0, self.vh);
            (x, y, x2 - x, y2 - y)
        }
    }

    impl Drop for OverlayState {
        fn drop(&mut self) {
            #[allow(unsafe_code)]
            unsafe {
                if !self.font.is_null() {
                    let _ = DeleteObject(self.font);
                }
                if !self.back_dc.is_null() {
                    let _ = DeleteDC(self.back_dc);
                }
                if !self.back_bmp.is_null() {
                    let _ = DeleteObject(self.back_bmp);
                }
                if !self.dimmed_dc.is_null() {
                    let _ = DeleteDC(self.dimmed_dc);
                }
                if !self.dimmed_bmp.is_null() {
                    let _ = DeleteObject(self.dimmed_bmp);
                }
                if !self.frozen_dc.is_null() {
                    let _ = DeleteDC(self.frozen_dc);
                }
                if !self.frozen_bmp.is_null() {
                    let _ = DeleteObject(self.frozen_bmp);
                }
            }
        }
    }

    #[allow(unsafe_code)]
    unsafe fn create_topdown_dib_dc(
        screen_dc: HDC,
        w: i32,
        h: i32,
    ) -> Option<(HDC, HBITMAP, *mut u8)> {
        let dc = unsafe { CreateCompatibleDC(screen_dc) };
        if dc.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                biWidth: w,
                biHeight: -h, // top-down BGRA matching WIC & WinRT SoftwareBitmap
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut std::ffi::c_void = null_mut();
        let bmp = unsafe {
            CreateDIBSection(dc, &raw const bmi, DIB_RGB_COLORS, &raw mut bits_ptr, null_mut(), 0)
        };
        if bmp.is_null() || bits_ptr.is_null() {
            unsafe {
                let _ = DeleteDC(dc);
            }
            return None;
        }
        unsafe {
            let _ = SelectObject(dc, bmp);
        }
        Some((dc, bmp, bits_ptr.cast::<u8>()))
    }

    const fn lparam_coords(lp: LPARAM) -> (i32, i32) {
        #[allow(clippy::cast_possible_truncation)]
        let x = (lp & 0xFFFF) as i16 as i32;
        #[allow(clippy::cast_possible_truncation)]
        let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
        (x, y)
    }

    fn current_modifier_mode() -> SnipModifierMode {
        #[allow(unsafe_code)]
        let shift = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT)) } < 0;
        #[allow(unsafe_code)]
        let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) } < 0;
        if ctrl {
            SnipModifierMode::SaveImageAndOcr
        } else if shift {
            SnipModifierMode::TableTsv
        } else {
            SnipModifierMode::NormalText
        }
    }

    #[allow(unsafe_code)]
    unsafe fn draw_pill_text(st: &OverlayState, mut text_rc: RECT, text: &str) {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let pill_brush: HBRUSH = unsafe { CreateSolidBrush(gdi_rgb(18, 22, 30)) };
        let _ = unsafe { FillRect(st.back_dc, &raw const text_rc, pill_brush) };
        let _ = unsafe { DeleteObject(pill_brush) };
        let old_font: HGDIOBJ = unsafe { SelectObject(st.back_dc, st.font) };
        let _ = unsafe { SetBkMode(st.back_dc, i32::try_from(OPAQUE).unwrap_or(2)) };
        let _ = unsafe { SetBkColor(st.back_dc, gdi_rgb(18, 22, 30)) };
        let _ = unsafe { SetTextColor(st.back_dc, gdi_rgb(245, 248, 255)) };
        let _ = unsafe {
            DrawTextW(
                st.back_dc,
                wide.as_mut_ptr(),
                i32::try_from(wide.len()).unwrap_or(0),
                &raw mut text_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            )
        };
        let _ = unsafe { SelectObject(st.back_dc, old_font) };
    }

    #[allow(unsafe_code)]
    unsafe fn paint_snip_overlay(st: &OverlayState) {
        let _ = unsafe { BitBlt(st.back_dc, 0, 0, st.vw, st.vh, st.dimmed_dc, 0, 0, SRCCOPY) };
        if st.dragging {
            let (sx, sy, sw, sh) = st.sel_rect();
            if sw > 0 && sh > 0 {
                let _ = unsafe { BitBlt(st.back_dc, sx, sy, sw, sh, st.frozen_dc, sx, sy, SRCCOPY) };
                let pen = unsafe { CreatePen(PS_SOLID, 2, gdi_rgb(10, 132, 255)) };
                let old_pen = unsafe { SelectObject(st.back_dc, pen) };
                let old_brush = unsafe { SelectObject(st.back_dc, GetStockObject(NULL_BRUSH)) };
                let _ = unsafe { Rectangle(st.back_dc, sx, sy, sx + sw, sy + sh) };
                let _ = unsafe { SelectObject(st.back_dc, old_brush) };
                let _ = unsafe { SelectObject(st.back_dc, old_pen) };
                let _ = unsafe { DeleteObject(pen) };

                let label = format!(
                    " {sw}×{sh} px · Release: OCR · Shift: Table · Ctrl: Image+OCR · Esc: Cancel "
                );
                let tag_top = st.scale_px(30);
                let tag_h = st.scale_px(22);
                let tag_gap = st.scale_px(4);
                let pill_w = st.scale_px(480);
                let tag_y = if sy >= tag_top {
                    sy - tag_h - tag_gap
                } else {
                    sy + sh + tag_gap
                };
                let text_rc = RECT {
                    left: sx,
                    top: tag_y,
                    right: (sx + pill_w).min(st.vw - 8),
                    bottom: tag_y + tag_h,
                };
                unsafe { draw_pill_text(st, text_rc, &label) };
            }
        } else {
            let hint = " Panom OCR Snip · Drag to capture area · Esc / Right-Click: Cancel ";
            let pad = st.scale_px(24);
            let hint_w = st.scale_px(560);
            let hint_h = st.scale_px(28);
            let text_rc = RECT {
                left: pad,
                top: pad,
                right: (st.vw - pad).min(pad + hint_w),
                bottom: pad + hint_h,
            };
            unsafe { draw_pill_text(st, text_rc, hint) };
        }
    }

    #[allow(unsafe_code)]
    unsafe fn active_monitor_bounds(st: &OverlayState, cx: i32, cy: i32) -> (i32, i32, i32, i32) {
        let mut mi = MONITORINFO {
            cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or(40),
            ..Default::default()
        };
        let mon = unsafe {
            MonitorFromPoint(
                POINT {
                    x: st.vx + cx,
                    y: st.vy + cy,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        };
        if !mon.is_null() && unsafe { GetMonitorInfoW(mon, &raw mut mi) } != 0 {
            let left = (mi.rcMonitor.left - st.vx).clamp(0, st.vw);
            let top = (mi.rcMonitor.top - st.vy).clamp(0, st.vh);
            let right = (mi.rcMonitor.right - st.vx).clamp(left + 1, st.vw);
            let bottom = (mi.rcMonitor.bottom - st.vy).clamp(top + 1, st.vh);
            return (left, top, right, bottom);
        }
        (0, 0, st.vw, st.vh)
    }

    #[allow(unsafe_code)]
    unsafe fn paint_eyedropper_overlay(st: &OverlayState) {
        let _ = unsafe { BitBlt(st.back_dc, 0, 0, st.vw, st.vh, st.frozen_dc, 0, 0, SRCCOPY) };
        let cx = st.cur_x.clamp(0, st.vw - 1);
        let cy = st.cur_y.clamp(0, st.vh - 1);
        let (r, g, b) = sample_bgra_pixel(&st.frozen_pixels, st.vw, st.vh, cx, cy).unwrap_or((0, 0, 0));
        let info = format_picked_color(r, g, b);

        let (mon_l, mon_t, mon_r, mon_b) = unsafe { active_monitor_bounds(st, cx, cy) };
        let loupe_size = st.scale_px(110);
        let pill_h = st.scale_px(26);
        let offset = st.scale_px(20);
        let lx = if cx + offset + loupe_size + st.scale_px(120) < mon_r {
            cx + offset
        } else {
            (cx - offset - loupe_size).max(mon_l + 8)
        };
        let ly = if cy + offset + loupe_size + pill_h + 12 < mon_b {
            cy + offset
        } else {
            (cy - offset - loupe_size - pill_h - 8).max(mon_t + 8)
        };

        let sample_src = 11_i32;
        let sx = (cx - sample_src / 2).clamp(0, (st.vw - sample_src).max(0));
        let sy = (cy - sample_src / 2).clamp(0, (st.vh - sample_src).max(0));
        let _ = unsafe {
            StretchBlt(
                st.back_dc,
                lx,
                ly,
                loupe_size,
                loupe_size,
                st.frozen_dc,
                sx,
                sy,
                sample_src,
                sample_src,
                SRCCOPY,
            )
        };

        let border_pen = unsafe { CreatePen(PS_SOLID, 2, gdi_rgb(245, 248, 255)) };
        let old_pen = unsafe { SelectObject(st.back_dc, border_pen) };
        let old_brush = unsafe { SelectObject(st.back_dc, GetStockObject(NULL_BRUSH)) };
        let _ = unsafe { Rectangle(st.back_dc, lx, ly, lx + loupe_size, ly + loupe_size) };
        let mid_x = lx + loupe_size / 2;
        let mid_y = ly + loupe_size / 2;
        let step = (loupe_size / sample_src).max(4);
        let _ = unsafe {
            Rectangle(
                st.back_dc,
                mid_x - step / 2,
                mid_y - step / 2,
                mid_x + step / 2,
                mid_y + step / 2,
            )
        };
        let _ = unsafe { SelectObject(st.back_dc, old_brush) };
        let _ = unsafe { SelectObject(st.back_dc, old_pen) };
        let _ = unsafe { DeleteObject(border_pen) };

        let sw_rc = RECT {
            left: lx,
            top: ly + loupe_size + 4,
            right: lx + st.scale_px(24),
            bottom: ly + loupe_size + 4 + pill_h,
        };
        let swatch_brush: HBRUSH = unsafe { CreateSolidBrush(gdi_rgb(r, g, b)) };
        let _ = unsafe { FillRect(st.back_dc, &raw const sw_rc, swatch_brush) };
        let _ = unsafe { DeleteObject(swatch_brush) };

        let text_rc = RECT {
            left: lx + st.scale_px(26),
            top: ly + loupe_size + 4,
            right: (lx + st.scale_px(235)).min(mon_r - 8),
            bottom: ly + loupe_size + 4 + pill_h,
        };
        let pill_txt = format!(" {} · {} ", info.hex, info.rgb);
        unsafe { draw_pill_text(st, text_rc, &pill_txt) };
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn snip_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut OverlayState;
        match msg {
            WM_KEYDOWN | WM_TIMER | WM_RBUTTONDOWN => {
                let is_esc_timer = msg == WM_TIMER
                    && (wparam != 1 || unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) } >= 0);
                let is_non_esc_key = msg == WM_KEYDOWN && wparam != usize::from(VK_ESCAPE);
                if !is_esc_timer && !is_non_esc_key {
                    let _ = unsafe { ReleaseCapture() };
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
                0
            }
            WM_LBUTTONDOWN => {
                if !state_ptr.is_null() {
                    let st = unsafe { &mut *state_ptr };
                    let (x, y) = lparam_coords(lparam);
                    if st.eyedropper_mode {
                        st.cur_x = x;
                        st.cur_y = y;
                        st.picked_color = sample_bgra_pixel(&st.frozen_pixels, st.vw, st.vh, x, y);
                        unsafe {
                            let _ = ReleaseCapture();
                            let _ = DestroyWindow(hwnd);
                        }
                    } else {
                        st.dragging = true;
                        st.start_x = x;
                        st.start_y = y;
                        st.cur_x = x;
                        st.cur_y = y;
                        unsafe {
                            let _ = SetCapture(hwnd);
                            let _ = InvalidateRect(hwnd, null_mut(), 0);
                        }
                    }
                }
                0
            }
            WM_MOUSEMOVE => {
                if !state_ptr.is_null() {
                    let st = unsafe { &mut *state_ptr };
                    if st.eyedropper_mode || st.dragging {
                        let (x, y) = lparam_coords(lparam);
                        st.cur_x = x;
                        st.cur_y = y;
                        unsafe {
                            let _ = InvalidateRect(hwnd, null_mut(), 0);
                        }
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                if !state_ptr.is_null() {
                    let st = unsafe { &mut *state_ptr };
                    if !st.eyedropper_mode && st.dragging {
                        st.dragging = false;
                        let (x, y) = lparam_coords(lparam);
                        st.cur_x = x;
                        st.cur_y = y;
                        let (sx, sy, sw, sh) = st.sel_rect();
                        if sw >= 8 && sh >= 8 {
                            st.completed_rect = Some((sx, sy, sw, sh));
                            st.modifier = current_modifier_mode();
                        }
                        unsafe {
                            let _ = ReleaseCapture();
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                }
                0
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = unsafe { BeginPaint(hwnd, &raw mut ps) };
                if !state_ptr.is_null() {
                    let st = unsafe { &*state_ptr };
                    unsafe {
                        if st.eyedropper_mode {
                            paint_eyedropper_overlay(st);
                        } else {
                            paint_snip_overlay(st);
                        }
                        let _ = BitBlt(hdc, 0, 0, st.vw, st.vh, st.back_dc, 0, 0, SRCCOPY);
                    }
                }
                let _ = unsafe { EndPaint(hwnd, &raw const ps) };
                0
            }
            WM_DESTROY => {
                let _ = unsafe { KillTimer(hwnd, 1) };
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    fn run_overlay_session(eyedropper_mode: bool) -> Result<Box<OverlayState>, SnipAbortReason> {
        if SNIP_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(SnipAbortReason::AlreadyActive);
        }
        let _active_guard = SnipActiveGuard;

        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        if vw <= 16 || vh <= 16 {
            return Err(SnipAbortReason::Unavailable);
        }
        let byte_len = usize::try_from(vw)
            .ok()
            .and_then(|w| usize::try_from(vh).ok().and_then(|h| w.checked_mul(h)?.checked_mul(4)))
            .ok_or(SnipAbortReason::Unavailable)?;

        let screen_dc = unsafe { GetDC(null_mut()) };
        if screen_dc.is_null() {
            return Err(SnipAbortReason::Unavailable);
        }

        let Some((frozen_dc, frozen_bmp, frozen_ptr)) =
            (unsafe { create_topdown_dib_dc(screen_dc, vw, vh) })
        else {
            unsafe { ReleaseDC(null_mut(), screen_dc) };
            return Err(SnipAbortReason::Unavailable);
        };
        unsafe {
            let _ = BitBlt(frozen_dc, 0, 0, vw, vh, screen_dc, vx, vy, SRCCOPY | CAPTUREBLT);
        }

        let Some((dimmed_dc, dimmed_bmp, dimmed_ptr)) =
            (unsafe { create_topdown_dib_dc(screen_dc, vw, vh) })
        else {
            unsafe {
                let _ = DeleteDC(frozen_dc);
                let _ = DeleteObject(frozen_bmp);
                ReleaseDC(null_mut(), screen_dc);
            }
            return Err(SnipAbortReason::Unavailable);
        };

        let Some((back_dc, back_bmp, _back_ptr)) =
            (unsafe { create_topdown_dib_dc(screen_dc, vw, vh) })
        else {
            unsafe {
                let _ = DeleteDC(dimmed_dc);
                let _ = DeleteObject(dimmed_bmp);
                let _ = DeleteDC(frozen_dc);
                let _ = DeleteObject(frozen_bmp);
                ReleaseDC(null_mut(), screen_dc);
            }
            return Err(SnipAbortReason::Unavailable);
        };
        unsafe {
            ReleaseDC(null_mut(), screen_dc);
        }

        let mut frozen_pixels = vec![0_u8; byte_len];
        unsafe {
            copy_nonoverlapping(frozen_ptr, frozen_pixels.as_mut_ptr(), byte_len);
            let dimmed_slice = std::slice::from_raw_parts_mut(dimmed_ptr, byte_len);
            for (dst, src) in dimmed_slice
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(frozen_pixels.as_chunks::<4>().0.iter())
            {
                dst[0] = u8::try_from(u16::from(src[0]) * 48 / 100).unwrap_or(0);
                dst[1] = u8::try_from(u16::from(src[1]) * 48 / 100).unwrap_or(0);
                dst[2] = u8::try_from(u16::from(src[2]) * 48 / 100).unwrap_or(0);
                dst[3] = 255;
            }
        }

        let mut state = Box::new(OverlayState {
            vx,
            vy,
            vw,
            vh,
            dpi: 96,
            eyedropper_mode,
            frozen_pixels,
            frozen_dc,
            frozen_bmp,
            dimmed_dc,
            dimmed_bmp,
            back_dc,
            back_bmp,
            font: null_mut(),
            dragging: false,
            start_x: 0,
            start_y: 0,
            cur_x: vw / 2,
            cur_y: vh / 2,
            completed_rect: None,
            picked_color: None,
            modifier: SnipModifierMode::NormalText,
        });

        let class_name: Vec<u16> = "PanomOcrSnipOverlay"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinst = unsafe { GetModuleHandleW(null_mut()) };
        REGISTER_SNIP_CLASS.get_or_init(|| {
            let cursor = unsafe { LoadCursorW(null_mut(), IDC_CROSS) };
            let wc = WNDCLASSEXW {
                cbSize: u32::try_from(std::mem::size_of::<WNDCLASSEXW>()).unwrap_or(80),
                style: 0,
                lpfnWndProc: Some(snip_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: cursor,
                hbrBackground: null_mut(),
                lpszMenuName: null_mut(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            unsafe { RegisterClassExW(&raw const wc) }
        });

        let mut win_title: Vec<u16> = "Panom OCR Snip".encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                win_title.as_mut_ptr(),
                WS_POPUP,
                vx,
                vy,
                vw,
                vh,
                null_mut(),
                null_mut(),
                hinst,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(SnipAbortReason::Unavailable);
        }

        let win_dpi = i32::try_from(unsafe { GetDpiForWindow(hwnd) }).unwrap_or(96).max(96);
        state.dpi = win_dpi;
        let mut font_name: Vec<u16> = "Segoe UI".encode_utf16().chain(std::iter::once(0)).collect();
        state.font = unsafe {
            CreateFontW(
                -((15 * win_dpi + 48) / 96),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                font_name.as_mut_ptr(),
            )
        };

        let raw_ptr: *mut OverlayState = &raw mut *state;
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
            let fg_hwnd = GetForegroundWindow();
            let fg_tid = if fg_hwnd.is_null() {
                0
            } else {
                GetWindowThreadProcessId(fg_hwnd, null_mut())
            };
            let cur_tid = GetCurrentThreadId();
            let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, 0);
            }
            let _ = SetTimer(hwnd, 1, 50, None);
        }

        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&raw mut msg, null_mut(), 0, 0) > 0 {
                let _ = TranslateMessage(&raw const msg);
                let _ = DispatchMessageW(&raw const msg);
            }
        }
        let _ = class_name.len();
        Ok(state)
    }

    /// Opens a zero-WebView freeze-frame GDI overlay across the full virtual desktop (`Esc`/Right-click cancels).
    pub fn capture_snip_region_interactive() -> Result<SnipCaptureResult, SnipAbortReason> {
        let state = run_overlay_session(false)?;
        let Some((sx, sy, sw, sh)) = state.completed_rect else {
            return Err(SnipAbortReason::Cancelled);
        };
        let (cropped, cw, ch) = crop_bgra_rect(
            &state.frozen_pixels,
            u32::try_from(state.vw).unwrap_or(0),
            u32::try_from(state.vh).unwrap_or(0),
            sx,
            sy,
            sw,
            sh,
        )
        .ok_or(SnipAbortReason::Cancelled)?;

        Ok(SnipCaptureResult {
            bgra: cropped,
            width: cw,
            height: ch,
            modifier: state.modifier,
        })
    }

    /// Opens a full-screen undimmed magnifier loupe to pick any pixel's RGB/HEX color (`Esc`/Right-click cancels).
    pub fn capture_color_eyedropper_interactive() -> Result<ColorPickerResult, SnipAbortReason> {
        let state = run_overlay_session(true)?;
        let Some((r, g, b)) = state.picked_color else {
            return Err(SnipAbortReason::Cancelled);
        };
        Ok(format_picked_color(r, g, b))
    }
}

#[cfg(not(target_os = "windows"))]
mod overlay_impl {
    use super::{ColorPickerResult, SnipAbortReason, SnipCaptureResult};

    pub fn capture_snip_region_interactive() -> Result<SnipCaptureResult, SnipAbortReason> {
        Err(SnipAbortReason::Unavailable)
    }

    pub fn capture_color_eyedropper_interactive() -> Result<ColorPickerResult, SnipAbortReason> {
        Err(SnipAbortReason::Unavailable)
    }
}

pub use overlay_impl::{capture_color_eyedropper_interactive, capture_snip_region_interactive};
