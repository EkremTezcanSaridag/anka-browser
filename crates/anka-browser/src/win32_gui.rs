// Anka Browser - Sıfır Bağımlılıklı Yerel Windows Pencere ve GDI Çizim Motoru
// Rust'ın kendi içinde hazır gelen user32 ve gdi32 sistem kütüphanelerini doğrudan kullanır!

#![cfg(windows)]
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::browser_state::{BrowserState, ClickAction, CursorKind};

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HBRUSH = *mut c_void;
type HMENU = *mut c_void;
type HDC = *mut c_void;
type HFONT = *mut c_void;
type HGDIOBJ = *mut c_void;
type LPARAM = isize;
type WPARAM = usize;
type LRESULT = isize;
type ATOM = u16;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_OWNERDRAW: u32 = 0x0000_000B;
const CW_USEDEFAULT: i32 = -2147483648;

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_DRAWITEM: u32 = 0x002B;
const WM_COMMAND: u32 = 0x0111;
const ODS_SELECTED: u32 = 0x0001;
const DT_CENTER: u32 = 0x0000_0001;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_END_ELLIPSIS: u32 = 0x0000_8000;
const EN_SETFOCUS: usize = 0x0100;
const EN_CHANGE: usize = 0x0300;
const WM_SETFONT: u32 = 0x0030;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const EM_SETSEL: u32 = 0x00B1;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONUP: u32 = 0x0208;
const MK_LBUTTON: usize = 0x0001;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_TIMER: u32 = 0x0113;

const MF_STRING: u32 = 0x0000;
const MF_CHECKED: u32 = 0x0008;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;
const ID_TIMER_ASYNC: usize = 1;

const VK_BACK: usize = 0x08;
const VK_TAB: usize = 0x09;
const VK_RETURN: usize = 0x0D;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_ESCAPE: usize = 0x1B;
const VK_SPACE: usize = 0x20;
const VK_PRIOR: usize = 0x21;
const VK_NEXT: usize = 0x22;
const VK_END: usize = 0x23;
const VK_HOME: usize = 0x24;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;
const VK_DELETE: usize = 0x2E;
const VK_NUMPAD0: usize = 0x60;
const VK_ADD: usize = 0x6B;
const VK_SUBTRACT: usize = 0x6D;
const VK_F3: usize = 0x72;
const VK_F5: usize = 0x74;
const VK_F9: usize = 0x78;
const VK_F12: usize = 0x7B;
const VK_OEM_PLUS: usize = 0xBB;
const VK_OEM_COMMA: usize = 0xBC;
const VK_OEM_MINUS: usize = 0xBD;
const PS_SOLID: i32 = 0;
const NULL_BRUSH: i32 = 5;
const NULL_PEN: i32 = 8;
const IDC_ARROW: *const u16 = 32512 as *const u16;
const IDC_IBEAM: *const u16 = 32513 as *const u16;
const IDC_HAND: *const u16 = 32649 as *const u16;
const TRANSPARENT: i32 = 1;
const FW_NORMAL: i32 = 400;
const FW_BOLD: i32 = 700;
const DEFAULT_CHARSET: u32 = 1;
const OUT_DEFAULT_PRECIS: u32 = 0;
const CLIP_DEFAULT_PRECIS: u32 = 0;
const CLEARTYPE_QUALITY: u32 = 5;
const DEFAULT_PITCH: u32 = 0;

// Buton ve Kontrol Kimlik Numaraları
const ID_URL_EDIT: usize = 101;
const ID_BTN_GO: usize = 102;
const ID_BTN_HOME: usize = 103;
const ID_BTN_BACK: usize = 106;
const ID_BTN_FORWARD: usize = 107;
const ID_BTN_RELOAD: usize = 108;
const ID_BTN_NEW_TAB: usize = 109;
const ID_BTN_CLOSE_TAB: usize = 110;
const ID_BTN_BOOKMARK_TOGGLE: usize = 111;
const ID_BTN_BOOKMARKS_PAGE: usize = 112;
const ID_BTN_SHIELD: usize = 113;
const ID_FIND_EDIT: usize = 114;
const ID_BTN_FIND_PREV: usize = 115;
const ID_BTN_FIND_NEXT: usize = 116;
const ID_BTN_FIND_CLOSE: usize = 117;
const ID_BTN_ZOOM_OUT: usize = 118;
const ID_BTN_ZOOM_RESET: usize = 119;
const ID_BTN_ZOOM_IN: usize = 120;
const ID_BTN_MENU: usize = 121;
const ID_BTN_SEC_BADGE: usize = 122;
const ID_BTN_DL_OPEN: usize = 123;
const ID_BTN_DL_DISMISS: usize = 124;
const ID_BTN_SITEINFO_TEXT: usize = 125;
const ID_BTN_SITEINFO_SETTINGS: usize = 126;
const ID_BTN_SITEINFO_CLOSE: usize = 127;
const ID_BTN_READER: usize = 128;
const ID_BTN_SITEINFO_SHIELD: usize = 129;
const ID_TAB_SEARCH_EDIT: usize = 130;
const ID_BTN_TAB_SEARCH_PREV: usize = 131;
const ID_BTN_TAB_SEARCH_NEXT: usize = 132;
const ID_BTN_TAB_SEARCH_GO: usize = 133;
const ID_BTN_TAB_SEARCH_CLOSE: usize = 134;
const ID_BTN_TAB_BASE: usize = 200;
const ID_BTN_TAB_CLOSE_BASE: usize = 220;
const ID_BTN_SUGGEST_BASE: usize = 240;
const ID_BTN_BM_BAR_BASE: usize = 250;
const MAX_TAB_SLOTS: usize = 5;
const MAX_OMNIBOX_SUGGESTIONS: usize = 4;
const MAX_BOOKMARK_BAR_ITEMS: usize = 8;

const ID_CTX_OPEN_TAB: usize = 301;
const ID_CTX_DL_HREF: usize = 302;
const ID_CTX_DL_IMG: usize = 303;
const ID_CTX_SAVE_PAGE: usize = 304;
const ID_CTX_DOWNLOADS: usize = 305;
const ID_CTX_VIEW_SOURCE: usize = 306;
const ID_CTX_DEVTOOLS: usize = 307;
const ID_CTX_OPEN_FILE: usize = 308;
const ID_CTX_HISTORY: usize = 309;
const ID_TAB_CTX_DUPLICATE: usize = 310;
const ID_TAB_CTX_CLOSE_OTHERS: usize = 311;
const ID_TAB_CTX_CLOSE: usize = 312;
const ID_CTX_SETTINGS: usize = 313;
const ID_TAB_CTX_MOVE_LEFT: usize = 314;
const ID_TAB_CTX_MOVE_RIGHT: usize = 315;
const ID_TAB_CTX_PIN: usize = 316;
const ID_CTX_NEW_INCOGNITO_TAB: usize = 317;
const ID_CTX_COPY_LINK: usize = 318;
const ID_CTX_COPY_IMG: usize = 319;
const ID_CTX_COPY_TEXT: usize = 320;
const ID_CTX_READER: usize = 321;
const ID_CTX_IMPORT_BOOKMARKS: usize = 322;
const ID_CTX_TOGGLE_BOOKMARKS_BAR: usize = 323;
const ID_CTX_OPEN_IMAGE_NEW_TAB: usize = 324;
const ID_CTX_TAB_SEARCH: usize = 325;
const ID_SELECT_OPT_BASE: usize = 400;

const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;

const TAB_BAR_HEIGHT: i32 = 38;
const TOOLBAR_HEIGHT: i32 = 78;
const BOOKMARKS_BAR_HEIGHT: i32 = 28;
const SITE_INFO_BAR_HEIGHT: i32 = 30;
const SUGGEST_BAR_HEIGHT: i32 = 30;
const FIND_BAR_HEIGHT: i32 = 34;
const TAB_SEARCH_BAR_HEIGHT: i32 = 34;
const DL_TOAST_HEIGHT: i32 = 32;
const STATUS_HEIGHT: i32 = 26;

#[repr(C)]
struct DRAWITEMSTRUCT {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    h_dc: HDC,
    rc_item: RECT,
    item_data: usize,
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: HICON,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
}

#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    fErase: i32,
    rcPaint: RECT,
    fRestore: i32,
    fIncUpdate: i32,
    rgbReserved: [u8; 32],
}

#[repr(C)]
struct BITMAPINFOHEADER {
    biSize: u32,
    biWidth: i32,
    biHeight: i32,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: u32,
    biSizeImage: u32,
    biXPelsPerMeter: i32,
    biYPelsPerMeter: i32,
    biClrUsed: u32,
    biClrImportant: u32,
}

#[repr(C)]
struct BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER,
    bmiColors: [u32; 1],
}

const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;
const GM_ADVANCED: i32 = 2;

#[repr(C)]
struct XFORM {
    eM11: f32,
    eM12: f32,
    eM21: f32,
    eM22: f32,
    eDx: f32,
    eDy: f32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lpModuleName: *const u16) -> HINSTANCE;
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(lpWndClass: *const WNDCLASSW) -> ATOM;
    fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: HWND,
        hMenu: HMENU,
        hInstance: HINSTANCE,
        lpParam: *mut c_void,
    ) -> HWND;
    fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> i32;
    fn UpdateWindow(hWnd: HWND) -> i32;
    fn GetMessageW(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: u32, wMsgFilterMax: u32) -> i32;
    fn TranslateMessage(lpMsg: *const MSG) -> i32;
    fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
    fn DefWindowProcW(hWnd: HWND, msg: u32, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    fn PostQuitMessage(nExitCode: i32);
    fn LoadCursorW(hInstance: HINSTANCE, lpCursorName: *const u16) -> HCURSOR;
    fn SetCursor(hCursor: HCURSOR) -> HCURSOR;
    fn BeginPaint(hWnd: HWND, lpPaint: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(hWnd: HWND, lpPaint: *const PAINTSTRUCT) -> i32;
    fn FillRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    fn FrameRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> i32;
    fn InvalidateRect(hWnd: HWND, lpRect: *const RECT, bErase: i32) -> i32;
    fn GetWindowTextW(hWnd: HWND, lpString: *mut u16, nMaxCount: i32) -> i32;
    fn SetWindowTextW(hWnd: HWND, lpString: *const u16) -> i32;
    fn MoveWindow(hWnd: HWND, x: i32, y: i32, nWidth: i32, nHeight: i32, bRepaint: i32) -> i32;
    fn SendMessageW(hWnd: HWND, msg: u32, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    fn SetFocus(hWnd: HWND) -> HWND;
    fn GetKeyState(nVirtKey: i32) -> i16;
    fn SetTimer(hWnd: HWND, nIDEvent: usize, uElapse: u32, lpTimerFunc: *const c_void) -> usize;
    fn KillTimer(hWnd: HWND, uIDEvent: usize) -> i32;
    fn ClientToScreen(hWnd: HWND, lpPoint: *mut POINT) -> i32;
    fn ScreenToClient(hWnd: HWND, lpPoint: *mut POINT) -> i32;
    fn OpenClipboard(hWndNewOwner: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(
        hMenu: HMENU,
        uFlags: u32,
        uIDNewItem: usize,
        lpNewItem: *const u16,
    ) -> i32;
    fn TrackPopupMenu(
        hMenu: HMENU,
        uFlags: u32,
        x: i32,
        y: i32,
        nReserved: i32,
        hWnd: HWND,
        prcRect: *const RECT,
    ) -> i32;
    fn DestroyMenu(hMenu: HMENU) -> i32;
    fn SetCapture(hWnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn DrawTextW(
        hdc: HDC,
        lpchText: *const u16,
        cchText: i32,
        lprc: *mut RECT,
        format: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn CreatePen(iStyle: i32, cWidth: i32, color: u32) -> HGDIOBJ;
    fn GetStockObject(i: i32) -> HGDIOBJ;
    fn RoundRect(
        hdc: HDC,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn DeleteObject(ho: HGDIOBJ) -> i32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetBkColor(hdc: HDC, color: u32) -> u32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
    fn SetTextCharacterExtra(hdc: HDC, extra: i32) -> i32;
    fn TextOutW(hdc: HDC, x: i32, y: i32, lpString: *const u16, c: i32) -> i32;
    fn SaveDC(hdc: HDC) -> i32;
    fn RestoreDC(hdc: HDC, nSavedDC: i32) -> i32;
    fn IntersectClipRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> HGDIOBJ;
    fn ExtSelectClipRgn(hdc: HDC, hrgn: HGDIOBJ, mode: i32) -> i32;
    fn SetGraphicsMode(hdc: HDC, iMode: i32) -> i32;
    fn SetWorldTransform(hdc: HDC, lpxf: *const XFORM) -> i32;
    fn CreateFontW(
        cHeight: i32,
        cWidth: i32,
        cEscapement: i32,
        cOrientation: i32,
        cWeight: i32,
        bItalic: u32,
        bUnderline: u32,
        bStrikeOut: u32,
        iCharSet: u32,
        iOutPrecision: u32,
        iClipPrecision: u32,
        iQuality: u32,
        iPitchAndFamily: u32,
        pszFaceName: *const u16,
    ) -> HFONT;
    fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
    fn StretchDIBits(
        hdc: HDC,
        xDest: i32,
        yDest: i32,
        DestWidth: i32,
        DestHeight: i32,
        xSrc: i32,
        ySrc: i32,
        SrcWidth: i32,
        SrcHeight: i32,
        lpBits: *const c_void,
        lpbmi: *const BITMAPINFO,
        iUsage: u32,
        rop: u32,
    ) -> i32;
}

#[repr(C)]
struct OPENFILENAMEW {
    lStructSize: u32,
    hwndOwner: HWND,
    hInstance: HINSTANCE,
    lpstrFilter: *const u16,
    lpstrCustomFilter: *mut u16,
    nMaxCustFilter: u32,
    nFilterIndex: u32,
    lpstrFile: *mut u16,
    nMaxFile: u32,
    lpstrFileTitle: *mut u16,
    nMaxFileTitle: u32,
    lpstrInitialDir: *const u16,
    lpstrTitle: *const u16,
    Flags: u32,
    nFileOffset: u16,
    nFileExtension: u16,
    lpstrDefExt: *const u16,
    lCustData: isize,
    lpfnHook: *const c_void,
    lpTemplateName: *const u16,
    pvReserved: *mut c_void,
    dwReserved: u32,
    FlagsEx: u32,
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
    fn GetSaveFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
}

fn win32_suggested_name(raw_url: &str, fallback: &str) -> String {
    let seg = raw_url
        .split('?')
        .next()
        .unwrap_or(raw_url)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim();
    if seg.is_empty() {
        fallback.to_string()
    } else if seg.contains('.') {
        seg.to_string()
    } else {
        format!("{seg}.html")
    }
}

fn win32_prompt_file_dialog(
    hwnd: HWND,
    save_mode: bool,
    title: &str,
    suggested: Option<&str>,
) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    if let Some(name) = suggested {
        let wide: Vec<u16> = name.encode_utf16().collect();
        let copy_len = wide.len().min(file_buf.len() - 1);
        file_buf[..copy_len].copy_from_slice(&wide[..copy_len]);
    }
    let title_w = to_wide(title);
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title_w.as_ptr();
    ofn.Flags = OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | if save_mode {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };

    let ok = unsafe {
        if save_mode {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return None;
    }
    let nul = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path_str = String::from_utf16_lossy(&file_buf[..nul]);
    if path_str.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(path_str))
    }
}

fn win32_save_page_with_dialog(hwnd: HWND) {
    let cur = DURUM
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| s.state.current_url().to_string()))
        .unwrap_or_default();
    if cur.is_empty() {
        return;
    }
    let suggested = win32_suggested_name(&cur, "anka-sayfa.html");
    let Some(path) =
        win32_prompt_file_dialog(hwnd, true, "Sayfayi HTML Olarak Kaydet", Some(&suggested))
    else {
        return;
    };
    if let Ok(mut guard) = DURUM.lock()
        && let Some(st) = guard.as_mut()
    {
        let _ = st.state.save_current_page_async(Some(path));
        pencereyi_yenile(hwnd, st);
    }
}

fn win32_open_file_with_dialog(hwnd: HWND) {
    let Some(path) = win32_prompt_file_dialog(hwnd, false, "Yerel HTML veya Gorsel Ac", None)
    else {
        return;
    };
    if let Ok(mut guard) = DURUM.lock()
        && let Some(st) = guard.as_mut()
    {
        st.state.open_local_file_path(&path);
        pencereyi_yenile(hwnd, st);
    }
}

fn win32_import_bookmarks_with_dialog(hwnd: HWND) {
    let Some(path) = win32_prompt_file_dialog(
        hwnd,
        false,
        "Netscape Yer Imi HTML Dosyasi Sec (bookmarks.html)",
        None,
    ) else {
        return;
    };
    if let Ok(mut guard) = DURUM.lock()
        && let Some(st) = guard.as_mut()
        && let Ok(added) = st.state.import_bookmarks_html_file(&path)
    {
        let _ = st.state.start_navigate_async(
            &format!("http://anka.local/yer-imleri?eklenen={added}"),
            None,
            true,
        );
        pencereyi_yenile(hwnd, st);
    }
}

struct PencereDurumu {
    tab_buttons: [usize; MAX_TAB_SLOTS],
    tab_close_buttons: [usize; MAX_TAB_SLOTS],
    bm_bar_buttons: [usize; MAX_BOOKMARK_BAR_ITEMS],
    suggest_buttons: [usize; MAX_OMNIBOX_SUGGESTIONS],
    suggest_urls: Vec<String>,
    btn_new_tab: usize,
    btn_reload: usize,
    btn_sec_badge: usize,
    btn_bookmark_toggle: usize,
    btn_reader: usize,
    btn_shield: usize,
    btn_zoom_out: usize,
    btn_zoom_reset: usize,
    btn_zoom_in: usize,
    btn_menu: usize,
    url_edit: usize,
    btn_go: usize,
    find_label: usize,
    find_edit: usize,
    btn_find_prev: usize,
    btn_find_next: usize,
    find_info_label: usize,
    btn_find_close: usize,
    tab_search_open: bool,
    tab_search_query: String,
    tab_search_selected: usize,
    tab_search_label: usize,
    tab_search_edit: usize,
    btn_tab_search_prev: usize,
    btn_tab_search_next: usize,
    btn_tab_search_go: usize,
    tab_search_info_label: usize,
    btn_tab_search_close: usize,
    btn_dl_toast: usize,
    btn_dl_dismiss: usize,
    btn_siteinfo_text: usize,
    btn_siteinfo_shield: usize,
    btn_siteinfo_settings: usize,
    btn_siteinfo_close: usize,
    state: BrowserState,
}

static DURUM: Mutex<Option<PencereDurumu>> = Mutex::new(None);
static SUPPRESS_WIN32_URL_CHANGE: AtomicBool = AtomicBool::new(false);
static DARK_EDIT_BRUSH: AtomicUsize = AtomicUsize::new(0);
static LAST_SYNCED_URL_KEY: Mutex<(usize, String)> = Mutex::new((usize::MAX, String::new()));

unsafe fn win32_copy_to_clipboard(hwnd: HWND, text: &str) {
    let utf16 = to_wide(text);
    let byte_len = utf16.len() * std::mem::size_of::<u16>();
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            return;
        }
        let locked = GlobalLock(hmem) as *mut u16;
        if locked.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), locked, utf16.len());
        GlobalUnlock(hmem);
        if OpenClipboard(hwnd) != 0 {
            EmptyClipboard();
            SetClipboardData(CF_UNICODETEXT, hmem);
            CloseClipboard();
        }
    }
}

unsafe fn win32_read_from_clipboard(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let mut out = None;
        let hdata = GetClipboardData(CF_UNICODETEXT);
        if !hdata.is_null() {
            let ptr = GlobalLock(hdata) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while len < 1_048_576 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                out = Some(String::from_utf16_lossy(slice));
                GlobalUnlock(hdata);
            }
        }
        CloseClipboard();
        out
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn bookmarks_bar_visible(st: &PencereDurumu) -> bool {
    st.state.is_bookmarks_bar_open() && !st.state.bookmarks.is_empty()
}

fn top_canvas_offset(st: &PencereDurumu) -> i32 {
    let mut top = TOOLBAR_HEIGHT;
    if bookmarks_bar_visible(st) {
        top += BOOKMARKS_BAR_HEIGHT;
    }
    if st.state.is_site_info_open() {
        top += SITE_INFO_BAR_HEIGHT;
    }
    if !st.suggest_urls.is_empty() {
        top += SUGGEST_BAR_HEIGHT;
    }
    if st.state.is_find_open() {
        top += FIND_BAR_HEIGHT;
    }
    if st.tab_search_open {
        top += TAB_SEARCH_BAR_HEIGHT;
    }
    if st.state.download_notice().is_some() {
        top += DL_TOAST_HEIGHT;
    }
    top
}

unsafe fn win32_relayout_bars(hwnd: HWND, st: &PencereDurumu) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 900,
        bottom: 600,
    };
    unsafe {
        GetClientRect(hwnd, &mut rc);
    }
    let width = (rc.right - rc.left).max(320);
    let mut cur_y = TOOLBAR_HEIGHT;

    let bm_items = st.state.bookmarks_bar_items(MAX_BOOKMARK_BAR_ITEMS);
    let bm_open = st.state.is_bookmarks_bar_open() && !bm_items.is_empty();
    let mut bm_x = 8i32;
    for (idx, &btn_ptr) in st.bm_bar_buttons.iter().enumerate() {
        if btn_ptr == 0 {
            continue;
        }
        let btn_hwnd = btn_ptr as HWND;
        if bm_open && let Some((title, _url)) = bm_items.get(idx) {
            let short: String = if title.chars().count() > 22 {
                let s: String = title.chars().take(20).collect();
                format!("★ {s}…")
            } else {
                format!("★ {title}")
            };
            let chip_w = ((short.chars().count() as i32) * 7 + 16).clamp(64, 156);
            if bm_x + chip_w <= width - 8 {
                let w_lbl = to_wide(&short);
                unsafe {
                    SetWindowTextW(btn_hwnd, w_lbl.as_ptr());
                    MoveWindow(btn_hwnd, bm_x, cur_y + 3, chip_w, BOOKMARKS_BAR_HEIGHT - 6, 1);
                    ShowWindow(btn_hwnd, 5);
                    InvalidateRect(btn_hwnd, null(), 0);
                }
                bm_x += chip_w + 4;
                continue;
            }
        }
        unsafe {
            ShowWindow(btn_hwnd, 0);
        }
    }
    if bm_open {
        cur_y += BOOKMARKS_BAR_HEIGHT;
    }

    let site_open = st.state.is_site_info_open();
    let site_show = if site_open { 5 } else { 0 };
    if site_open {
        let summary_w = to_wide(&st.state.site_info_summary());
        let shield_lbl_w = to_wide(&st.state.site_shield_button_label());
        let text_w = (width - 276).max(160);
        if st.btn_siteinfo_text != 0 {
            unsafe {
                SetWindowTextW(st.btn_siteinfo_text as HWND, summary_w.as_ptr());
                MoveWindow(
                    st.btn_siteinfo_text as HWND,
                    8,
                    cur_y + 3,
                    text_w,
                    SITE_INFO_BAR_HEIGHT - 6,
                    1,
                );
                InvalidateRect(st.btn_siteinfo_text as HWND, null(), 0);
            }
        }
        if st.btn_siteinfo_shield != 0 {
            unsafe {
                SetWindowTextW(st.btn_siteinfo_shield as HWND, shield_lbl_w.as_ptr());
                MoveWindow(
                    st.btn_siteinfo_shield as HWND,
                    8 + text_w + 6,
                    cur_y + 3,
                    144,
                    SITE_INFO_BAR_HEIGHT - 6,
                    1,
                );
                InvalidateRect(st.btn_siteinfo_shield as HWND, null(), 0);
            }
        }
        if st.btn_siteinfo_settings != 0 {
            unsafe {
                MoveWindow(
                    st.btn_siteinfo_settings as HWND,
                    8 + text_w + 156,
                    cur_y + 3,
                    72,
                    SITE_INFO_BAR_HEIGHT - 6,
                    1,
                );
                InvalidateRect(st.btn_siteinfo_settings as HWND, null(), 0);
            }
        }
        if st.btn_siteinfo_close != 0 {
            unsafe {
                MoveWindow(
                    st.btn_siteinfo_close as HWND,
                    width - 36,
                    cur_y + 3,
                    28,
                    SITE_INFO_BAR_HEIGHT - 6,
                    1,
                );
                InvalidateRect(st.btn_siteinfo_close as HWND, null(), 0);
            }
        }
        cur_y += SITE_INFO_BAR_HEIGHT;
    }
    for &ptr in &[
        st.btn_siteinfo_text,
        st.btn_siteinfo_shield,
        st.btn_siteinfo_settings,
        st.btn_siteinfo_close,
    ] {
        if ptr != 0 {
            unsafe {
                ShowWindow(ptr as HWND, site_show);
            }
        }
    }

    let suggest_count = st.suggest_urls.len().min(MAX_OMNIBOX_SUGGESTIONS);
    let chip_w = if suggest_count > 0 {
        ((width - 16 - ((suggest_count as i32 - 1) * 6)) / suggest_count as i32).max(90)
    } else {
        120
    };
    for (idx, &btn_ptr) in st.suggest_buttons.iter().enumerate() {
        if btn_ptr == 0 {
            continue;
        }
        let btn_hwnd = btn_ptr as HWND;
        if idx < suggest_count {
            let x = 8 + idx as i32 * (chip_w + 6);
            unsafe {
                MoveWindow(btn_hwnd, x, cur_y + 3, chip_w, SUGGEST_BAR_HEIGHT - 6, 1);
                ShowWindow(btn_hwnd, 5);
                InvalidateRect(btn_hwnd, null(), 0);
            }
        } else {
            unsafe {
                ShowWindow(btn_hwnd, 0);
            }
        }
    }
    if suggest_count > 0 {
        cur_y += SUGGEST_BAR_HEIGHT;
    }

    let find_show = if st.state.is_find_open() { 5 } else { 0 };
    if st.state.is_find_open() {
        let find_edit_w = (width - 102 - 324).max(120);
        unsafe {
            MoveWindow(st.find_label as HWND, 8, cur_y + 6, 90, 22, 1);
            MoveWindow(st.find_edit as HWND, 102, cur_y + 3, find_edit_w, 26, 1);
            MoveWindow(
                st.btn_find_prev as HWND,
                102 + find_edit_w + 6,
                cur_y + 3,
                70,
                26,
                1,
            );
            MoveWindow(
                st.btn_find_next as HWND,
                102 + find_edit_w + 80,
                cur_y + 3,
                74,
                26,
                1,
            );
            MoveWindow(
                st.find_info_label as HWND,
                102 + find_edit_w + 160,
                cur_y + 6,
                92,
                22,
                1,
            );
            MoveWindow(
                st.btn_find_close as HWND,
                102 + find_edit_w + 256,
                cur_y + 3,
                64,
                26,
                1,
            );
        }
        cur_y += FIND_BAR_HEIGHT;
    }
    for &ptr in &[
        st.find_label,
        st.find_edit,
        st.btn_find_prev,
        st.btn_find_next,
        st.find_info_label,
        st.btn_find_close,
    ] {
        if ptr != 0 {
            unsafe {
                ShowWindow(ptr as HWND, find_show);
            }
        }
    }

    let ts_show = if st.tab_search_open { 5 } else { 0 };
    if st.tab_search_open {
        let ts_edit_w = (width - 134 - 394).max(110);
        unsafe {
            MoveWindow(st.tab_search_label as HWND, 8, cur_y + 6, 122, 22, 1);
            MoveWindow(st.tab_search_edit as HWND, 134, cur_y + 3, ts_edit_w, 26, 1);
            MoveWindow(
                st.btn_tab_search_prev as HWND,
                134 + ts_edit_w + 6,
                cur_y + 3,
                40,
                26,
                1,
            );
            MoveWindow(
                st.btn_tab_search_next as HWND,
                134 + ts_edit_w + 50,
                cur_y + 3,
                40,
                26,
                1,
            );
            MoveWindow(
                st.btn_tab_search_go as HWND,
                134 + ts_edit_w + 94,
                cur_y + 3,
                56,
                26,
                1,
            );
            MoveWindow(
                st.tab_search_info_label as HWND,
                134 + ts_edit_w + 156,
                cur_y + 6,
                174,
                22,
                1,
            );
            MoveWindow(
                st.btn_tab_search_close as HWND,
                134 + ts_edit_w + 334,
                cur_y + 3,
                56,
                26,
                1,
            );
        }
        cur_y += TAB_SEARCH_BAR_HEIGHT;
    }
    for &ptr in &[
        st.tab_search_label,
        st.tab_search_edit,
        st.btn_tab_search_prev,
        st.btn_tab_search_next,
        st.btn_tab_search_go,
        st.tab_search_info_label,
        st.btn_tab_search_close,
    ] {
        if ptr != 0 {
            unsafe {
                ShowWindow(ptr as HWND, ts_show);
            }
        }
    }

    if let Some(notice) = st.state.download_notice() {
        let msg = format!("{}  |  Indirilenleri Gor", notice);
        let wide_msg = to_wide(&msg);
        if st.btn_dl_toast != 0 {
            unsafe {
                SetWindowTextW(st.btn_dl_toast as HWND, wide_msg.as_ptr());
                MoveWindow(
                    st.btn_dl_toast as HWND,
                    8,
                    cur_y + 3,
                    (width - 52).max(160),
                    DL_TOAST_HEIGHT - 6,
                    1,
                );
                ShowWindow(st.btn_dl_toast as HWND, 5);
                InvalidateRect(st.btn_dl_toast as HWND, null(), 0);
            }
        }
        if st.btn_dl_dismiss != 0 {
            unsafe {
                MoveWindow(
                    st.btn_dl_dismiss as HWND,
                    width - 36,
                    cur_y + 3,
                    28,
                    DL_TOAST_HEIGHT - 6,
                    1,
                );
                ShowWindow(st.btn_dl_dismiss as HWND, 5);
                InvalidateRect(st.btn_dl_dismiss as HWND, null(), 0);
            }
        }
    } else {
        for &ptr in &[st.btn_dl_toast, st.btn_dl_dismiss] {
            if ptr != 0 {
                unsafe {
                    ShowWindow(ptr as HWND, 0);
                }
            }
        }
    }
}

fn scale_px(val: i32, zoom_percent: u32) -> i32 {
    (val * zoom_percent as i32) / 100
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn win32_truncate_tab_label(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push_str("...");
            return out;
        }
        out.push(ch);
    }
    out
}

fn win32_format_tab_search_status(st: &PencereDurumu) -> String {
    let hits = st.state.search_open_tabs(&st.tab_search_query);
    if hits.is_empty() {
        return "0 eslesme".to_string();
    }
    let sel = st.tab_search_selected % hits.len();
    let hit = &hits[sel];
    let title = win32_truncate_tab_label(&hit.title, 20);
    let badge = if hit.is_active { "*" } else { "" };
    format!(
        "[{}/{}] #{}{}: {}",
        sel + 1,
        hits.len(),
        hit.index + 1,
        badge,
        title
    )
}

fn pencereyi_yenile(hwnd: HWND, st: &mut PencereDurumu) {
    st.suggest_urls.clear();
    let url_edit = st.url_edit as HWND;
    let wide_url = to_wide(st.state.display_url());
    let wide_title = to_wide(&st.state.window_title());
    let wide_reload = to_wide(st.state.reload_button_label());
    let bookmarked = st.state.is_current_bookmarked();
    let bm_label = if bookmarked { "★" } else { "☆" };
    let wide_bm = to_wide(bm_label);
    let wide_shield = to_wide(&st.state.shield_button_label());
    let wide_zoom = to_wide(&format!("%{}", st.state.zoom_percent()));
    let wide_find_info = to_wide(&st.state.find_status_text());
    let (sec_text, _) = st.state.security_badge();
    let wide_sec = to_wide(sec_text);

    let cur_url_key = (st.state.active_tab, st.state.display_url().to_string());
    let url_changed = LAST_SYNCED_URL_KEY
        .lock()
        .ok()
        .map(|mut prev| {
            if *prev != cur_url_key {
                *prev = cur_url_key;
                true
            } else {
                false
            }
        })
        .unwrap_or(true);

    unsafe {
        if url_changed {
            SUPPRESS_WIN32_URL_CHANGE.store(true, Ordering::SeqCst);
            SetWindowTextW(url_edit, wide_url.as_ptr());
            SUPPRESS_WIN32_URL_CHANGE.store(false, Ordering::SeqCst);
        }
        SetWindowTextW(hwnd, wide_title.as_ptr());
        for &(btn_ptr, label_w) in &[
            (st.btn_reload, wide_reload.as_ptr()),
            (st.btn_sec_badge, wide_sec.as_ptr()),
            (st.btn_bookmark_toggle, wide_bm.as_ptr()),
            (st.btn_shield, wide_shield.as_ptr()),
            (st.btn_zoom_reset, wide_zoom.as_ptr()),
        ] {
            if btn_ptr != 0 {
                SetWindowTextW(btn_ptr as HWND, label_w);
                InvalidateRect(btn_ptr as HWND, null(), 0);
            }
        }
        for &ptr in &[
            st.btn_new_tab,
            st.btn_go,
            st.btn_reader,
            st.btn_zoom_out,
            st.btn_zoom_in,
            st.btn_menu,
        ] {
            if ptr != 0 {
                InvalidateRect(ptr as HWND, null(), 0);
            }
        }
        if st.find_info_label != 0 {
            SetWindowTextW(st.find_info_label as HWND, wide_find_info.as_ptr());
            InvalidateRect(st.find_info_label as HWND, null(), 1);
        }
        if st.url_edit != 0 {
            InvalidateRect(st.url_edit as HWND, null(), 1);
        }
        if st.find_edit != 0 {
            InvalidateRect(st.find_edit as HWND, null(), 1);
        }
        if st.find_edit != 0 && st.state.is_find_open() {
            let edit_hwnd = st.find_edit as HWND;
            if read_window_text(edit_hwnd) != st.state.find_query() {
                let wide_q = to_wide(st.state.find_query());
                SetWindowTextW(edit_hwnd, wide_q.as_ptr());
            }
        }
        if st.tab_search_info_label != 0 {
            let wide_ts = to_wide(&win32_format_tab_search_status(st));
            SetWindowTextW(st.tab_search_info_label as HWND, wide_ts.as_ptr());
            InvalidateRect(st.tab_search_info_label as HWND, null(), 1);
        }
        if st.tab_search_edit != 0 {
            InvalidateRect(st.tab_search_edit as HWND, null(), 1);
        }
        if st.tab_search_edit != 0 && st.tab_search_open {
            let edit_hwnd = st.tab_search_edit as HWND;
            if read_window_text(edit_hwnd) != st.tab_search_query {
                let wide_q = to_wide(&st.tab_search_query);
                SetWindowTextW(edit_hwnd, wide_q.as_ptr());
            }
        }
        win32_relayout_bars(hwnd, st);
        let mut cur_x = 8i32;
        let show_close_x = st.state.tabs.len() > 1;
        for (idx, (&btn_ptr, &close_ptr)) in st
            .tab_buttons
            .iter()
            .zip(st.tab_close_buttons.iter())
            .enumerate()
        {
            let is_pinned = idx < st.state.tabs.len() && st.state.is_tab_pinned(idx);
            let tab_w = if is_pinned { 92 } else { 148 };
            let tab_x = cur_x;
            let main_w = if show_close_x && !is_pinned {
                tab_w - 22
            } else {
                tab_w
            };
            if idx < st.state.tabs.len() {
                cur_x += tab_w + 4;
            }
            if btn_ptr != 0 {
                let btn_hwnd = btn_ptr as HWND;
                if idx < st.state.tabs.len() {
                    let lbl = to_wide(&st.state.tab_label(idx));
                    SetWindowTextW(btn_hwnd, lbl.as_ptr());
                    MoveWindow(btn_hwnd, tab_x, 6, main_w, 32, 1);
                    ShowWindow(btn_hwnd, 5); // SW_SHOW
                    InvalidateRect(btn_hwnd, null(), 0);
                } else {
                    ShowWindow(btn_hwnd, 0); // SW_HIDE
                }
            }
            if close_ptr != 0 {
                let close_hwnd = close_ptr as HWND;
                if idx < st.state.tabs.len() && show_close_x && !is_pinned {
                    MoveWindow(close_hwnd, tab_x + main_w, 6, 22, 32, 1);
                    ShowWindow(close_hwnd, 5); // SW_SHOW
                    InvalidateRect(close_hwnd, null(), 0);
                } else {
                    ShowWindow(close_hwnd, 0); // SW_HIDE
                }
            }
        }
        if st.btn_new_tab != 0 {
            MoveWindow(st.btn_new_tab as HWND, cur_x + 2, 8, 28, 26, 1);
        }
        InvalidateRect(hwnd, null(), 1);
    }
}

fn win32_execute_menu_cmd(
    hwnd: HWND,
    cmd: usize,
    href_opt: Option<String>,
    img_opt: Option<String>,
    text_opt: Option<String>,
) {
    match cmd {
        ID_CTX_OPEN_TAB => {
            if let Some(url) = href_opt
                && let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
            {
                if st.state.tabs.len() < MAX_TAB_SLOTS {
                    st.state.new_tab_async(&url);
                } else {
                    let _ = st.state.start_navigate_async(&url, None, true);
                }
                pencereyi_yenile(hwnd, st);
            }
        }
        ID_CTX_OPEN_IMAGE_NEW_TAB => {
            if let Some(raw_url) = img_opt
                && let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
            {
                let resolved = st.state.resolve_target_url(&raw_url).unwrap_or(raw_url);
                if st.state.tabs.len() < MAX_TAB_SLOTS {
                    st.state.new_tab_async(&resolved);
                } else {
                    let _ = st.state.start_navigate_async(&resolved, None, true);
                }
                pencereyi_yenile(hwnd, st);
            }
        }
        ID_CTX_COPY_LINK => {
            if let Some(url) = href_opt {
                unsafe {
                    win32_copy_to_clipboard(hwnd, &url);
                }
            }
        }
        ID_CTX_COPY_IMG => {
            if let Some(url) = img_opt {
                unsafe {
                    win32_copy_to_clipboard(hwnd, &url);
                }
            }
        }
        ID_CTX_COPY_TEXT => {
            if let Some(txt) = text_opt {
                unsafe {
                    win32_copy_to_clipboard(hwnd, &txt);
                }
            }
        }
        ID_CTX_READER => {
            if let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
                && st.state.toggle_reader_mode_async()
            {
                pencereyi_yenile(hwnd, st);
            }
        }
        ID_CTX_DL_HREF | ID_CTX_DL_IMG => {
            let dl_url = if cmd == ID_CTX_DL_IMG { img_opt } else { href_opt };
            if let Some(url) = dl_url {
                let suggested = win32_suggested_name(&url, "indirilen-dosya.bin");
                if let Some(path) = win32_prompt_file_dialog(
                    hwnd,
                    true,
                    "Dosyayi Farkli Kaydet",
                    Some(&suggested),
                ) && let Ok(mut guard) = DURUM.lock()
                    && let Some(st) = guard.as_mut()
                {
                    let _ = st.state.start_download_async(&url, Some(path));
                    pencereyi_yenile(hwnd, st);
                }
            }
        }
        ID_CTX_SAVE_PAGE => win32_save_page_with_dialog(hwnd),
        ID_CTX_OPEN_FILE => win32_open_file_with_dialog(hwnd),
        ID_CTX_IMPORT_BOOKMARKS => win32_import_bookmarks_with_dialog(hwnd),
        ID_BTN_BOOKMARKS_PAGE => {
            sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/yer-imleri", true);
        }
        ID_CTX_HISTORY => {
            sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/gecmis", true);
        }
        ID_CTX_DOWNLOADS => {
            sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/indirilenler", true);
        }
        ID_CTX_VIEW_SOURCE => {
            let cur = DURUM
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| s.state.current_url().to_string()))
                .unwrap_or_default();
            if !cur.is_empty() && !cur.starts_with("view-source:") {
                sayfayi_yukle_ve_yenile(hwnd, &format!("view-source:{cur}"), true);
            }
        }
        ID_CTX_DEVTOOLS => {
            sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/gelistirici", true);
        }
        ID_CTX_SETTINGS => {
            sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/ayarlar", true);
        }
        ID_CTX_NEW_INCOGNITO_TAB => {
            if let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
                && st.state.tabs.len() < MAX_TAB_SLOTS
            {
                st.state.new_incognito_tab_home();
                pencereyi_yenile(hwnd, st);
            }
        }
        ID_CTX_TOGGLE_BOOKMARKS_BAR => {
            if let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
            {
                st.state.toggle_bookmarks_bar();
                pencereyi_yenile(hwnd, st);
            }
        }
        ID_CTX_TAB_SEARCH => {
            let focus_edit = if let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
            {
                st.tab_search_open = true;
                st.tab_search_query.clear();
                st.tab_search_selected = 0;
                pencereyi_yenile(hwnd, st);
                Some(st.tab_search_edit as HWND)
            } else {
                None
            };
            if let Some(edit_hwnd) = focus_edit
                && !edit_hwnd.is_null()
            {
                unsafe {
                    SetFocus(edit_hwnd);
                }
            }
        }
        _ => {}
    }
}

unsafe fn draw_owner_chrome_button(dis: &DRAWITEMSTRUCT) {
    let ctl_id = dis.ctl_id as usize;
    let is_pressed = (dis.item_state & ODS_SELECTED) != 0;
    let (active_tab_idx, bookmarked, shield_on, reader_on, zoom_pct, sec_kind, is_dark) = DURUM
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref().map(|st| {
                (
                    st.state.active_tab,
                    st.state.is_current_bookmarked(),
                    st.state.is_current_site_shield_enabled(),
                    st.state.is_reader_mode(),
                    st.state.zoom_percent(),
                    st.state.security_badge().1,
                    st.state.is_dark_theme(),
                )
            })
        })
        .unwrap_or((0, false, true, false, "local", false));

    let mut rc = dis.rc_item;
    let hdc = dis.h_dc;
    let text_str = read_window_text(dis.hwnd_item);
    let text_w = to_wide(&text_str);

    let is_tab = (ID_BTN_TAB_BASE..ID_BTN_TAB_BASE + MAX_TAB_SLOTS).contains(&ctl_id);
    let is_tab_close =
        (ID_BTN_TAB_CLOSE_BASE..ID_BTN_TAB_CLOSE_BASE + MAX_TAB_SLOTS).contains(&ctl_id);
    let is_active_tab = (is_tab && (ctl_id - ID_BTN_TAB_BASE) == active_tab_idx)
        || (is_tab_close && (ctl_id - ID_BTN_TAB_CLOSE_BASE) == active_tab_idx);
    let is_tab_action = ctl_id == ID_BTN_NEW_TAB;
    let is_siteinfo = ctl_id == ID_BTN_SITEINFO_TEXT
        || ctl_id == ID_BTN_SITEINFO_SHIELD
        || ctl_id == ID_BTN_SITEINFO_SETTINGS
        || ctl_id == ID_BTN_SITEINFO_CLOSE;
    let is_suggest =
        (ID_BTN_SUGGEST_BASE..ID_BTN_SUGGEST_BASE + MAX_OMNIBOX_SUGGESTIONS).contains(&ctl_id);
    let is_bm_bar =
        (ID_BTN_BM_BAR_BASE..ID_BTN_BM_BAR_BASE + MAX_BOOKMARK_BAR_ITEMS).contains(&ctl_id);
    let is_dl_bar = ctl_id == ID_BTN_DL_OPEN || ctl_id == ID_BTN_DL_DISMISS;

    let backdrop_c = if is_tab || is_tab_close || is_tab_action {
        if is_dark { rgb(11, 17, 32) } else { rgb(226, 232, 240) }
    } else if is_bm_bar {
        if is_dark { rgb(17, 24, 39) } else { rgb(248, 250, 252) }
    } else if is_siteinfo {
        if is_dark { rgb(15, 23, 42) } else { rgb(239, 246, 255) }
    } else if is_suggest {
        if is_dark { rgb(15, 23, 42) } else { rgb(248, 250, 252) }
    } else if is_dl_bar {
        if is_dark { rgb(6, 78, 59) } else { rgb(236, 253, 245) }
    } else if is_bm_bar {
        if is_dark { rgb(17, 24, 39) } else { rgb(248, 250, 252) }
    } else if is_dark {
        rgb(30, 41, 59)
    } else {
        rgb(255, 255, 255)
    };
    let (fill_c, border_c, fg_c, rad) = if is_tab_close {
        (
            if is_active_tab {
                if is_dark { rgb(30, 41, 59) } else { rgb(255, 255, 255) }
            } else if is_pressed {
                if is_dark { rgb(127, 29, 29) } else { rgb(254, 226, 226) }
            } else if is_dark {
                rgb(15, 23, 42)
            } else {
                rgb(226, 232, 240)
            },
            None,
            if is_pressed {
                if is_dark { rgb(252, 165, 165) } else { rgb(220, 38, 38) }
            } else if is_dark {
                rgb(148, 163, 184)
            } else {
                rgb(100, 116, 139)
            },
            6,
        )
    } else if is_active_tab {
        if is_dark {
            (rgb(30, 41, 59), Some(rgb(51, 65, 85)), rgb(248, 250, 252), 10)
        } else {
            (rgb(255, 255, 255), Some(rgb(203, 213, 225)), rgb(15, 23, 42), 10)
        }
    } else if is_tab {
        if is_dark {
            (
                if is_pressed { rgb(30, 41, 59) } else { rgb(15, 23, 42) },
                None,
                rgb(148, 163, 184),
                10,
            )
        } else {
            (
                if is_pressed { rgb(203, 213, 225) } else { rgb(226, 232, 240) },
                None,
                rgb(71, 85, 105),
                10,
            )
        }
    } else if is_tab_action {
        if is_dark {
            (
                if is_pressed { rgb(51, 65, 85) } else { rgb(30, 41, 59) },
                None,
                rgb(226, 232, 240),
                14,
            )
        } else {
            (
                if is_pressed { rgb(203, 213, 225) } else { rgb(226, 232, 240) },
                None,
                rgb(51, 65, 85),
                14,
            )
        }
    } else if ctl_id == ID_BTN_SEC_BADGE {
        if is_dark {
            match sec_kind {
                "safe" => (rgb(6, 78, 59), Some(rgb(16, 185, 129)), rgb(167, 243, 208), 14),
                "local" => (rgb(30, 58, 138), Some(rgb(59, 130, 246)), rgb(191, 219, 254), 14),
                _ => (rgb(120, 53, 15), Some(rgb(217, 119, 6)), rgb(253, 230, 138), 14),
            }
        } else {
            match sec_kind {
                "safe" => (rgb(236, 253, 245), Some(rgb(167, 243, 208)), rgb(6, 95, 70), 14),
                "local" => (rgb(239, 246, 255), Some(rgb(191, 219, 254)), rgb(30, 64, 175), 14),
                _ => (rgb(254, 243, 199), Some(rgb(253, 230, 138)), rgb(146, 64, 14), 14),
            }
        }
    } else if ctl_id == ID_BTN_READER {
        if is_dark {
            if reader_on {
                (rgb(23, 37, 84), Some(rgb(37, 99, 235)), rgb(147, 197, 253), 10)
            } else {
                (rgb(15, 23, 42), Some(rgb(51, 65, 85)), rgb(203, 213, 225), 10)
            }
        } else if reader_on {
            (rgb(219, 234, 254), Some(rgb(147, 197, 253)), rgb(29, 78, 216), 10)
        } else {
            (rgb(248, 250, 252), Some(rgb(226, 232, 240)), rgb(71, 85, 105), 10)
        }
    } else if ctl_id == ID_BTN_SHIELD {
        if is_dark {
            if shield_on {
                (rgb(6, 78, 59), Some(rgb(16, 185, 129)), rgb(167, 243, 208), 14)
            } else {
                (rgb(127, 29, 29), Some(rgb(239, 68, 68)), rgb(254, 202, 202), 14)
            }
        } else if shield_on {
            (rgb(236, 253, 245), Some(rgb(167, 243, 208)), rgb(6, 95, 70), 14)
        } else {
            (rgb(254, 242, 242), Some(rgb(254, 202, 202)), rgb(153, 27, 27), 14)
        }
    } else if ctl_id == ID_BTN_BOOKMARK_TOGGLE {
        if is_dark {
            (
                if is_pressed { rgb(51, 65, 85) } else { rgb(15, 23, 42) },
                Some(rgb(51, 65, 85)),
                if bookmarked { rgb(251, 191, 36) } else { rgb(203, 213, 225) },
                10,
            )
        } else {
            (
                if is_pressed { rgb(241, 245, 249) } else { rgb(248, 250, 252) },
                Some(rgb(226, 232, 240)),
                if bookmarked { rgb(217, 119, 6) } else { rgb(71, 85, 105) },
                10,
            )
        }
    } else if ctl_id == ID_BTN_SITEINFO_TEXT {
        if is_dark {
            (rgb(15, 23, 42), None, rgb(191, 219, 254), 6)
        } else {
            (rgb(239, 246, 255), None, rgb(30, 64, 175), 6)
        }
    } else if ctl_id == ID_BTN_SITEINFO_SETTINGS || ctl_id == ID_BTN_SITEINFO_SHIELD {
        if is_dark {
            (
                if is_pressed { rgb(51, 65, 85) } else { rgb(30, 41, 59) },
                Some(rgb(71, 85, 105)),
                rgb(226, 232, 240),
                8,
            )
        } else {
            (
                if is_pressed { rgb(219, 234, 254) } else { rgb(255, 255, 255) },
                Some(rgb(191, 219, 254)),
                rgb(30, 64, 175),
                8,
            )
        }
    } else if ctl_id == ID_BTN_SITEINFO_CLOSE {
        if is_dark {
            (
                if is_pressed { rgb(51, 65, 85) } else { rgb(30, 41, 59) },
                None,
                rgb(148, 163, 184),
                6,
            )
        } else {
            (
                if is_pressed { rgb(191, 219, 254) } else { rgb(219, 234, 254) },
                None,
                rgb(30, 64, 175),
                6,
            )
        }
    } else if is_suggest {
        if is_dark {
            (
                if is_pressed { rgb(30, 58, 138) } else { rgb(30, 41, 59) },
                Some(rgb(51, 65, 85)),
                rgb(226, 232, 240),
                12,
            )
        } else {
            (
                if is_pressed { rgb(219, 234, 254) } else { rgb(241, 245, 249) },
                Some(rgb(203, 213, 225)),
                rgb(30, 41, 59),
                12,
            )
        }
    } else if ctl_id == ID_BTN_DL_OPEN {
        if is_dark {
            (
                if is_pressed { rgb(4, 120, 87) } else { rgb(6, 95, 70) },
                Some(rgb(16, 185, 129)),
                rgb(236, 253, 245),
                8,
            )
        } else {
            (
                if is_pressed { rgb(209, 250, 229) } else { rgb(236, 253, 245) },
                Some(rgb(167, 243, 208)),
                rgb(6, 95, 70),
                8,
            )
        }
    } else if ctl_id == ID_BTN_DL_DISMISS {
        if is_dark {
            (
                if is_pressed { rgb(4, 120, 87) } else { rgb(6, 95, 70) },
                None,
                rgb(167, 243, 208),
                6,
            )
        } else {
            (
                if is_pressed { rgb(167, 243, 208) } else { rgb(209, 250, 229) },
                None,
                rgb(6, 95, 70),
                6,
            )
        }
    } else if is_bm_bar {
        if is_dark {
            (
                if is_pressed { rgb(30, 41, 59) } else { rgb(17, 24, 39) },
                None,
                rgb(203, 213, 225),
                8,
            )
        } else {
            (
                if is_pressed { rgb(226, 232, 240) } else { rgb(248, 250, 252) },
                None,
                rgb(51, 65, 85),
                8,
            )
        }
    } else if ctl_id == ID_BTN_ZOOM_RESET && zoom_pct != 100 {
        if is_dark {
            (rgb(30, 58, 138), Some(rgb(56, 189, 248)), rgb(186, 230, 253), 12)
        } else {
            (rgb(219, 234, 254), Some(rgb(147, 197, 253)), rgb(29, 78, 216), 12)
        }
    } else if is_dark {
        (
            if is_pressed { rgb(51, 65, 85) } else { rgb(15, 23, 42) },
            Some(rgb(51, 65, 85)),
            rgb(241, 245, 249),
            10,
        )
    } else {
        (
            if is_pressed { rgb(226, 232, 240) } else { rgb(248, 250, 252) },
            Some(rgb(226, 232, 240)),
            rgb(30, 41, 59),
            10,
        )
    };

    unsafe {
        let back_br = CreateSolidBrush(backdrop_c);
        FillRect(hdc, &rc, back_br);
        DeleteObject(back_br as HGDIOBJ);

        let fill_br = CreateSolidBrush(fill_c);
        let pen = match border_c {
            Some(bc) => CreatePen(PS_SOLID, 1, bc),
            None => GetStockObject(NULL_PEN),
        };
        let old_b = SelectObject(hdc, fill_br as HGDIOBJ);
        let old_p = SelectObject(hdc, pen);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, rad, rad);
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        if border_c.is_some() {
            DeleteObject(pen);
        }
        DeleteObject(fill_br as HGDIOBJ);

        if is_active_tab {
            let accent = RECT {
                left: if is_tab_close { rc.left } else { rc.left + 6 },
                top: rc.top + 1,
                right: if is_tab_close { rc.right - 4 } else { rc.right - 6 },
                bottom: rc.top + 3,
            };
            let ac_c = if is_dark { rgb(56, 189, 248) } else { rgb(37, 99, 235) };
            let ac_br = CreateSolidBrush(ac_c);
            FillRect(hdc, &accent, ac_br);
            DeleteObject(ac_br as HGDIOBJ);
        }

        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, fg_c);
        let draw_flags = if ctl_id == ID_BTN_SITEINFO_TEXT {
            rc.left += 8;
            DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS
        } else {
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS
        };
        DrawTextW(
            hdc,
            text_w.as_ptr(),
            (text_w.len() - 1) as i32,
            &mut rc,
            draw_flags,
        );
    }
}

fn sayfayi_istekle_yukle_ve_yenile(
    hwnd: HWND,
    adres: &str,
    post_body: Option<&str>,
    gecmise_ekle: bool,
) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 880,
        bottom: 640,
    };
    unsafe {
        GetClientRect(hwnd, &mut rc);
    }
    let viewport_w = (rc.right - rc.left).max(400) as u32;

    if let Ok(mut guard) = DURUM.lock()
        && let Some(st) = guard.as_mut()
    {
        st.state.viewport_width = viewport_w;
        let _ = st.state.start_navigate_async(adres, post_body, gecmise_ekle);
        pencereyi_yenile(hwnd, st);
    }
}

fn sayfayi_yukle_ve_yenile(hwnd: HWND, adres: &str, gecmise_ekle: bool) {
    sayfayi_istekle_yukle_ve_yenile(hwnd, adres, None, gecmise_ekle);
}

fn win32_sayfa_eylemi_uygula(hwnd: HWND, action: ClickAction) {
    match action {
        ClickAction::Navigate(yeni_adres) => {
            sayfayi_istekle_yukle_ve_yenile(hwnd, &yeni_adres, None, true);
        }
        ClickAction::SubmitPost { url, body } => {
            sayfayi_istekle_yukle_ve_yenile(hwnd, &url, Some(&body), true);
        }
        ClickAction::Redraw | ClickAction::None => {}
    }
}

fn win32_open_link_new_tab_at(hwnd: HWND, click_x: i32, click_y: i32) -> bool {
    if let Ok(mut guard) = DURUM.lock()
        && let Some(st) = guard.as_mut()
    {
        let top_y = top_canvas_offset(st);
        if click_y < top_y {
            return false;
        }
        let cy = click_y - top_y;
        let opened = if st.state.tabs.len() < MAX_TAB_SLOTS {
            st.state.open_link_in_new_tab_at(click_x, cy)
        } else if let Some(url) = st.state.link_url_at(click_x, cy) {
            let _ = st.state.start_navigate_async(&url, None, true);
            true
        } else {
            false
        };
        if opened {
            pencereyi_yenile(hwnd, st);
        }
        opened
    } else {
        false
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            unsafe {
                let hinst = GetModuleHandleW(null());
                let ui_font = CreateFontW(
                    -15,
                    0,
                    0,
                    0,
                    FW_NORMAL,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    DEFAULT_PITCH,
                    to_wide("Segoe UI").as_ptr(),
                );

                // 1. SATIR: Modern Sekme Şeridi (Y = 6..38)
                let mut tab_buttons = [0usize; MAX_TAB_SLOTS];
                let mut tab_close_buttons = [0usize; MAX_TAB_SLOTS];
                for idx in 0..MAX_TAB_SLOTS {
                    let tab_btn = CreateWindowExW(
                        0,
                        to_wide("BUTTON").as_ptr(),
                        to_wide(&format!("Sekme {}", idx + 1)).as_ptr(),
                        WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                        8 + (idx as i32 * 152),
                        6,
                        126,
                        32,
                        hwnd,
                        (ID_BTN_TAB_BASE + idx) as HMENU,
                        hinst,
                        null_mut(),
                    );
                    SendMessageW(tab_btn, WM_SETFONT, ui_font as WPARAM, 1);
                    tab_buttons[idx] = tab_btn as usize;

                    let close_btn = CreateWindowExW(
                        0,
                        to_wide("BUTTON").as_ptr(),
                        to_wide("×").as_ptr(),
                        WS_CHILD | BS_OWNERDRAW,
                        8 + (idx as i32 * 152) + 126,
                        6,
                        22,
                        32,
                        hwnd,
                        (ID_BTN_TAB_CLOSE_BASE + idx) as HMENU,
                        hinst,
                        null_mut(),
                    );
                    SendMessageW(close_btn, WM_SETFONT, ui_font as WPARAM, 1);
                    tab_close_buttons[idx] = close_btn as usize;
                }

                let btn_new_tab = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("+").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    162,
                    8,
                    28,
                    26,
                    hwnd,
                    ID_BTN_NEW_TAB as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_new_tab, WM_SETFONT, ui_font as WPARAM, 1);

                // 2. SATIR: Modern Omnibox ve Gezinme Çubuğu (Y = 42..72)
                let btn_back = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("◀").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    8,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_BACK as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_back, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_forward = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("▶").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    44,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_FORWARD as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_forward, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_reload = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("↻").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    80,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_RELOAD as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_reload, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_home = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("⌂").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    116,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_HOME as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_home, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_sec_badge = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("⌂ Yerel").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    154,
                    42,
                    74,
                    28,
                    hwnd,
                    ID_BTN_SEC_BADGE as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_sec_badge, WM_SETFONT, ui_font as WPARAM, 1);

                // Adres Çubuğu (Omnibox)
                let url_edit = CreateWindowExW(
                    0,
                    to_wide("EDIT").as_ptr(),
                    to_wide("http://anka.local/hosgeldiniz").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL,
                    232,
                    42,
                    444,
                    28,
                    hwnd,
                    ID_URL_EDIT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(url_edit, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_go = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("→").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    682,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_GO as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_go, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_bookmark_toggle = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("☆").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    718,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_BOOKMARK_TOGGLE as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_bookmark_toggle, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_reader = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("Oku").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    754,
                    42,
                    38,
                    28,
                    hwnd,
                    ID_BTN_READER as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_reader, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_shield = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("🛡 Kalkan").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    754,
                    42,
                    94,
                    28,
                    hwnd,
                    ID_BTN_SHIELD as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_shield, WM_SETFONT, ui_font as WPARAM, 1);

                // 3. SATIR: Sayfa İçi Arama Çubuğu (`Ctrl+F`, varsayılan gizli)
                let find_label = CreateWindowExW(
                    0,
                    to_wide("STATIC").as_ptr(),
                    to_wide("Ara (Ctrl+F):").as_ptr(),
                    WS_CHILD,
                    8,
                    TOOLBAR_HEIGHT + 6,
                    90,
                    22,
                    hwnd,
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                SendMessageW(find_label, WM_SETFONT, ui_font as WPARAM, 1);

                let find_edit = CreateWindowExW(
                    0,
                    to_wide("EDIT").as_ptr(),
                    to_wide("").as_ptr(),
                    WS_CHILD | WS_BORDER | ES_AUTOHSCROLL,
                    102,
                    TOOLBAR_HEIGHT + 3,
                    500,
                    26,
                    hwnd,
                    ID_FIND_EDIT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(find_edit, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_find_prev = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("< Onceki").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    608,
                    TOOLBAR_HEIGHT + 3,
                    70,
                    26,
                    hwnd,
                    ID_BTN_FIND_PREV as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_find_prev, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_find_next = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("Sonraki >").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    682,
                    TOOLBAR_HEIGHT + 3,
                    74,
                    26,
                    hwnd,
                    ID_BTN_FIND_NEXT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_find_next, WM_SETFONT, ui_font as WPARAM, 1);

                let find_info_label = CreateWindowExW(
                    0,
                    to_wide("STATIC").as_ptr(),
                    to_wide("Aramak icin yazin").as_ptr(),
                    WS_CHILD,
                    762,
                    TOOLBAR_HEIGHT + 6,
                    92,
                    22,
                    hwnd,
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                SendMessageW(find_info_label, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_find_close = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("X Kapat").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    858,
                    TOOLBAR_HEIGHT + 3,
                    68,
                    26,
                    hwnd,
                    ID_BTN_FIND_CLOSE as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_find_close, WM_SETFONT, ui_font as WPARAM, 1);

                // 3b. SATIR: Hızlı Sekme Arama Çubuğu (`Ctrl+Shift+A`, varsayılan gizli)
                let tab_search_label = CreateWindowExW(
                    0,
                    to_wide("STATIC").as_ptr(),
                    to_wide("Sekme Ara (Ctrl+Shift+A):").as_ptr(),
                    WS_CHILD,
                    8,
                    TOOLBAR_HEIGHT + 6,
                    122,
                    22,
                    hwnd,
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                SendMessageW(tab_search_label, WM_SETFONT, ui_font as WPARAM, 1);

                let tab_search_edit = CreateWindowExW(
                    0,
                    to_wide("EDIT").as_ptr(),
                    to_wide("").as_ptr(),
                    WS_CHILD | WS_BORDER | ES_AUTOHSCROLL,
                    134,
                    TOOLBAR_HEIGHT + 3,
                    380,
                    26,
                    hwnd,
                    ID_TAB_SEARCH_EDIT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(tab_search_edit, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_tab_search_prev = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("<").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    520,
                    TOOLBAR_HEIGHT + 3,
                    40,
                    26,
                    hwnd,
                    ID_BTN_TAB_SEARCH_PREV as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_tab_search_prev, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_tab_search_next = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide(">").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    564,
                    TOOLBAR_HEIGHT + 3,
                    40,
                    26,
                    hwnd,
                    ID_BTN_TAB_SEARCH_NEXT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_tab_search_next, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_tab_search_go = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("Gec").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    608,
                    TOOLBAR_HEIGHT + 3,
                    56,
                    26,
                    hwnd,
                    ID_BTN_TAB_SEARCH_GO as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_tab_search_go, WM_SETFONT, ui_font as WPARAM, 1);

                let tab_search_info_label = CreateWindowExW(
                    0,
                    to_wide("STATIC").as_ptr(),
                    to_wide("").as_ptr(),
                    WS_CHILD,
                    670,
                    TOOLBAR_HEIGHT + 6,
                    174,
                    22,
                    hwnd,
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                SendMessageW(tab_search_info_label, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_tab_search_close = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("Kapat").as_ptr(),
                    WS_CHILD | BS_PUSHBUTTON,
                    848,
                    TOOLBAR_HEIGHT + 3,
                    56,
                    26,
                    hwnd,
                    ID_BTN_TAB_SEARCH_CLOSE as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_tab_search_close, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_zoom_out = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("-").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    852,
                    42,
                    26,
                    28,
                    hwnd,
                    ID_BTN_ZOOM_OUT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_zoom_out, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_zoom_reset = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("%100").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    880,
                    42,
                    46,
                    28,
                    hwnd,
                    ID_BTN_ZOOM_RESET as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_zoom_reset, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_zoom_in = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("+").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    928,
                    42,
                    26,
                    28,
                    hwnd,
                    ID_BTN_ZOOM_IN as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_zoom_in, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_menu = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("☰").as_ptr(),
                    WS_CHILD | WS_VISIBLE | BS_OWNERDRAW,
                    958,
                    42,
                    32,
                    28,
                    hwnd,
                    ID_BTN_MENU as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_menu, WM_SETFONT, ui_font as WPARAM, 1);

                let mut bm_bar_buttons = [0usize; MAX_BOOKMARK_BAR_ITEMS];
                for (bidx, slot) in bm_bar_buttons.iter_mut().enumerate() {
                    let bbtn = CreateWindowExW(
                        0,
                        to_wide("BUTTON").as_ptr(),
                        to_wide("").as_ptr(),
                        WS_CHILD | BS_OWNERDRAW,
                        8,
                        TOOLBAR_HEIGHT + 3,
                        120,
                        BOOKMARKS_BAR_HEIGHT - 6,
                        hwnd,
                        (ID_BTN_BM_BAR_BASE + bidx) as HMENU,
                        hinst,
                        null_mut(),
                    );
                    SendMessageW(bbtn, WM_SETFONT, ui_font as WPARAM, 1);
                    *slot = bbtn as usize;
                }

                let mut suggest_buttons = [0usize; MAX_OMNIBOX_SUGGESTIONS];
                for (sidx, slot) in suggest_buttons.iter_mut().enumerate() {
                    let sbtn = CreateWindowExW(
                        0,
                        to_wide("BUTTON").as_ptr(),
                        to_wide("").as_ptr(),
                        WS_CHILD | BS_OWNERDRAW,
                        8,
                        TOOLBAR_HEIGHT + 3,
                        180,
                        SUGGEST_BAR_HEIGHT - 6,
                        hwnd,
                        (ID_BTN_SUGGEST_BASE + sidx) as HMENU,
                        hinst,
                        null_mut(),
                    );
                    SendMessageW(sbtn, WM_SETFONT, ui_font as WPARAM, 1);
                    *slot = sbtn as usize;
                }

                let btn_dl_toast = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("").as_ptr(),
                    WS_CHILD | BS_OWNERDRAW,
                    8,
                    TOOLBAR_HEIGHT + 3,
                    720,
                    DL_TOAST_HEIGHT - 6,
                    hwnd,
                    ID_BTN_DL_OPEN as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_dl_toast, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_dl_dismiss = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("×").as_ptr(),
                    WS_CHILD | BS_OWNERDRAW,
                    736,
                    TOOLBAR_HEIGHT + 3,
                    28,
                    DL_TOAST_HEIGHT - 6,
                    hwnd,
                    ID_BTN_DL_DISMISS as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_dl_dismiss, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_siteinfo_text = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("").as_ptr(),
                    WS_CHILD | BS_OWNERDRAW,
                    8,
                    TOOLBAR_HEIGHT + 3,
                    760,
                    SITE_INFO_BAR_HEIGHT - 6,
                    hwnd,
                    ID_BTN_SITEINFO_TEXT as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_siteinfo_text, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_siteinfo_shield = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("Bu Sitede Kalkan: Kapat").as_ptr(),
                    WS_CHILD | BS_OWNERDRAW,
                    624,
                    TOOLBAR_HEIGHT + 3,
                    144,
                    SITE_INFO_BAR_HEIGHT - 6,
                    hwnd,
                    ID_BTN_SITEINFO_SHIELD as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_siteinfo_shield, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_siteinfo_settings = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("Ayarlar").as_ptr(),
                    WS_CHILD | BS_OWNERDRAW,
                    774,
                    TOOLBAR_HEIGHT + 3,
                    72,
                    SITE_INFO_BAR_HEIGHT - 6,
                    hwnd,
                    ID_BTN_SITEINFO_SETTINGS as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_siteinfo_settings, WM_SETFONT, ui_font as WPARAM, 1);

                let btn_siteinfo_close = CreateWindowExW(
                    0,
                    to_wide("BUTTON").as_ptr(),
                    to_wide("×").as_ptr(),
                    WS_CHILD | BS_OWNERDRAW,
                    852,
                    TOOLBAR_HEIGHT + 3,
                    28,
                    SITE_INFO_BAR_HEIGHT - 6,
                    hwnd,
                    ID_BTN_SITEINFO_CLOSE as HMENU,
                    hinst,
                    null_mut(),
                );
                SendMessageW(btn_siteinfo_close, WM_SETFONT, ui_font as WPARAM, 1);

                if let Ok(mut guard) = DURUM.lock()
                    && let Some(st) = guard.as_mut()
                {
                    st.tab_buttons = tab_buttons;
                    st.tab_close_buttons = tab_close_buttons;
                    st.bm_bar_buttons = bm_bar_buttons;
                    st.suggest_buttons = suggest_buttons;
                    st.btn_new_tab = btn_new_tab as usize;
                    st.btn_reload = btn_reload as usize;
                    st.btn_sec_badge = btn_sec_badge as usize;
                    st.btn_bookmark_toggle = btn_bookmark_toggle as usize;
                    st.btn_reader = btn_reader as usize;
                    st.btn_shield = btn_shield as usize;
                    st.btn_zoom_out = btn_zoom_out as usize;
                    st.btn_zoom_reset = btn_zoom_reset as usize;
                    st.btn_zoom_in = btn_zoom_in as usize;
                    st.btn_menu = btn_menu as usize;
                    st.url_edit = url_edit as usize;
                    st.btn_go = btn_go as usize;
                    st.find_label = find_label as usize;
                    st.find_edit = find_edit as usize;
                    st.btn_find_prev = btn_find_prev as usize;
                    st.btn_find_next = btn_find_next as usize;
                    st.find_info_label = find_info_label as usize;
                    st.btn_find_close = btn_find_close as usize;
                    st.tab_search_label = tab_search_label as usize;
                    st.tab_search_edit = tab_search_edit as usize;
                    st.btn_tab_search_prev = btn_tab_search_prev as usize;
                    st.btn_tab_search_next = btn_tab_search_next as usize;
                    st.btn_tab_search_go = btn_tab_search_go as usize;
                    st.tab_search_info_label = tab_search_info_label as usize;
                    st.btn_tab_search_close = btn_tab_search_close as usize;
                    st.btn_dl_toast = btn_dl_toast as usize;
                    st.btn_dl_dismiss = btn_dl_dismiss as usize;
                    st.btn_siteinfo_text = btn_siteinfo_text as usize;
                    st.btn_siteinfo_shield = btn_siteinfo_shield as usize;
                    st.btn_siteinfo_settings = btn_siteinfo_settings as usize;
                    st.btn_siteinfo_close = btn_siteinfo_close as usize;
                    pencereyi_yenile(hwnd, st);
                }
                SetTimer(hwnd, ID_TIMER_ASYNC, 100, null());
            }
            0
        }

        WM_DRAWITEM => {
            if lparam != 0 {
                unsafe {
                    let dis = &*(lparam as *const DRAWITEMSTRUCT);
                    draw_owner_chrome_button(dis);
                }
                return 1;
            }
            0
        }

        WM_SIZE => {
            unsafe {
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut rc);
                let width = rc.right - rc.left;

                if let Ok(mut guard) = DURUM.lock()
                    && let Some(st) = guard.as_mut()
                {
                    if width > 240 {
                        let _ = st.state.set_viewport_width(width as u32);
                    }
                    if st.btn_sec_badge != 0 {
                        MoveWindow(st.btn_sec_badge as HWND, 154, 42, 74, 28, 1);
                    }
                    let edit_w = (width - 232 - 356).max(120);
                    MoveWindow(st.url_edit as HWND, 232, 42, edit_w, 28, 1);
                    let rx = 232 + edit_w + 6;
                    MoveWindow(st.btn_go as HWND, rx, 42, 32, 28, 1);
                    MoveWindow(st.btn_bookmark_toggle as HWND, rx + 36, 42, 32, 28, 1);
                    if st.btn_reader != 0 {
                        MoveWindow(st.btn_reader as HWND, rx + 72, 42, 38, 28, 1);
                    }
                    MoveWindow(st.btn_shield as HWND, rx + 114, 42, 94, 28, 1);
                    MoveWindow(st.btn_zoom_out as HWND, rx + 212, 42, 26, 28, 1);
                    MoveWindow(st.btn_zoom_reset as HWND, rx + 240, 42, 46, 28, 1);
                    MoveWindow(st.btn_zoom_in as HWND, rx + 288, 42, 26, 28, 1);
                    if st.btn_menu != 0 {
                        MoveWindow(st.btn_menu as HWND, rx + 318, 42, 32, 28, 1);
                    }
                    win32_relayout_bars(hwnd, st);
                }
                InvalidateRect(hwnd, null(), 1);
            }
            0
        }

        WM_COMMAND => {
            let control_id = wparam & 0xFFFF;
            match control_id {
                ID_BTN_GO => {
                    let adres = {
                        let url_edit = DURUM
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().map(|s| s.url_edit as HWND));
                        if let Some(edit_hwnd) = url_edit {
                            let mut buf = [0u16; 1024];
                            let len = unsafe {
                                GetWindowTextW(edit_hwnd, buf.as_mut_ptr(), buf.len() as i32)
                            };
                            String::from_utf16_lossy(&buf[..len.max(0) as usize])
                        } else {
                            String::new()
                        }
                    };
                    let hedef = DURUM
                        .lock()
                        .ok()
                        .and_then(|mut g| {
                            g.as_mut().map(|s| {
                                s.state.blur_input();
                                s.suggest_urls.clear();
                                s.state.resolve_omnibox_address(&adres)
                            })
                        })
                        .unwrap_or_default();
                    if !hedef.is_empty() {
                        unsafe {
                            SetFocus(hwnd);
                        }
                        sayfayi_yukle_ve_yenile(hwnd, &hedef, true);
                    }
                }
                ID_BTN_BACK => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.go_back_async()
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_FORWARD => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.go_forward_async()
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_RELOAD => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.reload_or_stop_async()
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_HOME => {
                    let home = DURUM
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|s| s.state.home_url().to_string()))
                        .unwrap_or_else(|| "http://anka.local/hosgeldiniz".to_string());
                    sayfayi_yukle_ve_yenile(hwnd, &home, true);
                }
                ID_BTN_MENU => {
                    let chosen = unsafe {
                        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                        GetClientRect(hwnd, &mut rc);
                        let mut pt = POINT { x: (rc.right - 12).max(40), y: TOOLBAR_HEIGHT - 4 };
                        ClientToScreen(hwnd, &mut pt);
                        let menu = CreatePopupMenu();
                        AppendMenuW(menu, MF_STRING, ID_CTX_NEW_INCOGNITO_TAB, to_wide("Yeni Gizli Sekme (Ctrl+Shift+N)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_READER, to_wide("Okuma Modu (F9)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_TOGGLE_BOOKMARKS_BAR, to_wide("Yer Imleri Cubugu (Ctrl+Shift+B)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_TAB_SEARCH, to_wide("Sekmelerde Ara (Ctrl+Shift+A)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_BTN_BOOKMARKS_PAGE, to_wide("Yer Imlerim").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_IMPORT_BOOKMARKS, to_wide("Yer Imi HTML Ice Aktar...").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_HISTORY, to_wide("Gecmis (Ctrl+H)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_DOWNLOADS, to_wide("Indirilenler (Ctrl+J)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_SETTINGS, to_wide("Ayarlar").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_OPEN_FILE, to_wide("Yerel Dosya Ac... (Ctrl+O)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_SAVE_PAGE, to_wide("Sayfayi Farkli Kaydet... (Ctrl+S)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_VIEW_SOURCE, to_wide("Sayfa Kaynagini Gor (Ctrl+U)").as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_DEVTOOLS, to_wide("Gelistirici Araclari (DevTools)").as_ptr());
                        let c = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, 0, hwnd, null());
                        DestroyMenu(menu);
                        c as usize
                    };
                    win32_execute_menu_cmd(hwnd, chosen, None, None, None);
                }
                ID_BTN_READER => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.toggle_reader_mode_async()
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_BOOKMARKS_PAGE => {
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/yer-imleri", true)
                }
                ID_BTN_NEW_TAB => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.tabs.len() < MAX_TAB_SLOTS
                    {
                        st.state.new_tab_home();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_CLOSE_TAB => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.close_active_tab();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_BOOKMARK_TOGGLE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.toggle_bookmark();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_SHIELD => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.toggle_shield();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                id if (ID_BTN_TAB_BASE..ID_BTN_TAB_BASE + MAX_TAB_SLOTS).contains(&id) => {
                    let tab_idx = id - ID_BTN_TAB_BASE;
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.switch_tab(tab_idx)
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                id if (ID_BTN_TAB_CLOSE_BASE..ID_BTN_TAB_CLOSE_BASE + MAX_TAB_SLOTS).contains(&id) => {
                    let tab_idx = id - ID_BTN_TAB_CLOSE_BASE;
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.close_tab_at(tab_idx)
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_FIND_EDIT if ((wparam >> 16) & 0xFFFF) == EN_CHANGE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.find_edit != 0
                    {
                        let q = read_window_text(st.find_edit as HWND);
                        st.state.set_find_query(&q);
                        if st.find_info_label != 0 {
                            let info_w = to_wide(&st.state.find_status_text());
                            unsafe {
                                SetWindowTextW(st.find_info_label as HWND, info_w.as_ptr());
                            }
                        }
                        unsafe {
                            InvalidateRect(hwnd, null(), 1);
                        }
                    }
                }
                ID_BTN_FIND_PREV => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.find_next(true);
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_FIND_NEXT => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.find_next(false);
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_FIND_CLOSE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.close_find();
                        pencereyi_yenile(hwnd, st);
                        unsafe {
                            SetFocus(hwnd);
                        }
                    }
                }
                ID_TAB_SEARCH_EDIT if ((wparam >> 16) & 0xFFFF) == EN_CHANGE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.tab_search_edit != 0
                    {
                        st.tab_search_query = read_window_text(st.tab_search_edit as HWND);
                        st.tab_search_selected = 0;
                        if st.tab_search_info_label != 0 {
                            let ts_w = to_wide(&win32_format_tab_search_status(st));
                            unsafe {
                                SetWindowTextW(st.tab_search_info_label as HWND, ts_w.as_ptr());
                            }
                        }
                    }
                }
                ID_BTN_TAB_SEARCH_PREV | ID_BTN_TAB_SEARCH_NEXT => {
                    let prev = ctl_id == ID_BTN_TAB_SEARCH_PREV;
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        let count = st.state.search_open_tabs(&st.tab_search_query).len();
                        if count > 0 {
                            let cur = st.tab_search_selected % count;
                            st.tab_search_selected = if prev {
                                (cur + count - 1) % count
                            } else {
                                (cur + 1) % count
                            };
                        }
                        if st.tab_search_info_label != 0 {
                            let ts_w = to_wide(&win32_format_tab_search_status(st));
                            unsafe {
                                SetWindowTextW(st.tab_search_info_label as HWND, ts_w.as_ptr());
                            }
                        }
                    }
                }
                ID_BTN_TAB_SEARCH_GO => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        let hits = st.state.search_open_tabs(&st.tab_search_query);
                        if !hits.is_empty() {
                            let sel = st.tab_search_selected % hits.len();
                            let _ = st.state.switch_tab(hits[sel].index);
                        }
                        st.tab_search_open = false;
                        st.tab_search_query.clear();
                        st.tab_search_selected = 0;
                        pencereyi_yenile(hwnd, st);
                        unsafe {
                            SetFocus(hwnd);
                        }
                    }
                }
                ID_BTN_TAB_SEARCH_CLOSE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.tab_search_open = false;
                        st.tab_search_query.clear();
                        st.tab_search_selected = 0;
                        pencereyi_yenile(hwnd, st);
                        unsafe {
                            SetFocus(hwnd);
                        }
                    }
                }
                ID_BTN_ZOOM_OUT => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.zoom_out();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_ZOOM_RESET => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.zoom_reset();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_ZOOM_IN => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.zoom_in();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_URL_EDIT if ((wparam >> 16) & 0xFFFF) == EN_SETFOCUS => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.blur_input()
                    {
                        unsafe {
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                }
                ID_URL_EDIT if ((wparam >> 16) & 0xFFFF) == EN_CHANGE => {
                    if SUPPRESS_WIN32_URL_CHANGE.load(Ordering::SeqCst) {
                        return 0;
                    }
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.url_edit != 0
                    {
                        let q = read_window_text(st.url_edit as HWND);
                        let items = st.state.omnibox_suggestions(&q, MAX_OMNIBOX_SUGGESTIONS);
                        st.suggest_urls.clear();
                        for (idx, (url, title, kind)) in items.into_iter().enumerate() {
                            if idx >= MAX_OMNIBOX_SUGGESTIONS {
                                break;
                            }
                            if let Some(&ptr) = st.suggest_buttons.get(idx)
                                && ptr != 0
                            {
                                let prefix = match kind {
                                    "Yer Imi" => "★ ",
                                    "Gecmis" => "↻ ",
                                    _ => "⚡ ",
                                };
                                let short: String = format!("{prefix}{title} · {url}")
                                    .chars()
                                    .take(42)
                                    .collect();
                                let wide = to_wide(&short);
                                unsafe {
                                    SetWindowTextW(ptr as HWND, wide.as_ptr());
                                }
                            }
                            st.suggest_urls.push(url);
                        }
                        unsafe {
                            win32_relayout_bars(hwnd, st);
                            InvalidateRect(hwnd, null(), 1);
                        }
                    }
                }
                id if (ID_BTN_SUGGEST_BASE..ID_BTN_SUGGEST_BASE + MAX_OMNIBOX_SUGGESTIONS)
                    .contains(&id) =>
                {
                    let idx = id - ID_BTN_SUGGEST_BASE;
                    let chosen_url = DURUM
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().and_then(|st| st.suggest_urls.get(idx).cloned()));
                    if let Some(url) = chosen_url {
                        sayfayi_yukle_ve_yenile(hwnd, &url, true);
                    }
                }
                id if (ID_BTN_BM_BAR_BASE..ID_BTN_BM_BAR_BASE + MAX_BOOKMARK_BAR_ITEMS)
                    .contains(&id) =>
                {
                    let idx = id - ID_BTN_BM_BAR_BASE;
                    let chosen_url = DURUM.lock().ok().and_then(|g| {
                        g.as_ref().and_then(|st| {
                            st.state
                                .bookmarks_bar_items(MAX_BOOKMARK_BAR_ITEMS)
                                .get(idx)
                                .map(|(_, u)| (*u).to_string())
                        })
                    });
                    if let Some(url) = chosen_url {
                        sayfayi_yukle_ve_yenile(hwnd, &url, true);
                    }
                }
                ID_BTN_DL_OPEN => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.dismiss_download_notice();
                    }
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/indirilenler", true);
                }
                ID_BTN_DL_DISMISS => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.dismiss_download_notice();
                        unsafe {
                            win32_relayout_bars(hwnd, st);
                            InvalidateRect(hwnd, null(), 1);
                        }
                    }
                }
                ID_BTN_SEC_BADGE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.toggle_site_info();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_SITEINFO_SHIELD => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.toggle_site_shield();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                ID_BTN_SITEINFO_SETTINGS => {
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/ayarlar", true);
                }
                ID_BTN_SITEINFO_CLOSE => {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.close_site_info();
                        pencereyi_yenile(hwnd, st);
                    }
                }
                _ => {}
            }
            0
        }

        WM_CONTEXTMENU => {
            let tab_idx = DURUM.lock().ok().and_then(|g| {
                g.as_ref().and_then(|st| {
                    st.tab_buttons
                        .iter()
                        .position(|&ptr| ptr != 0 && ptr == wparam)
                        .filter(|&idx| idx < st.state.tabs.len())
                })
            });
            if let Some(idx) = tab_idx {
                let mut x = (lparam & 0xFFFF) as i16 as i32;
                let mut y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if x == -1 && y == -1 {
                    let mut pt = POINT {
                        x: 48 + (idx as i32 * 148),
                        y: 24,
                    };
                    unsafe {
                        ClientToScreen(hwnd, &mut pt);
                    }
                    x = pt.x;
                    y = pt.y;
                }
                let (tab_count, is_pinned) = DURUM
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.as_ref()
                            .map(|st| (st.state.tabs.len(), st.state.is_tab_pinned(idx)))
                    })
                    .unwrap_or((1, false));
                let can_close = tab_count > 1 && !is_pinned;
                let chosen = unsafe {
                    let menu = CreatePopupMenu();
                    let l_pin = to_wide(if is_pinned {
                        "Sabitlemeyi Kaldir"
                    } else {
                        "Sekmeyi Sabitle"
                    });
                    let l_dup = to_wide("Sekmeyi Cogalt");
                    let l_left = to_wide("Sekmeyi Sola Tasi");
                    let l_right = to_wide("Sekmeyi Saga Tasi");
                    let l_others = to_wide("Diger Sekmeleri Kapat");
                    AppendMenuW(menu, MF_STRING, ID_TAB_CTX_PIN, l_pin.as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_TAB_CTX_DUPLICATE, l_dup.as_ptr());
                    if idx > 0 {
                        AppendMenuW(menu, MF_STRING, ID_TAB_CTX_MOVE_LEFT, l_left.as_ptr());
                    }
                    if idx + 1 < tab_count {
                        AppendMenuW(menu, MF_STRING, ID_TAB_CTX_MOVE_RIGHT, l_right.as_ptr());
                    }
                    AppendMenuW(menu, MF_STRING, ID_TAB_CTX_CLOSE_OTHERS, l_others.as_ptr());
                    if can_close {
                        let l_close = to_wide("Sekmeyi Kapat");
                        AppendMenuW(menu, MF_STRING, ID_TAB_CTX_CLOSE, l_close.as_ptr());
                    }
                    let c = TrackPopupMenu(
                        menu,
                        TPM_RIGHTBUTTON | TPM_RETURNCMD,
                        x,
                        y,
                        0,
                        hwnd,
                        null(),
                    );
                    DestroyMenu(menu);
                    c as usize
                };
                if let Ok(mut guard) = DURUM.lock()
                    && let Some(st) = guard.as_mut()
                {
                    let changed = match chosen {
                        ID_TAB_CTX_PIN => st.state.toggle_pin_tab(idx),
                        ID_TAB_CTX_DUPLICATE => {
                            st.state.tabs.len() < MAX_TAB_SLOTS && st.state.duplicate_tab_at(idx)
                        }
                        ID_TAB_CTX_MOVE_LEFT => {
                            idx > 0 && st.state.move_tab(idx, idx - 1)
                        }
                        ID_TAB_CTX_MOVE_RIGHT => {
                            idx + 1 < st.state.tabs.len() && st.state.move_tab(idx, idx + 1)
                        }
                        ID_TAB_CTX_CLOSE_OTHERS => st.state.close_other_tabs(idx),
                        ID_TAB_CTX_CLOSE => st.state.close_tab_at(idx),
                        _ => false,
                    };
                    if changed {
                        pencereyi_yenile(hwnd, st);
                    }
                }
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        WM_MOUSEMOVE => {
            let mouse_x = (lparam & 0xFFFF) as i16 as i32;
            let mouse_y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if (wparam & MK_LBUTTON) != 0 {
                let dragged = DURUM
                    .lock()
                    .ok()
                    .and_then(|mut g| {
                        g.as_mut().map(|st| {
                            let top_y = top_canvas_offset(st);
                            let cy = mouse_y - top_y;
                            if st.state.is_dragging_scrollbar() {
                                st.state.drag_scrollbar_to(cy)
                            } else if mouse_y >= top_y {
                                st.state.drag_input_mouse_to(mouse_x)
                            } else {
                                false
                            }
                        })
                    })
                    .unwrap_or(false);
                if dragged {
                    unsafe {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
            }
            let (cursor_kind, hover_changed) = {
                if let Ok(mut g) = DURUM.lock()
                    && let Some(st) = g.as_mut()
                {
                    let top_y = top_canvas_offset(st);
                    if mouse_y >= top_y {
                        let cy = mouse_y - top_y;
                        (
                            st.state.cursor_kind_at(mouse_x, cy),
                            st.state.update_hover(mouse_x, cy),
                        )
                    } else {
                        (CursorKind::Default, false)
                    }
                } else {
                    (CursorKind::Default, false)
                }
            };

            unsafe {
                let cursor = match cursor_kind {
                    CursorKind::Default => IDC_ARROW,
                    CursorKind::Pointer => IDC_HAND,
                    CursorKind::Text => IDC_IBEAM,
                };
                SetCursor(LoadCursorW(null_mut(), cursor));
                if hover_changed {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }

        WM_LBUTTONDOWN => {
            let click_x = (lparam & 0xFFFF) as i16 as i32;
            let click_y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0 };
            if ctrl && win32_open_link_new_tab_at(hwnd, click_x, click_y) {
                unsafe {
                    SetFocus(hwnd);
                }
                return 0;
            }
            let mut sb_rc = RECT { left: 0, top: 0, right: 900, bottom: 600 };
            unsafe {
                GetClientRect(hwnd, &mut sb_rc);
            }
            let started_scroll = DURUM
                .lock()
                .ok()
                .and_then(|mut g| {
                    g.as_mut().map(|st| {
                        let top_y = top_canvas_offset(st);
                        let vis_h = (sb_rc.bottom - top_y - STATUS_HEIGHT).max(120);
                        click_y >= top_y
                            && (st.state.try_start_scrollbar_drag(click_x, click_y - top_y)
                                || st.state.try_start_main_scrollbar_drag(
                                    click_x,
                                    click_y - top_y,
                                    (sb_rc.right - sb_rc.left).max(120),
                                    vis_h,
                                ))
                    })
                })
                .unwrap_or(false);
            if started_scroll {
                unsafe {
                    SetFocus(hwnd);
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            let select_popup = DURUM.lock().ok().and_then(|g| {
                g.as_ref().and_then(|st| {
                    let top_y = top_canvas_offset(st);
                    if click_y >= top_y {
                        st.state
                            .select_menu_at(click_x, click_y - top_y)
                            .filter(|(_, opts)| opts.len() > 1)
                    } else {
                        None
                    }
                })
            });
            if let Some((ord, opts)) = select_popup {
                let mut pt = POINT {
                    x: click_x,
                    y: click_y,
                };
                let chosen = unsafe {
                    SetFocus(hwnd);
                    ClientToScreen(hwnd, &mut pt);
                    let menu = CreatePopupMenu();
                    for (i, (lbl, is_active)) in opts.iter().enumerate() {
                        let flag = if *is_active {
                            MF_STRING | MF_CHECKED
                        } else {
                            MF_STRING
                        };
                        let w_lbl = to_wide(lbl);
                        AppendMenuW(menu, flag, ID_SELECT_OPT_BASE + i, w_lbl.as_ptr());
                    }
                    let sel = TrackPopupMenu(
                        menu,
                        TPM_RIGHTBUTTON | TPM_RETURNCMD,
                        pt.x,
                        pt.y,
                        0,
                        hwnd,
                        null(),
                    );
                    DestroyMenu(menu);
                    sel as usize
                };
                if chosen >= ID_SELECT_OPT_BASE {
                    let opt_idx = chosen - ID_SELECT_OPT_BASE;
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.choose_select_option(ord, opt_idx);
                        pencereyi_yenile(hwnd, st);
                    }
                }
                return 0;
            }

            let (action, capture_input) = {
                let mut guard = DURUM.lock().ok();
                if let Some(st) = guard.as_mut().and_then(|g| g.as_mut()) {
                    let top_y = top_canvas_offset(st);
                    let act = if click_y >= top_y {
                        unsafe {
                            SetFocus(hwnd);
                        }
                        st.state.click_at(click_x, click_y - top_y)
                    } else {
                        ClickAction::None
                    };
                    if act == ClickAction::Redraw {
                        pencereyi_yenile(hwnd, st);
                    } else if click_y >= top_y && !st.suggest_urls.is_empty() {
                        st.suggest_urls.clear();
                        unsafe {
                            win32_relayout_bars(hwnd, st);
                            InvalidateRect(hwnd, null(), 1);
                        }
                    }
                    let cap = click_y >= top_y && st.state.focused_input().is_some();
                    (act, cap)
                } else {
                    (ClickAction::None, false)
                }
            };
            if capture_input {
                unsafe {
                    SetCapture(hwnd);
                }
            }

            win32_sayfa_eylemi_uygula(hwnd, action);
            0
        }

        WM_LBUTTONUP => {
            unsafe {
                ReleaseCapture();
            }
            let changed = DURUM
                .lock()
                .ok()
                .and_then(|mut g| {
                    g.as_mut().map(|st| {
                        let s = st.state.end_scrollbar_drag();
                        let i = st.state.end_input_mouse_drag();
                        s || i
                    })
                })
                .unwrap_or(false);
            if changed {
                unsafe {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }

        WM_MBUTTONUP => {
            let click_x = (lparam & 0xFFFF) as i16 as i32;
            let click_y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            win32_open_link_new_tab_at(hwnd, click_x, click_y);
            unsafe {
                SetFocus(hwnd);
            }
            0
        }

        WM_RBUTTONUP => {
            let click_x = (lparam & 0xFFFF) as i16 as i32;
            let click_y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let target = {
                DURUM.lock().ok().and_then(|g| {
                    g.as_ref().and_then(|st| {
                        let top_y = top_canvas_offset(st);
                        if click_y >= top_y {
                            Some(st.state.inspect_rich_at(click_x, click_y - top_y))
                        } else {
                            None
                        }
                    })
                })
            };
            if let Some((href_opt, img_opt, text_opt)) = target {
                let mut pt = POINT {
                    x: click_x,
                    y: click_y,
                };
                let cmd = unsafe {
                    ClientToScreen(hwnd, &mut pt);
                    let menu = CreatePopupMenu();
                    if href_opt.is_some() {
                        let lbl_tab = to_wide("Baglantiyi Yeni Sekmede Ac");
                        let lbl_dl = to_wide("Baglantiyi Indir");
                        let lbl_copy_l = to_wide("Baglanti Adresini Kopyala");
                        AppendMenuW(menu, MF_STRING, ID_CTX_OPEN_TAB, lbl_tab.as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_DL_HREF, lbl_dl.as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_COPY_LINK, lbl_copy_l.as_ptr());
                    }
                    if img_opt.is_some() {
                        let lbl_open_i = to_wide("Resmi Yeni Sekmede Ac");
                        let lbl_img = to_wide("Resmi Indir");
                        let lbl_copy_i = to_wide("Resim Adresini Kopyala");
                        AppendMenuW(menu, MF_STRING, ID_CTX_OPEN_IMAGE_NEW_TAB, lbl_open_i.as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_DL_IMG, lbl_img.as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_CTX_COPY_IMG, lbl_copy_i.as_ptr());
                    }
                    if text_opt.as_ref().is_some_and(|t| !t.trim().is_empty()) {
                        let lbl_copy_t = to_wide("Metni Kopyala");
                        AppendMenuW(menu, MF_STRING, ID_CTX_COPY_TEXT, lbl_copy_t.as_ptr());
                    }
                    let lbl_reader = to_wide("Okuma Modu (F9)");
                    let lbl_save = to_wide("Sayfayi HTML Olarak Kaydet (Ctrl+S)");
                    let lbl_open = to_wide("Yerel Dosya Ac... (Ctrl+O)");
                    let lbl_dl_mgr = to_wide("Indirilenler (Ctrl+J)");
                    let lbl_src = to_wide("Sayfa Kaynagini Gor (Ctrl+U)");
                    let lbl_dev = to_wide("Gelistirici Araclari (DevTools)");
                    AppendMenuW(menu, MF_STRING, ID_CTX_READER, lbl_reader.as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_CTX_SAVE_PAGE, lbl_save.as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_CTX_OPEN_FILE, lbl_open.as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_CTX_DOWNLOADS, lbl_dl_mgr.as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_CTX_VIEW_SOURCE, lbl_src.as_ptr());
                    AppendMenuW(menu, MF_STRING, ID_CTX_DEVTOOLS, lbl_dev.as_ptr());
                    let chosen = TrackPopupMenu(
                        menu,
                        TPM_RIGHTBUTTON | TPM_RETURNCMD,
                        pt.x,
                        pt.y,
                        0,
                        hwnd,
                        null(),
                    );
                    DestroyMenu(menu);
                    chosen as usize
                };

                win32_execute_menu_cmd(hwnd, cmd, href_opt, img_opt, text_opt);
            }
            0
        }

        WM_TIMER => {
            if wparam == ID_TIMER_ASYNC
                && let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
                && st.state.tick_async(100)
            {
                pencereyi_yenile(hwnd, st);
            }
            0
        }

        WM_CHAR => {
            let ch_code = wparam as u32;
            let mut submit_action = ClickAction::None;
            if let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
                && st.state.focused_input().is_some()
            {
                if ch_code == VK_BACK as u32 {
                    st.state.backspace_input();
                } else if ch_code == VK_RETURN as u32 {
                    if st.state.focused_is_multiline() {
                        st.state.type_char('\n');
                    } else {
                        submit_action = st.state.submit_focused_form();
                    }
                } else if let Some(ch) = char::from_u32(ch_code)
                    && !ch.is_control()
                {
                    st.state.type_char(ch);
                }
                unsafe {
                    InvalidateRect(hwnd, null(), 1);
                }
            }
            win32_sayfa_eylemi_uygula(hwnd, submit_action);
            0
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0 };
            if ctrl {
                if let Ok(mut guard) = DURUM.lock()
                    && let Some(st) = guard.as_mut()
                {
                    if delta > 0 {
                        st.state.zoom_in();
                    } else if delta < 0 {
                        st.state.zoom_out();
                    }
                    pencereyi_yenile(hwnd, st);
                }
                return 0;
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 900,
                bottom: 600,
            };
            let mut pt = POINT {
                x: (lparam & 0xFFFF) as i16 as i32,
                y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe {
                GetClientRect(hwnd, &mut rc);
                ScreenToClient(hwnd, &mut pt);
            }
            let mut changed = false;
            if let Ok(mut guard) = DURUM.lock()
                && let Some(st) = guard.as_mut()
            {
                let top_y = top_canvas_offset(st);
                let visible_h = (rc.bottom - top_y - STATUS_HEIGHT).max(200);
                changed = st
                    .state
                    .scroll_wheel_at(pt.x, pt.y - top_y, -(delta / 3), visible_h);
            }
            if changed {
                unsafe {
                    InvalidateRect(hwnd, null(), 1);
                }
            }
            0
        }

        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let is_dark = DURUM
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| s.state.is_dark_theme()))
                .unwrap_or(false);
            if is_dark {
                let hdc = wparam as HDC;
                let mut brush = DARK_EDIT_BRUSH.load(Ordering::Relaxed);
                if brush == 0 {
                    brush = unsafe { CreateSolidBrush(rgb(15, 23, 42)) } as usize;
                    DARK_EDIT_BRUSH.store(brush, Ordering::Relaxed);
                }
                unsafe {
                    SetTextColor(hdc, rgb(248, 250, 252));
                    SetBkColor(hdc, rgb(15, 23, 42));
                }
                return brush as LRESULT;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        WM_PAINT => {
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);

                let mut client = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut client);

                let (
                    canvas_top,
                    page_bg,
                    has_bm_bar,
                    has_siteinfo,
                    has_suggest,
                    has_find,
                    has_dl_toast,
                    is_dark,
                ) = DURUM
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|st| {
                            (
                                top_canvas_offset(st),
                                st.state.page_bg(),
                                bookmarks_bar_visible(st),
                                st.state.is_site_info_open(),
                                !st.suggest_urls.is_empty(),
                                st.state.is_find_open(),
                                st.state.download_notice().is_some(),
                                st.state.is_dark_theme(),
                            )
                        })
                    })
                    .unwrap_or((TOOLBAR_HEIGHT, None, false, false, false, false, false, false));

                // 1. Üst modern sekme şeridi ve gezinme çubuğu (Açık / Koyu tema duyarlı)
                let tabbar_rect = RECT {
                    left: 0,
                    top: 0,
                    right: client.right,
                    bottom: TAB_BAR_HEIGHT,
                };
                let tabbar_brush = CreateSolidBrush(if is_dark {
                    rgb(11, 17, 32)
                } else {
                    rgb(226, 232, 240)
                });
                FillRect(hdc, &tabbar_rect, tabbar_brush);
                DeleteObject(tabbar_brush as HGDIOBJ);

                let toolbar_rect = RECT {
                    left: 0,
                    top: TAB_BAR_HEIGHT,
                    right: client.right,
                    bottom: TOOLBAR_HEIGHT - 1,
                };
                let toolbar_brush = CreateSolidBrush(if is_dark {
                    rgb(30, 41, 59)
                } else {
                    rgb(255, 255, 255)
                });
                FillRect(hdc, &toolbar_rect, toolbar_brush);
                DeleteObject(toolbar_brush as HGDIOBJ);

                let sep_rect = RECT {
                    left: 0,
                    top: TOOLBAR_HEIGHT - 1,
                    right: client.right,
                    bottom: TOOLBAR_HEIGHT,
                };
                let sep_brush = CreateSolidBrush(if is_dark {
                    rgb(51, 65, 85)
                } else {
                    rgb(203, 213, 225)
                });
                FillRect(hdc, &sep_rect, sep_brush);
                DeleteObject(sep_brush as HGDIOBJ);

                // 2. Orta web sayfası tuvali (Yer imleri / site bilgisi / öneri / bul / indirme bantları dahil)
                let mut band_y = TOOLBAR_HEIGHT;
                if has_bm_bar {
                    let bm_rect = RECT {
                        left: 0,
                        top: band_y,
                        right: client.right,
                        bottom: band_y + BOOKMARKS_BAR_HEIGHT,
                    };
                    let bm_brush = CreateSolidBrush(if is_dark {
                        rgb(17, 24, 39)
                    } else {
                        rgb(248, 250, 252)
                    });
                    FillRect(hdc, &bm_rect, bm_brush);
                    DeleteObject(bm_brush as HGDIOBJ);
                    band_y += BOOKMARKS_BAR_HEIGHT;
                }
                if has_siteinfo {
                    let site_rect = RECT {
                        left: 0,
                        top: band_y,
                        right: client.right,
                        bottom: band_y + SITE_INFO_BAR_HEIGHT,
                    };
                    let site_brush = CreateSolidBrush(if is_dark {
                        rgb(15, 23, 42)
                    } else {
                        rgb(239, 246, 255)
                    });
                    FillRect(hdc, &site_rect, site_brush);
                    DeleteObject(site_brush as HGDIOBJ);
                    band_y += SITE_INFO_BAR_HEIGHT;
                }
                if has_suggest {
                    let suggest_rect = RECT {
                        left: 0,
                        top: band_y,
                        right: client.right,
                        bottom: band_y + SUGGEST_BAR_HEIGHT,
                    };
                    let s_brush = CreateSolidBrush(if is_dark {
                        rgb(15, 23, 42)
                    } else {
                        rgb(248, 250, 252)
                    });
                    FillRect(hdc, &suggest_rect, s_brush);
                    DeleteObject(s_brush as HGDIOBJ);
                    band_y += SUGGEST_BAR_HEIGHT;
                }
                if has_find {
                    let find_rect = RECT {
                        left: 0,
                        top: band_y,
                        right: client.right,
                        bottom: band_y + FIND_BAR_HEIGHT,
                    };
                    let find_brush = CreateSolidBrush(if is_dark {
                        rgb(30, 41, 59)
                    } else {
                        rgb(226, 232, 240)
                    });
                    FillRect(hdc, &find_rect, find_brush);
                    DeleteObject(find_brush as HGDIOBJ);
                    band_y += FIND_BAR_HEIGHT;
                }
                if has_dl_toast {
                    let dl_rect = RECT {
                        left: 0,
                        top: band_y,
                        right: client.right,
                        bottom: band_y + DL_TOAST_HEIGHT,
                    };
                    let dl_brush = CreateSolidBrush(if is_dark {
                        rgb(6, 78, 59)
                    } else {
                        rgb(236, 253, 245)
                    });
                    FillRect(hdc, &dl_rect, dl_brush);
                    DeleteObject(dl_brush as HGDIOBJ);
                }

                let page_rect = RECT {
                    left: 0,
                    top: canvas_top,
                    right: client.right,
                    bottom: client.bottom - STATUS_HEIGHT,
                };
                let page_bg = page_bg.unwrap_or(anka_paint::RgbColor {
                    r: 255,
                    g: 255,
                    b: 255,
                });
                let bg_brush = CreateSolidBrush(rgb(page_bg.r, page_bg.g, page_bg.b));
                FillRect(hdc, &page_rect, bg_brush);
                DeleteObject(bg_brush as HGDIOBJ);

                // 3. Alt durum çubuğu arka planı + üst hairline
                let status_rect = RECT {
                    left: 0,
                    top: client.bottom - STATUS_HEIGHT,
                    right: client.right,
                    bottom: client.bottom,
                };
                let status_brush = CreateSolidBrush(if is_dark {
                    rgb(15, 23, 42)
                } else {
                    rgb(248, 250, 252)
                });
                FillRect(hdc, &status_rect, status_brush);
                DeleteObject(status_brush as HGDIOBJ);
                let st_sep = RECT {
                    left: 0,
                    top: client.bottom - STATUS_HEIGHT,
                    right: client.right,
                    bottom: client.bottom - STATUS_HEIGHT + 1,
                };
                let st_sep_br = CreateSolidBrush(if is_dark {
                    rgb(30, 41, 59)
                } else {
                    rgb(226, 232, 240)
                });
                FillRect(hdc, &st_sep, st_sep_br);
                DeleteObject(st_sep_br as HGDIOBJ);

                SetBkMode(hdc, TRANSPARENT);

                // 4. `anka-paint` çizim listesini gerçek (x, y) koordinatlarına ve RGB renklerine çiz!
                if let Ok(guard) = DURUM.lock()
                    && let Some(st) = guard.as_ref()
                {
                    let face = to_wide("Segoe UI");
                    let mono_face = to_wide("Consolas");
                    let serif_face = to_wide("Georgia");
                    let scroll_y = st.state.scroll_y();
                    let zoom = st.state.zoom_percent();

                    for (cmd_idx, komut) in st.state.display_list().iter().enumerate() {
                        let is_hovered = st.state.is_cmd_hovered(cmd_idx);
                        let is_focused_input = komut.input_name.is_some()
                            && st.state.focused_input() == komut.input_name.as_deref();
                        let is_focused_nav =
                            !is_focused_input && st.state.focused_nav_cmd() == Some(cmd_idx);
                        let is_focused_any = is_focused_input || is_focused_nav;
                        let eff_fg = if is_hovered {
                            komut.hover_color.unwrap_or(komut.color)
                        } else {
                            komut.color
                        };
                        let eff_bg = if is_focused_input && komut.focus_bg_color.is_some() {
                            komut.focus_bg_color
                        } else if is_hovered {
                            komut.hover_bg_color.or(komut.bg_color)
                        } else {
                            komut.bg_color
                        };
                        let use_gradient = !is_hovered || komut.hover_bg_color.is_none();

                        let weight = if komut.font_weight >= 100 {
                            komut.font_weight.clamp(100, 900) as i32
                        } else if komut.is_bold
                            || matches!(
                                komut.tag.as_str(),
                                "h1" | "h2" | "h3" | "strong" | "b"
                            )
                        {
                            FW_BOLD
                        } else {
                            FW_NORMAL
                        };
                        let italic = if komut.is_italic || matches!(komut.tag.as_str(), "em" | "i")
                        {
                            1
                        } else {
                            0
                        };
                        let is_link_text = komut.tag == "a"
                            || (komut.href.is_some()
                                && !matches!(
                                    komut.tag.as_str(),
                                    "img" | "svg" | "canvas" | "button" | "input" | "select"
                                ));
                        let underline = if (komut.text_decoration & 2) != 0
                            || ((komut.text_decoration & 1) == 0 && is_link_text)
                        {
                            1
                        } else {
                            0
                        };
                        let strikeout = if (komut.text_decoration & 4) != 0 {
                            1
                        } else {
                            0
                        };

                        let active_face = if komut.tag == "code"
                            || komut.tag == "pre"
                            || komut.font_family.as_deref().is_some_and(|f| {
                                let l = f.to_lowercase();
                                l.contains("mono") || l.contains("courier") || l.contains("consolas")
                            }) {
                            mono_face.as_ptr()
                        } else if komut.font_family.as_deref().is_some_and(|f| {
                            let l = f.to_lowercase();
                            (l.contains("serif") && !l.contains("sans-serif"))
                                || l.contains("georgia")
                                || l.contains("times")
                        }) {
                            serif_face.as_ptr()
                        } else {
                            face.as_ptr()
                        };

                        let font_px = scale_px(komut.font_size as i32, zoom).max(6);
                        let font = CreateFontW(
                            -font_px,
                            0,
                            0,
                            0,
                            weight,
                            italic,
                            underline,
                            strikeout,
                            DEFAULT_CHARSET,
                            OUT_DEFAULT_PRECIS,
                            CLIP_DEFAULT_PRECIS,
                            CLEARTYPE_QUALITY,
                            DEFAULT_PITCH,
                            active_face,
                        );
                        let old_font = SelectObject(hdc, font as HGDIOBJ);

                        SetTextColor(hdc, rgb(eff_fg.r, eff_fg.g, eff_fg.b));

                        let view_w_logical = ((client.right - client.left).max(120) * 100
                            / zoom as i32)
                            .max(120);
                        let view_h_logical = (((client.bottom - STATUS_HEIGHT - canvas_top)
                            .max(120))
                            * 100
                            / zoom as i32)
                            .max(120);
                        let (ex, ey) = anka_paint::effective_draw_rect(
                            komut,
                            0,
                            scroll_y,
                            view_w_logical,
                            view_h_logical,
                        );
                        let draw_x = scale_px(ex + 8, zoom);
                        let draw_y = canvas_top + scale_px(ey, zoom);
                        let scaled_w = scale_px(komut.width as i32, zoom).max(1);
                        let scaled_h = scale_px(komut.height as i32, zoom).max(1);

                        if draw_y + scaled_h >= canvas_top
                            && draw_y < client.bottom - STATUS_HEIGHT - 12
                        {
                            let pad_x = scale_px(4, zoom).max(2);
                            let pad_y = scale_px(2, zoom).max(1);
                            let cmd_clip_dc = if let Some((cx0, cy0, cx1, cy1)) = komut.clip_rect {
                                let clip_top_l = if komut.is_fixed {
                                    cy0
                                } else {
                                    cy0 - scroll_y
                                };
                                let dc_c = SaveDC(hdc);
                                let cl_l = scale_px(cx0 + 4, zoom);
                                let cl_t = canvas_top + scale_px(clip_top_l, zoom) - pad_y;
                                let cl_r = scale_px(cx1 + 4, zoom).min(client.right - 16);
                                let cl_b = canvas_top + scale_px(clip_top_l + (cy1 - cy0).max(1), zoom);
                                if komut.clip_radius > 0 {
                                    let rr = (scale_px(komut.clip_radius as i32, zoom) * 2).max(2);
                                    let rgn = CreateRoundRectRgn(cl_l, cl_t, cl_r, cl_b, rr, rr);
                                    if !rgn.is_null() {
                                        ExtSelectClipRgn(hdc, rgn, 1); // RGN_AND
                                        DeleteObject(rgn);
                                    } else {
                                        IntersectClipRect(hdc, cl_l, cl_t, cl_r, cl_b);
                                    }
                                } else {
                                    IntersectClipRect(hdc, cl_l, cl_t, cl_r, cl_b);
                                }
                                Some(dc_c)
                            } else {
                                None
                            };
                            let box_rect = RECT {
                                left: draw_x - pad_x,
                                top: draw_y - pad_y,
                                right: (draw_x + scaled_w).min(client.right - 16),
                                bottom: draw_y + scaled_h,
                            };
                            let cmd_rot_dc = if komut.rotate_mdeg != 0 {
                                let dc_r = SaveDC(hdc);
                                SetGraphicsMode(hdc, GM_ADVANCED);
                                let cx = (box_rect.left + box_rect.right) as f32 * 0.5;
                                let cy = (box_rect.top + box_rect.bottom) as f32 * 0.5;
                                let rad = (komut.rotate_mdeg as f32 / 1000.0).to_radians();
                                let (sin_a, cos_a) = rad.sin_cos();
                                let xform = XFORM {
                                    eM11: cos_a,
                                    eM12: sin_a,
                                    eM21: -sin_a,
                                    eM22: cos_a,
                                    eDx: cx - cx * cos_a + cy * sin_a,
                                    eDy: cy - cx * sin_a - cy * cos_a,
                                };
                                SetWorldTransform(hdc, &xform);
                                Some(dc_r)
                            } else {
                                None
                            };

                            let rad_dia = if komut.border_radius > 0 {
                                let max_d = (box_rect.right - box_rect.left)
                                    .min(box_rect.bottom - box_rect.top)
                                    .max(0);
                                (scale_px(komut.border_radius as i32, zoom) * 2).min(max_d)
                            } else {
                                0
                            };

                            // 0. Kutunun CSS `box-shadow` golgesi varsa (ofset, blur ve renge gore) arka plandan once ciz!
                            if komut.has_shadow {
                                let sc = komut.shadow_color.unwrap_or(anka_paint::RgbColor {
                                    r: 15,
                                    g: 23,
                                    b: 42,
                                });
                                let alpha_w = if komut.shadow_alpha > 0 {
                                    f32::from(komut.shadow_alpha) / 255.0
                                } else {
                                    0.18
                                };
                                let blend = |t: f32| -> u32 {
                                    let w = (alpha_w * t).clamp(0.05, 0.75);
                                    let rr = (f32::from(sc.r) * w + 245.0 * (1.0 - w)).round() as u8;
                                    let gg = (f32::from(sc.g) * w + 247.0 * (1.0 - w)).round() as u8;
                                    let bb = (f32::from(sc.b) * w + 250.0 * (1.0 - w)).round() as u8;
                                    rgb(rr, gg, bb)
                                };
                                let base_dx = if komut.shadow_dx != 0 || komut.shadow_dy != 0 || komut.shadow_blur != 0 {
                                    scale_px(i32::from(komut.shadow_dx), zoom)
                                } else {
                                    scale_px(3, zoom).max(1)
                                };
                                let base_dy = if komut.shadow_dx != 0 || komut.shadow_dy != 0 || komut.shadow_blur != 0 {
                                    scale_px(i32::from(komut.shadow_dy), zoom)
                                } else {
                                    scale_px(4, zoom).max(1)
                                };
                                let blur_pad = scale_px(i32::from(komut.shadow_blur) / 4, zoom);
                                if komut.shadow_layers >= 2 || blur_pad > 0 {
                                    let halo = blur_pad.max(scale_px(3, zoom));
                                    let sh2_rect = RECT {
                                        left: box_rect.left + base_dx - halo / 2,
                                        top: box_rect.top + base_dy - halo / 2,
                                        right: box_rect.right + base_dx + halo,
                                        bottom: box_rect.bottom + base_dy + halo,
                                    };
                                    let sh2_brush = CreateSolidBrush(blend(0.55));
                                    if rad_dia > 0 {
                                        let old_b = SelectObject(hdc, sh2_brush as HGDIOBJ);
                                        let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
                                        RoundRect(
                                            hdc,
                                            sh2_rect.left,
                                            sh2_rect.top,
                                            sh2_rect.right,
                                            sh2_rect.bottom,
                                            rad_dia,
                                            rad_dia,
                                        );
                                        SelectObject(hdc, old_p);
                                        SelectObject(hdc, old_b);
                                    } else {
                                        FillRect(hdc, &sh2_rect, sh2_brush);
                                    }
                                    DeleteObject(sh2_brush as HGDIOBJ);
                                }
                                let shadow_rect = RECT {
                                    left: box_rect.left + base_dx,
                                    top: box_rect.top + base_dy,
                                    right: box_rect.right + base_dx,
                                    bottom: box_rect.bottom + base_dy,
                                };
                                let shadow_brush = CreateSolidBrush(blend(1.0));
                                if rad_dia > 0 {
                                    let old_b = SelectObject(hdc, shadow_brush as HGDIOBJ);
                                    let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
                                    RoundRect(
                                        hdc,
                                        shadow_rect.left,
                                        shadow_rect.top,
                                        shadow_rect.right,
                                        shadow_rect.bottom,
                                        rad_dia,
                                        rad_dia,
                                    );
                                    SelectObject(hdc, old_p);
                                    SelectObject(hdc, old_b);
                                } else {
                                    FillRect(hdc, &shadow_rect, shadow_brush);
                                }
                                DeleteObject(shadow_brush as HGDIOBJ);
                            }

                            // Eğer kutunun CSS arka planı (`linear-gradient` veya düz `background-color`) varsa boya!
                            if use_gradient
                                && let Some((c1, c2, vertical)) = komut.bg_gradient
                            {
                                let steps = 24i32;
                                let bw = (box_rect.right - box_rect.left).max(1);
                                let bh = (box_rect.bottom - box_rect.top).max(1);
                                let den = (steps - 1).max(1) as f64;
                                for step in 0..steps {
                                    let t = step as f64 / den;
                                    let mixed = crate::interpolate_gradient_stops(
                                        &komut.bg_gradient_stops,
                                        (c1, c2),
                                        t,
                                    );
                                    let (r, g, b) = (mixed.r, mixed.g, mixed.b);
                                    let strip_rect = if vertical {
                                        RECT {
                                            left: box_rect.left,
                                            top: box_rect.top + (step * bh) / steps,
                                            right: box_rect.right,
                                            bottom: box_rect.top + ((step + 1) * bh) / steps,
                                        }
                                    } else {
                                        RECT {
                                            left: box_rect.left + (step * bw) / steps,
                                            top: box_rect.top,
                                            right: box_rect.left + ((step + 1) * bw) / steps,
                                            bottom: box_rect.bottom,
                                        }
                                    };
                                    let sb = CreateSolidBrush(rgb(r, g, b));
                                    FillRect(hdc, &strip_rect, sb);
                                    DeleteObject(sb as HGDIOBJ);
                                }
                            } else if let Some(bg) = &eff_bg {
                                let bg_brush = CreateSolidBrush(rgb(bg.r, bg.g, bg.b));
                                if rad_dia > 0 {
                                    let old_b = SelectObject(hdc, bg_brush as HGDIOBJ);
                                    let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
                                    RoundRect(
                                        hdc,
                                        box_rect.left,
                                        box_rect.top,
                                        box_rect.right,
                                        box_rect.bottom,
                                        rad_dia,
                                        rad_dia,
                                    );
                                    SelectObject(hdc, old_p);
                                    SelectObject(hdc, old_b);
                                } else {
                                    FillRect(hdc, &box_rect, bg_brush);
                                }
                                DeleteObject(bg_brush as HGDIOBJ);
                            }

                            // `<progress>` ilerleme cubugu dolgu katmani
                            if let Some(pct) = komut.progress_pct
                                && komut.media_kind == 0
                            {
                                let total_w = (box_rect.right - box_rect.left).max(0);
                                let raw_fill_w = (total_w * (pct.min(100) as i32)) / 100;
                                let fill_w = if pct > 0 { raw_fill_w.max(2) } else { 0 };
                                if fill_w > 0 {
                                    let dc_prog = SaveDC(hdc);
                                    IntersectClipRect(
                                        hdc,
                                        box_rect.left,
                                        box_rect.top,
                                        (box_rect.left + fill_w).min(box_rect.right),
                                        box_rect.bottom,
                                    );
                                    let fill_brush = CreateSolidBrush(rgb(
                                        komut.color.r,
                                        komut.color.g,
                                        komut.color.b,
                                    ));
                                    if rad_dia > 0 {
                                        let old_b = SelectObject(hdc, fill_brush as HGDIOBJ);
                                        let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
                                        RoundRect(
                                            hdc,
                                            box_rect.left,
                                            box_rect.top,
                                            box_rect.right,
                                            box_rect.bottom,
                                            rad_dia,
                                            rad_dia,
                                        );
                                        SelectObject(hdc, old_p);
                                        SelectObject(hdc, old_b);
                                    } else {
                                        let prog_rect = RECT {
                                            left: box_rect.left,
                                            top: box_rect.top,
                                            right: (box_rect.left + fill_w).min(box_rect.right),
                                            bottom: box_rect.bottom,
                                        };
                                        FillRect(hdc, &prog_rect, fill_brush);
                                    }
                                    DeleteObject(fill_brush as HGDIOBJ);
                                    RestoreDC(hdc, dc_prog);
                                }
                            }

                            // Eğer kutu çözülmüş bir `<img>` veya `<svg>` görseli içeriyorsa Win32 `StretchDIBits` ile çiz!
                            let mut gorsel_cizildi = false;
                            if let Some(img) = &komut.image
                                && img.width > 0
                                && img.height > 0
                            {
                                let backdrop = eff_bg.unwrap_or(page_bg);
                                let mut bgra = Vec::with_capacity(img.rgba.len());
                                let (px_chunks, _) = img.rgba.as_chunks::<4>();
                                for &[r, g, b, a] in px_chunks {
                                    let au = a as u16;
                                    let inv = 255 - au;
                                    let cr = ((r as u16 * au + backdrop.r as u16 * inv) / 255) as u8;
                                    let cg = ((g as u16 * au + backdrop.g as u16 * inv) / 255) as u8;
                                    let cb = ((b as u16 * au + backdrop.b as u16 * inv) / 255) as u8;
                                    bgra.push(cb);
                                    bgra.push(cg);
                                    bgra.push(cr);
                                    bgra.push(255);
                                }
                                let bmi = BITMAPINFO {
                                    bmiHeader: BITMAPINFOHEADER {
                                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                        biWidth: img.width as i32,
                                        // Negatif yükseklik: Piksel verisinin yukarıdan aşağıya sıralı olduğunu bildirir
                                        biHeight: -(img.height as i32),
                                        biPlanes: 1,
                                        biBitCount: 32,
                                        biCompression: 0,
                                        biSizeImage: 0,
                                        biXPelsPerMeter: 0,
                                        biYPelsPerMeter: 0,
                                        biClrUsed: 0,
                                        biClrImportant: 0,
                                    },
                                    bmiColors: [0],
                                };
                                let bw = (box_rect.right - box_rect.left).max(1) as u32;
                                let bh = (box_rect.bottom - box_rect.top).max(1) as u32;
                                let (dst_x, dst_y, dst_w, dst_h) = if komut.object_fit == 0 {
                                    (box_rect.left, box_rect.top, bw as i32, bh as i32)
                                } else {
                                    let fit = anka_paint::compute_object_fit(
                                        bw,
                                        bh,
                                        img.width,
                                        img.height,
                                        komut.object_fit,
                                    );
                                    if komut.object_fit == 2 {
                                        let sx = bw as f64 / fit.src_w.max(1.0);
                                        let sy = bh as f64 / fit.src_h.max(1.0);
                                        (
                                            box_rect.left - (fit.src_x * sx).round() as i32,
                                            box_rect.top - (fit.src_y * sy).round() as i32,
                                            (img.width as f64 * sx).round().max(1.0) as i32,
                                            (img.height as f64 * sy).round().max(1.0) as i32,
                                        )
                                    } else {
                                        (
                                            box_rect.left + fit.dst_x.round() as i32,
                                            box_rect.top + fit.dst_y.round() as i32,
                                            fit.dst_w.round().max(1.0) as i32,
                                            fit.dst_h.round().max(1.0) as i32,
                                        )
                                    }
                                };
                                let dc_img = SaveDC(hdc);
                                IntersectClipRect(
                                    hdc,
                                    box_rect.left,
                                    box_rect.top,
                                    box_rect.right,
                                    box_rect.bottom,
                                );
                                StretchDIBits(
                                    hdc,
                                    dst_x,
                                    dst_y,
                                    dst_w,
                                    dst_h,
                                    0,
                                    0,
                                    img.width as i32,
                                    img.height as i32,
                                    bgra.as_ptr().cast::<c_void>(),
                                    &bmi,
                                    DIB_RGB_COLORS,
                                    SRCCOPY,
                                );
                                RestoreDC(hdc, dc_img);
                                gorsel_cizildi = true;
                            }

                            // Eğer kutunun CSS çerçevesi (`border`) varsa veya odaklı `:focus` `<input>` ise çiz!
                            let focus_ring = komut
                                .focus_border_color
                                .map(|c| rgb(c.r, c.g, c.b))
                                .unwrap_or_else(|| rgb(37, 99, 235));
                            let focus_halo = komut
                                .focus_border_color
                                .map(|c| {
                                    rgb(
                                        c.r.saturating_add((255 - c.r) / 2),
                                        c.g.saturating_add((255 - c.g) / 2),
                                        c.b.saturating_add((255 - c.b) / 2),
                                    )
                                })
                                .unwrap_or_else(|| rgb(147, 197, 253));
                            if is_focused_any {
                                let halo_rect = RECT {
                                    left: box_rect.left - 2,
                                    top: box_rect.top - 2,
                                    right: box_rect.right + 2,
                                    bottom: box_rect.bottom + 2,
                                };
                                if rad_dia > 0 {
                                    let halo_pen = CreatePen(PS_SOLID, 2, focus_halo);
                                    let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                                    let old_p = SelectObject(hdc, halo_pen);
                                    RoundRect(
                                        hdc,
                                        halo_rect.left,
                                        halo_rect.top,
                                        halo_rect.right,
                                        halo_rect.bottom,
                                        rad_dia + 4,
                                        rad_dia + 4,
                                    );
                                    SelectObject(hdc, old_p);
                                    SelectObject(hdc, old_b);
                                    DeleteObject(halo_pen);
                                } else {
                                    let halo_brush = CreateSolidBrush(focus_halo);
                                    FrameRect(hdc, &halo_rect, halo_brush);
                                    DeleteObject(halo_brush as HGDIOBJ);
                                }
                            }
                            if is_focused_any
                                || (komut.border_color.is_some() && komut.border_sides != 0)
                            {
                                let (border_c, pen_w) = if is_focused_any {
                                    (focus_ring, 2)
                                } else if let Some(b) = &komut.border_color {
                                    (rgb(b.r, b.g, b.b), 1)
                                } else {
                                    (0, 1)
                                };
                                let eff_sides = if is_focused_any { 15 } else { komut.border_sides };
                                if eff_sides == 15 {
                                    if rad_dia > 0 {
                                        let pen = CreatePen(PS_SOLID, pen_w, border_c);
                                        let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                                        let old_p = SelectObject(hdc, pen);
                                        RoundRect(
                                            hdc,
                                            box_rect.left,
                                            box_rect.top,
                                            box_rect.right,
                                            box_rect.bottom,
                                            rad_dia,
                                            rad_dia,
                                        );
                                        SelectObject(hdc, old_p);
                                        SelectObject(hdc, old_b);
                                        DeleteObject(pen);
                                    } else {
                                        let border_brush = CreateSolidBrush(border_c);
                                        FrameRect(hdc, &box_rect, border_brush);
                                        DeleteObject(border_brush as HGDIOBJ);
                                    }
                                } else {
                                    let border_brush = CreateSolidBrush(border_c);
                                    let thick = 2;
                                    let left_w = if eff_sides == 8 { 3 } else { 2 };
                                    if (eff_sides & 1) != 0 {
                                        let r = RECT {
                                            left: box_rect.left,
                                            top: box_rect.top,
                                            right: box_rect.right,
                                            bottom: (box_rect.top + thick).min(box_rect.bottom),
                                        };
                                        FillRect(hdc, &r, border_brush);
                                    }
                                    if (eff_sides & 2) != 0 {
                                        let r = RECT {
                                            left: (box_rect.right - thick).max(box_rect.left),
                                            top: box_rect.top,
                                            right: box_rect.right,
                                            bottom: box_rect.bottom,
                                        };
                                        FillRect(hdc, &r, border_brush);
                                    }
                                    if (eff_sides & 4) != 0 {
                                        let r = RECT {
                                            left: box_rect.left,
                                            top: (box_rect.bottom - thick).max(box_rect.top),
                                            right: box_rect.right,
                                            bottom: box_rect.bottom,
                                        };
                                        FillRect(hdc, &r, border_brush);
                                    }
                                    if (eff_sides & 8) != 0 {
                                        let r = RECT {
                                            left: box_rect.left,
                                            top: box_rect.top,
                                            right: (box_rect.left + left_w).min(box_rect.right),
                                            bottom: box_rect.bottom,
                                        };
                                        FillRect(hdc, &r, border_brush);
                                    }
                                    DeleteObject(border_brush as HGDIOBJ);
                                }
                            }

                            // 3.4. `<audio>` / `<video>` kontrol alt cubugu ve zaman cizgisi
                            if komut.media_kind > 0 {
                                if komut.media_kind == 2 {
                                    let strip_h = 28.min((box_rect.bottom - box_rect.top).max(4));
                                    let strip_rect = RECT {
                                        left: box_rect.left,
                                        top: (box_rect.bottom - strip_h).max(box_rect.top),
                                        right: box_rect.right,
                                        bottom: box_rect.bottom,
                                    };
                                    let strip_brush = CreateSolidBrush(rgb(15, 23, 42));
                                    FillRect(hdc, &strip_rect, strip_brush);
                                    DeleteObject(strip_brush as HGDIOBJ);
                                }
                                let track_top = (box_rect.bottom - 5).max(box_rect.top);
                                let track_left = (box_rect.left + 4).min(box_rect.right);
                                let track_right = (box_rect.right - 4).max(track_left + 1);
                                let track_rect = RECT {
                                    left: track_left,
                                    top: track_top,
                                    right: track_right,
                                    bottom: box_rect.bottom.max(track_top + 1),
                                };
                                let track_brush = CreateSolidBrush(rgb(71, 85, 105));
                                FillRect(hdc, &track_rect, track_brush);
                                DeleteObject(track_brush as HGDIOBJ);
                                if let Some(pct) = komut.progress_pct
                                    && pct > 0
                                {
                                    let tw = (track_right - track_left).max(1);
                                    let fw = ((tw * (pct.min(100) as i32)) / 100).max(2);
                                    let fill_rect = RECT {
                                        left: track_left,
                                        top: track_top,
                                        right: (track_left + fw).min(track_right),
                                        bottom: box_rect.bottom.max(track_top + 1),
                                    };
                                    let bar_brush = CreateSolidBrush(rgb(56, 189, 248));
                                    FillRect(hdc, &fill_rect, bar_brush);
                                    DeleteObject(bar_brush as HGDIOBJ);
                                }
                            }

                            // 3.5. `Ctrl+F` sayfa içi arama eşleşmesi vurgusu (aktif turuncu, diğerleri sarı)
                            let match_kind = st.state.find_match_kind(cmd_idx);
                            if let Some(is_active_match) = match_kind {
                                let (hl_fill, hl_border, pen_w) = if is_active_match {
                                    (rgb(253, 186, 116), rgb(234, 88, 12), 2)
                                } else {
                                    (rgb(254, 240, 138), rgb(234, 179, 8), 1)
                                };
                                let hl_brush = CreateSolidBrush(hl_fill);
                                if rad_dia > 0 {
                                    let pen = CreatePen(PS_SOLID, pen_w, hl_border);
                                    let old_b = SelectObject(hdc, hl_brush as HGDIOBJ);
                                    let old_p = SelectObject(hdc, pen);
                                    RoundRect(
                                        hdc,
                                        box_rect.left,
                                        box_rect.top,
                                        box_rect.right,
                                        box_rect.bottom,
                                        rad_dia,
                                        rad_dia,
                                    );
                                    SelectObject(hdc, old_p);
                                    SelectObject(hdc, old_b);
                                    DeleteObject(pen);
                                } else {
                                    FillRect(hdc, &box_rect, hl_brush);
                                    let pen_brush = CreateSolidBrush(hl_border);
                                    FrameRect(hdc, &box_rect, pen_brush);
                                    DeleteObject(pen_brush as HGDIOBJ);
                                }
                                DeleteObject(hl_brush as HGDIOBJ);
                            }

                            let mut text_color = if match_kind.is_some() {
                                anka_paint::RgbColor {
                                    r: 15,
                                    g: 23,
                                    b: 42,
                                }
                            } else {
                                komut.color
                            };
                            let render_text: String = if let Some(input_name) = &komut.input_name {
                                if let Some(typed) = st.state.input_value(input_name)
                                    && !typed.is_empty()
                                {
                                    text_color = anka_paint::RgbColor {
                                        r: 15,
                                        g: 23,
                                        b: 42,
                                    };
                                    let visible = if komut.is_password {
                                        "\u{2022}".repeat(typed.chars().count())
                                    } else {
                                        typed.to_string()
                                    };
                                    let inner_w =
                                        (komut.width as i32 - (komut.padding as i32 * 2) - 10)
                                            .max(24);
                                    if is_focused_input
                                        && let Some((sel_s, sel_e)) =
                                            st.state.input_selection_range()
                                    {
                                        let char_len = visible.chars().count();
                                        let sel_bg = komut.selection_bg.unwrap_or(
                                            anka_paint::RgbColor {
                                                r: 219,
                                                g: 234,
                                                b: 254,
                                            },
                                        );
                                        if sel_e > sel_s
                                            && sel_s == 0
                                            && sel_e >= char_len
                                            && let Some(sc) = komut.selection_color
                                        {
                                            text_color = sc;
                                        }
                                        let sel_brush =
                                            CreateSolidBrush(rgb(sel_bg.r, sel_bg.g, sel_bg.b));
                                        let ret_str = if (sel_s == 0 && sel_e >= char_len)
                                            || komut.is_multiline
                                        {
                                            let sel_rect = RECT {
                                                left: box_rect.left + 2,
                                                top: box_rect.top + 2,
                                                right: (box_rect.right - 2).max(box_rect.left + 3),
                                                bottom: (box_rect.bottom - 2).max(box_rect.top + 3),
                                            };
                                            FillRect(hdc, &sel_rect, sel_brush);
                                            visible
                                        } else {
                                            let (win_str, h_off, rel_cur) =
                                                BrowserState::format_focused_window_with_caret(
                                                    &visible,
                                                    st.state.input_cursor(),
                                                    inner_w,
                                                    komut.font_size as i32,
                                                );
                                            let win_len = win_str.chars().count();
                                            let vis_sel_s = sel_s.saturating_sub(h_off).min(win_len);
                                            let vis_sel_e = sel_e.saturating_sub(h_off).min(win_len);
                                            let pad_px = scale_px(komut.padding as i32, zoom);
                                            let char_w = ((font_px * 56) / 100).max(4);
                                            let base_x = draw_x + pad_x + pad_px;
                                            let min_x = box_rect.left + 2;
                                            let max_x = (box_rect.right - 2).max(min_x + 2);
                                            if vis_sel_e > vis_sel_s {
                                                let x0 = (base_x + (vis_sel_s as i32) * char_w)
                                                    .clamp(min_x, max_x);
                                                let x1 = (base_x + (vis_sel_e as i32) * char_w)
                                                    .clamp(min_x, max_x)
                                                    .max(x0 + 3);
                                                let sel_rect = RECT {
                                                    left: x0,
                                                    top: box_rect.top + 3,
                                                    right: x1,
                                                    bottom: (box_rect.bottom - 3)
                                                        .max(box_rect.top + 5),
                                                };
                                                FillRect(hdc, &sel_rect, sel_brush);
                                            }
                                            let cx = (base_x + (rel_cur as i32) * char_w)
                                                .clamp(min_x, max_x.saturating_sub(2).max(min_x));
                                            let caret_rect = RECT {
                                                left: cx,
                                                top: box_rect.top + 3,
                                                right: cx + 2,
                                                bottom: (box_rect.bottom - 3).max(box_rect.top + 5),
                                            };
                                            let caret_brush = CreateSolidBrush(rgb(37, 99, 235));
                                            FillRect(hdc, &caret_rect, caret_brush);
                                            DeleteObject(caret_brush as HGDIOBJ);
                                            win_str
                                        };
                                        DeleteObject(sel_brush as HGDIOBJ);
                                        ret_str
                                    } else if is_focused_input && !komut.is_multiline {
                                        let (win_str, _h_off, rel_cur) =
                                            BrowserState::format_focused_window_with_caret(
                                                &visible,
                                                st.state.input_cursor(),
                                                inner_w,
                                                komut.font_size as i32,
                                            );
                                        BrowserState::format_focused_with_caret(&win_str, rel_cur)
                                    } else if is_focused_input {
                                        BrowserState::format_focused_with_caret(
                                            &visible,
                                            st.state.input_cursor(),
                                        )
                                    } else {
                                        visible
                                    }
                                } else if is_focused_input {
                                    "|".to_string()
                                } else {
                                    komut.text.clone()
                                }
                            } else {
                                komut.text.clone()
                            };

                            if (!gorsel_cizildi || !matches!(komut.tag.as_str(), "img" | "canvas" | "svg"))
                                && (komut.progress_pct.is_none() || komut.media_kind > 0)
                                && !render_text.is_empty()
                            {
                                let clip_saved = if komut.input_name.is_some()
                                    || komut.tag == "button"
                                    || komut.is_submit
                                    || komut.bg_color.is_some()
                                    || komut.border_color.is_some()
                                {
                                    let dc_id = SaveDC(hdc);
                                    IntersectClipRect(
                                        hdc,
                                        box_rect.left + 1,
                                        box_rect.top + 1,
                                        (box_rect.right - 1).max(box_rect.left + 2),
                                        (box_rect.bottom - 1).max(box_rect.top + 2),
                                    );
                                    Some(dc_id)
                                } else {
                                    None
                                };
                                SetTextColor(hdc, rgb(text_color.r, text_color.g, text_color.b));
                                let prev_char_extra = if komut.letter_spacing != 0 {
                                    Some(SetTextCharacterExtra(
                                        hdc,
                                        scale_px(komut.letter_spacing as i32, zoom),
                                    ))
                                } else {
                                    None
                                };
                                let pad = scale_px(komut.padding as i32, zoom);
                                let box_w = (box_rect.right - box_rect.left).max(1);
                                if komut.is_multiline {
                                    let max_chars = ((box_w - pad * 2).max(40) as usize)
                                        / scale_px(8, zoom).max(4) as usize;
                                    let line_step =
                                        scale_px((komut.font_size as i32 + 5).max(18), zoom)
                                            .max(10);
                                    let max_y = box_rect.bottom - font_px;
                                    for (idx, line) in
                                        BrowserState::wrap_display_lines(&render_text, max_chars)
                                            .iter()
                                            .enumerate()
                                    {
                                        let line_y =
                                            draw_y + pad_y + pad + (idx as i32) * line_step;
                                        if line_y > max_y {
                                            break;
                                        }
                                        if line.is_empty() {
                                            continue;
                                        }
                                        let wide_line = to_wide(line);
                                        TextOutW(
                                            hdc,
                                            draw_x + pad_x + pad,
                                            line_y,
                                            wide_line.as_ptr(),
                                            (wide_line.len() - 1) as i32,
                                        );
                                    }
                                } else {
                                    let wide_render = to_wide(&render_text);
                                    let ch_count = render_text.chars().count() as i32;
                                    let approx_text_w = (ch_count * ((font_px * 56) / 100))
                                        + ((ch_count - 1).max(0)
                                            * scale_px(komut.letter_spacing as i32, zoom));
                                    let text_x = match komut.text_align.as_str() {
                                        "center" => {
                                            box_rect.left + ((box_w - approx_text_w) / 2).max(pad)
                                        }
                                        "right" => {
                                            box_rect.left + (box_w - approx_text_w - pad).max(pad)
                                        }
                                        _ => draw_x + pad_x + pad,
                                    };
                                    TextOutW(
                                        hdc,
                                        text_x,
                                        draw_y + pad_y + pad,
                                        wide_render.as_ptr(),
                                        (wide_render.len() - 1) as i32,
                                    );
                                }
                                if let Some(prev_ex) = prev_char_extra {
                                    SetTextCharacterExtra(hdc, prev_ex);
                                }
                                if let Some(dc_id) = clip_saved {
                                    RestoreDC(hdc, dc_id);
                                }
                            }

                            if komut.scroll_max_y > 0
                                && box_rect.bottom - box_rect.top > 14
                                && box_rect.right - box_rect.left > 16
                            {
                                let track_rect = RECT {
                                    left: (box_rect.right - 7).max(box_rect.left),
                                    top: box_rect.top + 2,
                                    right: (box_rect.right - 2).max(box_rect.left + 1),
                                    bottom: (box_rect.bottom - 2).max(box_rect.top + 4),
                                };
                                let track_brush = CreateSolidBrush(rgb(226, 232, 240));
                                FillRect(hdc, &track_rect, track_brush);
                                DeleteObject(track_brush as HGDIOBJ);

                                let track_h = (track_rect.bottom - track_rect.top).max(8);
                                let box_h_px = (box_rect.bottom - box_rect.top).max(1);
                                let total_h =
                                    box_h_px + scale_px(komut.scroll_max_y as i32, zoom).max(1);
                                let thumb_h = ((box_h_px * track_h) / total_h.max(1))
                                    .clamp(14, track_h);
                                let off_px =
                                    scale_px(komut.scroll_offset_y as i32, zoom).max(0);
                                let max_px =
                                    scale_px(komut.scroll_max_y as i32, zoom).max(1);
                                let thumb_top = track_rect.top
                                    + (((track_h - thumb_h) * off_px) / max_px).clamp(0, track_h - thumb_h);
                                let thumb_rect = RECT {
                                    left: track_rect.left,
                                    top: thumb_top,
                                    right: track_rect.right,
                                    bottom: thumb_top + thumb_h,
                                };
                                let thumb_brush = CreateSolidBrush(rgb(100, 116, 139));
                                FillRect(hdc, &thumb_rect, thumb_brush);
                                DeleteObject(thumb_brush as HGDIOBJ);
                            }
                            if let Some(dc_r) = cmd_rot_dc {
                                RestoreDC(hdc, dc_r);
                            }
                            if let Some(dc_c) = cmd_clip_dc {
                                RestoreDC(hdc, dc_c);
                            }
                        }

                        SelectObject(hdc, old_font);
                        DeleteObject(font as HGDIOBJ);
                    }

                    let canvas_top_sb = top_canvas_offset(st);
                    let vis_h_sb = (client.bottom - canvas_top_sb - STATUS_HEIGHT).max(120);
                    if let Some(sb) = st.state.main_scrollbar_geometry(client.right, vis_h_sb) {
                        let track_rc = RECT {
                            left: sb.track_x,
                            top: canvas_top_sb + sb.track_top.round() as i32,
                            right: sb.track_x + sb.track_w,
                            bottom: canvas_top_sb + (sb.track_top + sb.track_h).round() as i32,
                        };
                        let tr_br = CreateSolidBrush(rgb(226, 232, 240));
                        FillRect(hdc, &track_rc, tr_br);
                        DeleteObject(tr_br as HGDIOBJ);
                        let thumb_rc = RECT {
                            left: sb.track_x + 1,
                            top: canvas_top_sb + sb.thumb_y.round() as i32,
                            right: sb.track_x + sb.track_w - 1,
                            bottom: canvas_top_sb + (sb.thumb_y + sb.thumb_h).round() as i32,
                        };
                        let th_br = CreateSolidBrush(rgb(100, 116, 139));
                        FillRect(hdc, &thumb_rc, th_br);
                        DeleteObject(th_br as HGDIOBJ);
                    }

                    if st.state.is_loading() {
                        let canvas_top = top_canvas_offset(st);
                        let canvas_w = (client.right - client.left).max(120);
                        let track_rc = RECT {
                            left: 0,
                            top: canvas_top,
                            right: client.right,
                            bottom: canvas_top + 3,
                        };
                        let track_br = CreateSolidBrush(rgb(219, 234, 254));
                        FillRect(hdc, &track_rc, track_br);
                        DeleteObject(track_br as HGDIOBJ);

                        let tick = st.state.loading_tick() as f32;
                        let bar_w = ((canvas_w as f32) * 0.28).clamp(72.0, 240.0) as i32;
                        let travel = (canvas_w - bar_w).max(0);
                        let cycle = ((tick * 0.16) % 2.0) - 1.0;
                        let phase = 1.0 - cycle.abs();
                        let bar_x = (phase * (travel as f32)) as i32;
                        let bar_rc = RECT {
                            left: bar_x,
                            top: canvas_top,
                            right: bar_x + bar_w,
                            bottom: canvas_top + 3,
                        };
                        let bar_br = CreateSolidBrush(rgb(37, 99, 235));
                        FillRect(hdc, &bar_rc, bar_br);
                        DeleteObject(bar_br as HGDIOBJ);

                        let bx = (client.right - 134).max(8);
                        let by = canvas_top + 10;
                        let badge_rc = RECT {
                            left: bx,
                            top: by,
                            right: bx + 122,
                            bottom: by + 26,
                        };
                        let badge_bg = CreateSolidBrush(rgb(15, 23, 42));
                        let badge_border = CreateSolidBrush(rgb(59, 130, 246));
                        FillRect(hdc, &badge_rc, badge_bg);
                        FrameRect(hdc, &badge_rc, badge_border);
                        DeleteObject(badge_bg as HGDIOBJ);
                        DeleteObject(badge_border as HGDIOBJ);
                        let badge_font = CreateFontW(
                            -13,
                            0,
                            0,
                            0,
                            FW_BOLD,
                            0,
                            0,
                            0,
                            DEFAULT_CHARSET,
                            OUT_DEFAULT_PRECIS,
                            CLIP_DEFAULT_PRECIS,
                            CLEARTYPE_QUALITY,
                            DEFAULT_PITCH,
                            face.as_ptr(),
                        );
                        let old_bf = SelectObject(hdc, badge_font as HGDIOBJ);
                        SetTextColor(hdc, rgb(248, 250, 252));
                        let dots = match st.state.loading_tick() % 4 {
                            0 => "",
                            1 => ".",
                            2 => "..",
                            _ => "...",
                        };
                        let wide_b = to_wide(&format!(
                            "{} Yukleniyor{dots}",
                            st.state.loading_spinner_frame()
                        ));
                        TextOutW(
                            hdc,
                            bx + 10,
                            by + 5,
                            wide_b.as_ptr(),
                            (wide_b.len() - 1) as i32,
                        );
                        SelectObject(hdc, old_bf);
                        DeleteObject(badge_font as HGDIOBJ);
                    }

                    // 5. Alt durum çubuğu yazısını çiz
                    let status_font = CreateFontW(
                        -14,
                        0,
                        0,
                        0,
                        FW_NORMAL,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET,
                        OUT_DEFAULT_PRECIS,
                        CLIP_DEFAULT_PRECIS,
                        CLEARTYPE_QUALITY,
                        DEFAULT_PITCH,
                        face.as_ptr(),
                    );
                    let old_font = SelectObject(hdc, status_font as HGDIOBJ);
                    SetTextColor(
                        hdc,
                        if st.state.is_dark_theme() {
                            rgb(203, 213, 225)
                        } else {
                            rgb(51, 65, 85)
                        },
                    );
                    let wide_status = to_wide(&st.state.status_message());
                    TextOutW(
                        hdc,
                        12,
                        client.bottom - STATUS_HEIGHT + 6,
                        wide_status.as_ptr(),
                        (wide_status.len() - 1) as i32,
                    );
                    let (load_txt, load_kind) = st.state.page_load_badge();
                    let load_color = match load_kind {
                        "busy" => rgb(37, 99, 235),
                        "cache" => rgb(180, 83, 9),
                        "err" => rgb(220, 38, 38),
                        _ => rgb(22, 163, 74),
                    };
                    SetTextColor(hdc, load_color);
                    let wide_load = to_wide(&load_txt);
                    let approx_load_w = (load_txt.chars().count() as i32) * 7;
                    let load_x = (client.right - approx_load_w - 16).max(20);
                    TextOutW(
                        hdc,
                        load_x,
                        client.bottom - STATUS_HEIGHT + 6,
                        wide_load.as_ptr(),
                        (wide_load.len() - 1) as i32,
                    );
                    SelectObject(hdc, old_font);
                    DeleteObject(status_font as HGDIOBJ);
                }

                EndPaint(hwnd, &ps);
            }
            0
        }

        WM_DESTROY => {
            unsafe {
                let b = DARK_EDIT_BRUSH.swap(0, Ordering::Relaxed);
                if b != 0 {
                    DeleteObject(b as HGDIOBJ);
                }
                KillTimer(hwnd, ID_TIMER_ASYNC);
                PostQuitMessage(0);
            }
            0
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn pencereyi_baslat(baslangic_adresi: &str) {
    let state = BrowserState::new(baslangic_adresi, 940);
    let title_str = state.window_title();

    if let Ok(mut guard) = DURUM.lock() {
        *guard = Some(PencereDurumu {
            tab_buttons: [0usize; MAX_TAB_SLOTS],
            tab_close_buttons: [0usize; MAX_TAB_SLOTS],
            bm_bar_buttons: [0usize; MAX_BOOKMARK_BAR_ITEMS],
            suggest_buttons: [0usize; MAX_OMNIBOX_SUGGESTIONS],
            suggest_urls: Vec::new(),
            btn_new_tab: 0,
            btn_reload: 0,
            btn_sec_badge: 0,
            btn_bookmark_toggle: 0,
            btn_reader: 0,
            btn_shield: 0,
            btn_zoom_out: 0,
            btn_zoom_reset: 0,
            btn_zoom_in: 0,
            btn_menu: 0,
            url_edit: 0,
            btn_go: 0,
            find_label: 0,
            find_edit: 0,
            btn_find_prev: 0,
            btn_find_next: 0,
            find_info_label: 0,
            btn_find_close: 0,
            tab_search_open: false,
            tab_search_query: String::new(),
            tab_search_selected: 0,
            tab_search_label: 0,
            tab_search_edit: 0,
            btn_tab_search_prev: 0,
            btn_tab_search_next: 0,
            btn_tab_search_go: 0,
            tab_search_info_label: 0,
            btn_tab_search_close: 0,
            btn_dl_toast: 0,
            btn_dl_dismiss: 0,
            btn_siteinfo_text: 0,
            btn_siteinfo_shield: 0,
            btn_siteinfo_settings: 0,
            btn_siteinfo_close: 0,
            state,
        });
    }

    unsafe {
        let hinst = GetModuleHandleW(null());
        let class_name = to_wide("AnkaBrowserWindowClass");
        let title = to_wide(&title_str);

        let wc = WNDCLASSW {
            style: 0x0003,
            lpfnWndProc: wnd_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(rgb(255, 255, 255)),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };

        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            920,
            640,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );

        // Eğer kullanıcı komut satırından özel bir adres verdiyse kutuya onu yaz
        if let Ok(guard) = DURUM.lock()
            && let Some(st) = guard.as_ref()
            && st.url_edit != 0
        {
            let wide_url = to_wide(baslangic_adresi);
            SUPPRESS_WIN32_URL_CHANGE.store(true, Ordering::SeqCst);
            SetWindowTextW(st.url_edit as HWND, wide_url.as_ptr());
            SUPPRESS_WIN32_URL_CHANGE.store(false, Ordering::SeqCst);
        }

        ShowWindow(hwnd, 5);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_SYSKEYDOWN {
                let alt = (GetKeyState(VK_MENU) as u16 & 0x8000) != 0;
                if alt && msg.wParam == VK_LEFT {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_BACK, 0);
                    continue;
                } else if alt && msg.wParam == VK_RIGHT {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_FORWARD, 0);
                    continue;
                }
            }
            if msg.message == WM_KEYDOWN {
                let ctrl = (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
                let shift = (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
                let (
                    input_focused,
                    nav_focused,
                    find_open,
                    find_edit_hwnd,
                    tab_search_open,
                    tab_search_edit_hwnd,
                    url_edit_hwnd,
                ) = DURUM
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|s| {
                            (
                                s.state.focused_input().is_some(),
                                s.state.focused_nav_cmd().is_some(),
                                s.state.is_find_open(),
                                s.find_edit as HWND,
                                s.tab_search_open,
                                s.tab_search_edit as HWND,
                                s.url_edit as HWND,
                            )
                        })
                    })
                    .unwrap_or((false, false, false, null_mut(), false, null_mut(), null_mut()));

                if msg.hwnd == url_edit_hwnd && msg.wParam == VK_RETURN {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_GO, 0);
                    continue;
                } else if msg.hwnd == url_edit_hwnd && msg.wParam == VK_ESCAPE {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && !st.suggest_urls.is_empty()
                    {
                        st.suggest_urls.clear();
                        win32_relayout_bars(hwnd, st);
                        InvalidateRect(hwnd, null(), 1);
                        continue;
                    }
                } else if input_focused
                    && ctrl
                    && !shift
                    && msg.hwnd != url_edit_hwnd
                    && msg.hwnd != find_edit_hwnd
                    && msg.hwnd != tab_search_edit_hwnd
                    && matches!(
                        msg.wParam,
                        w if w == b'A' as usize
                            || w == b'C' as usize
                            || w == b'X' as usize
                            || w == b'V' as usize
                    )
                {
                    if msg.wParam == b'A' as usize {
                        if let Ok(mut guard) = DURUM.lock()
                            && let Some(st) = guard.as_mut()
                            && st.state.select_all_input()
                        {
                            InvalidateRect(hwnd, null(), 1);
                        }
                    } else if msg.wParam == b'C' as usize {
                        let copy_txt = DURUM
                            .lock()
                            .ok()
                            .and_then(|g| g.as_ref().and_then(|s| s.state.copy_focused_input()));
                        if let Some(txt) = copy_txt {
                            win32_copy_to_clipboard(hwnd, &txt);
                        }
                    } else if msg.wParam == b'X' as usize {
                        let cut_txt = DURUM
                            .lock()
                            .ok()
                            .and_then(|mut g| g.as_mut().and_then(|s| s.state.cut_focused_input()));
                        if let Some(txt) = cut_txt {
                            win32_copy_to_clipboard(hwnd, &txt);
                            InvalidateRect(hwnd, null(), 1);
                        }
                    } else if let Some(pasted) = win32_read_from_clipboard(hwnd)
                        && let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.paste_into_focused_input(&pasted)
                    {
                        InvalidateRect(hwnd, null(), 1);
                    }
                    continue;
                } else if !ctrl
                    && msg.hwnd != url_edit_hwnd
                    && msg.hwnd != find_edit_hwnd
                    && msg.hwnd != tab_search_edit_hwnd
                    && msg.wParam == VK_TAB
                {
                    let mut rc = RECT {
                        left: 0,
                        top: 0,
                        right: 900,
                        bottom: 600,
                    };
                    GetClientRect(hwnd, &mut rc);
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.focus_next_interactive(shift)
                    {
                        let visible_h =
                            (rc.bottom - top_canvas_offset(st) - STATUS_HEIGHT).max(200);
                        let zoom_vh = ((visible_h * 100) / st.state.zoom_percent().max(50) as i32)
                            .max(200);
                        st.state.ensure_focused_visible(zoom_vh);
                        SetFocus(hwnd);
                        InvalidateRect(hwnd, null(), 1);
                        continue;
                    }
                } else if (input_focused || nav_focused)
                    && msg.hwnd != url_edit_hwnd
                    && msg.hwnd != find_edit_hwnd
                    && msg.hwnd != tab_search_edit_hwnd
                    && msg.wParam == VK_ESCAPE
                {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.blur_focus()
                    {
                        InvalidateRect(hwnd, null(), 1);
                        continue;
                    }
                } else if !input_focused
                    && nav_focused
                    && !ctrl
                    && msg.hwnd != url_edit_hwnd
                    && msg.hwnd != find_edit_hwnd
                    && msg.hwnd != tab_search_edit_hwnd
                    && (msg.wParam == VK_RETURN || msg.wParam == VK_SPACE)
                {
                    let act = DURUM
                        .lock()
                        .ok()
                        .and_then(|mut g| {
                            g.as_mut().map(|st| {
                                let res = st.state.activate_focused_interactive();
                                if res == ClickAction::Redraw {
                                    pencereyi_yenile(hwnd, st);
                                }
                                res
                            })
                        })
                        .unwrap_or(ClickAction::None);
                    if act != ClickAction::None {
                        win32_sayfa_eylemi_uygula(hwnd, act);
                        continue;
                    }
                } else if input_focused
                    && msg.hwnd != url_edit_hwnd
                    && msg.hwnd != find_edit_hwnd
                    && msg.hwnd != tab_search_edit_hwnd
                    && matches!(
                        msg.wParam,
                        VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE
                    )
                {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        let changed = match msg.wParam {
                            VK_LEFT => {
                                if shift {
                                    st.state.extend_input_selection_left()
                                } else {
                                    st.state.move_input_cursor_left()
                                }
                            }
                            VK_RIGHT => {
                                if shift {
                                    st.state.extend_input_selection_right()
                                } else {
                                    st.state.move_input_cursor_right()
                                }
                            }
                            VK_HOME => {
                                if shift {
                                    st.state.extend_input_selection_home()
                                } else {
                                    st.state.move_input_cursor_home()
                                }
                            }
                            VK_END => {
                                if shift {
                                    st.state.extend_input_selection_end()
                                } else {
                                    st.state.move_input_cursor_end()
                                }
                            }
                            VK_DELETE => st.state.delete_input_char(),
                            _ => false,
                        };
                        if changed {
                            InvalidateRect(hwnd, null(), 1);
                        }
                    }
                    continue;
                } else if tab_search_open && msg.hwnd == tab_search_edit_hwnd && msg.wParam == VK_ESCAPE {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_TAB_SEARCH_CLOSE, 0);
                    continue;
                } else if find_open && msg.wParam == VK_ESCAPE {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_FIND_CLOSE, 0);
                    continue;
                } else if tab_search_open && msg.wParam == VK_ESCAPE {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_TAB_SEARCH_CLOSE, 0);
                    continue;
                } else if ctrl && msg.wParam == b'F' as usize {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.open_find();
                        pencereyi_yenile(hwnd, st);
                        if st.find_edit != 0 {
                            SetFocus(st.find_edit as HWND);
                        }
                    }
                    continue;
                } else if ctrl && matches!(msg.wParam, VK_OEM_PLUS | VK_ADD) {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.zoom_in();
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && matches!(msg.wParam, VK_OEM_MINUS | VK_SUBTRACT) {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.zoom_out();
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && (msg.wParam == b'0' as usize || msg.wParam == VK_NUMPAD0) {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.zoom_reset();
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if msg.hwnd == find_edit_hwnd && msg.wParam == VK_RETURN {
                    let cmd = if shift {
                        ID_BTN_FIND_PREV
                    } else {
                        ID_BTN_FIND_NEXT
                    };
                    SendMessageW(hwnd, WM_COMMAND, cmd, 0);
                    continue;
                } else if msg.hwnd == tab_search_edit_hwnd && msg.wParam == VK_UP {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_TAB_SEARCH_PREV, 0);
                    continue;
                } else if msg.hwnd == tab_search_edit_hwnd && msg.wParam == VK_DOWN {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_TAB_SEARCH_NEXT, 0);
                    continue;
                } else if msg.hwnd == tab_search_edit_hwnd && msg.wParam == VK_RETURN {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_TAB_SEARCH_GO, 0);
                    continue;
                } else if msg.wParam == VK_F3 || (ctrl && msg.wParam == b'G' as usize) {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        if st.state.is_find_open() {
                            st.state.find_next(shift);
                            pencereyi_yenile(hwnd, st);
                        } else {
                            st.state.open_find();
                            pencereyi_yenile(hwnd, st);
                            if st.find_edit != 0 {
                                SetFocus(st.find_edit as HWND);
                            }
                        }
                    }
                    continue;
                } else if msg.wParam == VK_F9 || (ctrl && shift && msg.wParam == b'R' as usize) {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_READER, 0);
                    continue;
                } else if msg.wParam == VK_F5 || (ctrl && msg.wParam == b'R' as usize) {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_RELOAD, 0);
                    continue;
                } else if ctrl && shift && msg.wParam == b'N' as usize {
                    SendMessageW(hwnd, WM_COMMAND, ID_CTX_NEW_INCOGNITO_TAB, 0);
                    continue;
                } else if ctrl && shift && msg.wParam == b'A' as usize {
                    let close_or_focus = if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        if st.tab_search_open {
                            st.tab_search_open = false;
                            st.tab_search_query.clear();
                            st.tab_search_selected = 0;
                            pencereyi_yenile(hwnd, st);
                            Some(hwnd)
                        } else {
                            st.tab_search_open = true;
                            st.tab_search_query.clear();
                            st.tab_search_selected = 0;
                            pencereyi_yenile(hwnd, st);
                            Some(st.tab_search_edit as HWND)
                        }
                    } else {
                        None
                    };
                    if let Some(target_hwnd) = close_or_focus
                        && !target_hwnd.is_null()
                    {
                        SetFocus(target_hwnd);
                    }
                    continue;
                } else if ctrl && shift && msg.wParam == b'B' as usize {
                    SendMessageW(hwnd, WM_COMMAND, ID_CTX_TOGGLE_BOOKMARKS_BAR, 0);
                    continue;
                } else if ctrl && shift && msg.wParam == b'T' as usize {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.reopen_closed_tab()
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && msg.wParam == b'T' as usize {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_NEW_TAB, 0);
                    continue;
                } else if ctrl && msg.wParam == b'W' as usize {
                    SendMessageW(hwnd, WM_COMMAND, ID_BTN_CLOSE_TAB, 0);
                    continue;
                } else if ctrl && msg.wParam == b'L' as usize {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        st.state.blur_input();
                        if st.url_edit != 0 {
                            SetFocus(st.url_edit as HWND);
                            SendMessageW(st.url_edit as HWND, EM_SETSEL, 0, -1isize);
                        }
                    }
                    InvalidateRect(hwnd, null(), 1);
                    continue;
                } else if msg.wParam == VK_F12 {
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/gelistirici", true);
                    continue;
                } else if ctrl && msg.wParam == VK_OEM_COMMA {
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/ayarlar", true);
                    continue;
                } else if ctrl && shift && msg.wParam == VK_PRIOR {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.active_tab > 0
                        && st.state.move_tab(st.state.active_tab, st.state.active_tab - 1)
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && shift && msg.wParam == VK_NEXT {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.active_tab + 1 < st.state.tabs.len()
                        && st.state.move_tab(st.state.active_tab, st.state.active_tab + 1)
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && msg.wParam == VK_TAB {
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.cycle_tab(shift)
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && (b'1' as usize..=b'5' as usize).contains(&msg.wParam) {
                    let tab_num = (msg.wParam - b'0' as usize).max(1);
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                        && st.state.switch_tab_number(tab_num)
                    {
                        pencereyi_yenile(hwnd, st);
                    }
                    continue;
                } else if ctrl && msg.wParam == b'O' as usize {
                    win32_open_file_with_dialog(hwnd);
                    continue;
                } else if ctrl && msg.wParam == b'H' as usize {
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/gecmis", true);
                    continue;
                } else if ctrl && msg.wParam == b'J' as usize {
                    sayfayi_yukle_ve_yenile(hwnd, "http://anka.local/indirilenler", true);
                    continue;
                } else if ctrl && msg.wParam == b'S' as usize {
                    win32_save_page_with_dialog(hwnd);
                    continue;
                } else if ctrl && msg.wParam == b'U' as usize {
                    let cur = DURUM
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|s| s.state.current_url().to_string()))
                        .unwrap_or_default();
                    if !cur.is_empty() && !cur.starts_with("view-source:") {
                        sayfayi_yukle_ve_yenile(hwnd, &format!("view-source:{cur}"), true);
                    }
                    continue;
                } else if !input_focused
                    && msg.hwnd != url_edit_hwnd
                    && msg.hwnd != find_edit_hwnd
                    && msg.hwnd != tab_search_edit_hwnd
                    && matches!(
                        msg.wParam,
                        VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END
                    )
                {
                    let mut rc = RECT {
                        left: 0,
                        top: 0,
                        right: 900,
                        bottom: 600,
                    };
                    GetClientRect(hwnd, &mut rc);
                    if let Ok(mut guard) = DURUM.lock()
                        && let Some(st) = guard.as_mut()
                    {
                        let visible_h =
                            (rc.bottom - top_canvas_offset(st) - STATUS_HEIGHT).max(200);
                        let zoom_vh = ((visible_h * 100) / st.state.zoom_percent().max(50) as i32)
                            .max(200);
                        match msg.wParam {
                            VK_UP => st.state.scroll_by_clamped(-48, zoom_vh),
                            VK_DOWN => st.state.scroll_by_clamped(48, zoom_vh),
                            VK_PRIOR => st.state.scroll_page(zoom_vh, true),
                            VK_NEXT => st.state.scroll_page(zoom_vh, false),
                            VK_HOME => st.state.scroll_home(),
                            VK_END => st.state.scroll_end(zoom_vh),
                            _ => {}
                        }
                        InvalidateRect(hwnd, null(), 0);
                    }
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
