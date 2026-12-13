// Anka Browser - Sıfır Bağımlılıklı Yerel Linux Masaüstü Penceresi (GTK3 + Cairo + Pango + dlopen)
// Derleme sırasında `libgtk-3-dev` / `libcairo2-dev` / `libpango1.0-dev` paketi GEREKTİRMEZ!
// Çalışma zamanında (runtime) sistemde zaten kurulu bulunan `libgtk-3.so.0`, `libgdk-3.so.0`,
// `libgobject-2.0.so.0`, `libcairo.so.2` ve opsiyonel Pango (`libpango-1.0.so.0` / `libpangocairo-1.0.so.0`)
// kütüphanelerini POSIX `dlopen` + `dlsym` ile yükler.
// Böylece hem tüm Linux dağıtımlarında (Wayland & X11) hem de ekransız CI sunucularında kusursuz çalışır.

#![cfg(target_os = "linux")]

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_ulong, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::browser_state::{BrowserState, ClickAction, CursorKind};

// GTK / GDK / Cairo opak C işaretçi tipleri:
type GtkWidget = c_void;
type GtkWindow = c_void;
type GtkContainer = c_void;
type GtkBox = c_void;
type GtkButton = c_void;
type GtkEntry = c_void;
type GtkLabel = c_void;
type GdkEvent = c_void;
type CairoT = c_void;
type CairoSurfaceT = c_void;
type PangoLayout = c_void;
type PangoFontDescription = c_void;
type GCallback = *const c_void;

const RTLD_NOW: c_int = 2;

// GTK Sabitleri:
const GTK_WINDOW_TOPLEVEL: c_int = 0;
const GTK_ORIENTATION_HORIZONTAL: c_int = 0;
const GTK_ORIENTATION_VERTICAL: c_int = 1;
const GTK_FILE_CHOOSER_ACTION_OPEN: c_int = 0;
const GTK_FILE_CHOOSER_ACTION_SAVE: c_int = 1;
const GTK_RESPONSE_ACCEPT: c_int = -3;
const GTK_RESPONSE_CANCEL: c_int = -6;

// GDK Fare, Klavye ve Kaydırma Olay Maskeleri:
const GDK_POINTER_MOTION_MASK: c_int = 1 << 2;
const GDK_BUTTON_PRESS_MASK: c_int = 1 << 8;
const GDK_BUTTON_RELEASE_MASK: c_int = 1 << 9;
const GDK_KEY_PRESS_MASK: c_int = 1 << 10;
const GDK_SCROLL_MASK: c_int = 1 << 21;
const GDK_SMOOTH_SCROLL_MASK: c_int = 1 << 23;

// GDK Modifiye Maskeleri ve Özel Tuş Kodları (`gdkkeysyms.h`):
const GDK_SHIFT_MASK: u32 = 1 << 0;
const GDK_CONTROL_MASK: u32 = 1 << 2;
const GDK_MOD1_MASK: u32 = 1 << 3;
const GDK_KEY_BACKSPACE: u32 = 0xff08;
const GDK_KEY_TAB: u32 = 0xff09;
const GDK_KEY_RETURN: u32 = 0xff0d;
const GDK_KEY_SPACE: u32 = 0x0020;
const GDK_KEY_ESCAPE: u32 = 0xff1b;
const GDK_KEY_HOME: u32 = 0xff50;
const GDK_KEY_LEFT: u32 = 0xff51;
const GDK_KEY_UP: u32 = 0xff52;
const GDK_KEY_RIGHT: u32 = 0xff53;
const GDK_KEY_DOWN: u32 = 0xff54;
const GDK_KEY_PAGE_UP: u32 = 0xff55;
const GDK_KEY_PAGE_DOWN: u32 = 0xff56;
const GDK_KEY_END: u32 = 0xff57;
const GDK_KEY_DELETE: u32 = 0xffff;
const GDK_KEY_KP_ENTER: u32 = 0xff8d;
const GDK_KEY_F3: u32 = 0xffc0;
const GDK_KEY_F5: u32 = 0xffc2;
const GDK_KEY_F9: u32 = 0xffc6;
const GDK_KEY_F12: u32 = 0xffc9;
const GDK_KEY_KP_ADD: u32 = 0xffab;
const GDK_KEY_KP_SUBTRACT: u32 = 0xffad;
const GDK_KEY_KP_0: u32 = 0xffb0;
const GDK_KEY_ISO_LEFT_TAB: u32 = 0xfe20;

// GDK Kaydırma Yönleri:
const GDK_SCROLL_UP: c_int = 0;
const GDK_SCROLL_DOWN: c_int = 1;

// Cairo Yazı ve Görsel Biçim Sabitleri:
const CAIRO_FONT_SLANT_NORMAL: c_int = 0;
const CAIRO_FONT_SLANT_ITALIC: c_int = 1;
const CAIRO_FONT_WEIGHT_NORMAL: c_int = 0;
const CAIRO_FONT_WEIGHT_BOLD: c_int = 1;
const CAIRO_FORMAT_ARGB32: c_int = 0;

// Sekme çubuğunda aynı anda gösterilecek maksimum hızlı sekme butonu sayısı:
const MAX_TAB_SLOTS: usize = 5;
const MAX_OMNIBOX_SUGGESTIONS: usize = 4;
const MAX_BOOKMARK_BAR_ITEMS: usize = 8;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// Çok dilli metin şekillendirme (Arapça, Japonca, Çince, Türkçe ve emoji fallback) ve piksel ölçümü için opsiyonel Pango API:
struct PangoApi {
    pango_cairo_create_layout: unsafe extern "C" fn(*mut CairoT) -> *mut PangoLayout,
    pango_cairo_show_layout: unsafe extern "C" fn(*mut CairoT, *mut PangoLayout),
    pango_font_description_from_string:
        unsafe extern "C" fn(*const c_char) -> *mut PangoFontDescription,
    pango_font_description_set_absolute_size:
        unsafe extern "C" fn(*mut PangoFontDescription, c_double),
    pango_font_description_free: unsafe extern "C" fn(*mut PangoFontDescription),
    pango_layout_set_text: unsafe extern "C" fn(*mut PangoLayout, *const c_char, c_int),
    pango_layout_set_font_description:
        unsafe extern "C" fn(*mut PangoLayout, *const PangoFontDescription),
    pango_layout_get_pixel_size: unsafe extern "C" fn(*mut PangoLayout, *mut c_int, *mut c_int),
    g_object_unref: unsafe extern "C" fn(*mut c_void),
}

/// Çalışma zamanında dinamik olarak yüklenen GTK3 + GDK3 + GObject + Cairo (+ Pango) C fonksiyon tablosu:
struct GtkCairoApi {
    gtk_init_check: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int,
    gtk_main: unsafe extern "C" fn(),
    gtk_main_quit: unsafe extern "C" fn(),
    gtk_window_new: unsafe extern "C" fn(c_int) -> *mut GtkWidget,
    gtk_window_set_title: unsafe extern "C" fn(*mut GtkWindow, *const c_char),
    gtk_window_set_default_size: unsafe extern "C" fn(*mut GtkWindow, c_int, c_int),
    gtk_box_new: unsafe extern "C" fn(c_int, c_int) -> *mut GtkWidget,
    gtk_box_pack_start: unsafe extern "C" fn(*mut GtkBox, *mut GtkWidget, c_int, c_int, u32),
    gtk_container_add: unsafe extern "C" fn(*mut GtkContainer, *mut GtkWidget),
    gtk_button_new_with_label: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    gtk_button_set_label: unsafe extern "C" fn(*mut GtkButton, *const c_char),
    gtk_entry_new: unsafe extern "C" fn() -> *mut GtkWidget,
    gtk_entry_set_text: unsafe extern "C" fn(*mut GtkEntry, *const c_char),
    gtk_entry_get_text: unsafe extern "C" fn(*mut GtkEntry) -> *const c_char,
    gtk_label_new: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    gtk_label_set_text: unsafe extern "C" fn(*mut GtkLabel, *const c_char),
    gtk_widget_set_halign: unsafe extern "C" fn(*mut GtkWidget, c_int),
    gtk_drawing_area_new: unsafe extern "C" fn() -> *mut GtkWidget,
    gtk_widget_add_events: unsafe extern "C" fn(*mut GtkWidget, c_int),
    gtk_widget_queue_draw: unsafe extern "C" fn(*mut GtkWidget),
    gtk_widget_get_allocated_width: unsafe extern "C" fn(*mut GtkWidget) -> c_int,
    gtk_widget_get_allocated_height: unsafe extern "C" fn(*mut GtkWidget) -> c_int,
    gtk_widget_show: unsafe extern "C" fn(*mut GtkWidget),
    gtk_widget_hide: unsafe extern "C" fn(*mut GtkWidget),
    gtk_widget_show_all: unsafe extern "C" fn(*mut GtkWidget),
    gtk_widget_set_can_focus: unsafe extern "C" fn(*mut GtkWidget, c_int),
    gtk_widget_grab_focus: unsafe extern "C" fn(*mut GtkWidget),
    gtk_menu_new: unsafe extern "C" fn() -> *mut GtkWidget,
    gtk_menu_item_new_with_label: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    gtk_menu_shell_append: unsafe extern "C" fn(*mut c_void, *mut GtkWidget),
    gtk_menu_popup_at_pointer: unsafe extern "C" fn(*mut c_void, *const GdkEvent),

    gdk_event_get_coords: unsafe extern "C" fn(*const GdkEvent, *mut c_double, *mut c_double) -> c_int,
    gdk_event_get_button: unsafe extern "C" fn(*const GdkEvent, *mut u32) -> c_int,
    gdk_event_get_scroll_direction: unsafe extern "C" fn(*const GdkEvent, *mut c_int) -> c_int,
    gdk_event_get_scroll_deltas:
        unsafe extern "C" fn(*const GdkEvent, *mut c_double, *mut c_double) -> c_int,
    gdk_event_get_keyval: unsafe extern "C" fn(*const GdkEvent, *mut u32) -> c_int,
    gdk_event_get_state: unsafe extern "C" fn(*const GdkEvent, *mut u32) -> c_int,
    gdk_keyval_to_unicode: unsafe extern "C" fn(u32) -> u32,
    gdk_threads_add_timeout:
        unsafe extern "C" fn(u32, unsafe extern "C" fn(*mut c_void) -> c_int, *mut c_void) -> u32,

    g_signal_connect_data: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        GCallback,
        *mut c_void,
        *const c_void,
        c_int,
    ) -> c_ulong,

    cairo_set_source_rgb: unsafe extern "C" fn(*mut CairoT, c_double, c_double, c_double),
    cairo_set_source_rgba:
        unsafe extern "C" fn(*mut CairoT, c_double, c_double, c_double, c_double),
    cairo_rectangle: unsafe extern "C" fn(*mut CairoT, c_double, c_double, c_double, c_double),
    cairo_new_sub_path: unsafe extern "C" fn(*mut CairoT),
    cairo_arc: unsafe extern "C" fn(*mut CairoT, c_double, c_double, c_double, c_double, c_double),
    cairo_close_path: unsafe extern "C" fn(*mut CairoT),
    cairo_clip: unsafe extern "C" fn(*mut CairoT),
    cairo_fill: unsafe extern "C" fn(*mut CairoT),
    cairo_stroke: unsafe extern "C" fn(*mut CairoT),
    cairo_set_line_width: unsafe extern "C" fn(*mut CairoT, c_double),
    cairo_select_font_face: unsafe extern "C" fn(*mut CairoT, *const c_char, c_int, c_int),
    cairo_set_font_size: unsafe extern "C" fn(*mut CairoT, c_double),
    cairo_move_to: unsafe extern "C" fn(*mut CairoT, c_double, c_double),
    cairo_show_text: unsafe extern "C" fn(*mut CairoT, *const c_char),
    cairo_image_surface_create_for_data:
        unsafe extern "C" fn(*mut u8, c_int, c_int, c_int, c_int) -> *mut CairoSurfaceT,
    cairo_set_source_surface: unsafe extern "C" fn(*mut CairoT, *mut CairoSurfaceT, c_double, c_double),
    cairo_surface_destroy: unsafe extern "C" fn(*mut CairoSurfaceT),
    cairo_save: unsafe extern "C" fn(*mut CairoT),
    cairo_restore: unsafe extern "C" fn(*mut CairoT),
    cairo_translate: unsafe extern "C" fn(*mut CairoT, c_double, c_double),
    cairo_rotate: unsafe extern "C" fn(*mut CairoT, c_double),
    cairo_scale: unsafe extern "C" fn(*mut CairoT, c_double, c_double),
    cairo_paint: unsafe extern "C" fn(*mut CairoT),
    pango: Option<PangoApi>,
    file_dialog: Option<FileDialogApi>,
    chrome_style: Option<ChromeStyleApi>,
    clipboard: Option<ClipboardApi>,
    cursor: Option<CursorApi>,
}

struct CursorApi {
    gdk_display_get_default: unsafe extern "C" fn() -> *mut c_void,
    gdk_cursor_new_from_name: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    gtk_widget_get_window: unsafe extern "C" fn(*mut GtkWidget) -> *mut c_void,
    gdk_window_set_cursor: unsafe extern "C" fn(*mut c_void, *mut c_void),
    g_object_unref: unsafe extern "C" fn(*mut c_void),
}

unsafe fn load_cursor_api(
    gtk: *mut c_void,
    gdk: *mut c_void,
    gobj: *mut c_void,
) -> Option<CursorApi> {
    unsafe {
        Some(CursorApi {
            gdk_display_get_default: load_sym(gdk, c"gdk_display_get_default")?,
            gdk_cursor_new_from_name: load_sym(gdk, c"gdk_cursor_new_from_name")?,
            gtk_widget_get_window: load_sym(gtk, c"gtk_widget_get_window")?,
            gdk_window_set_cursor: load_sym(gdk, c"gdk_window_set_cursor")?,
            g_object_unref: load_sym(gobj, c"g_object_unref")?,
        })
    }
}

static LAST_CURSOR_KIND: AtomicU8 = AtomicU8::new(u8::MAX);

unsafe fn update_canvas_cursor(api: &GtkCairoApi, widget: *mut GtkWidget, kind: CursorKind) {
    let Some(cur_api) = &api.cursor else { return };
    if widget.is_null() {
        return;
    }
    let code = match kind {
        CursorKind::Default => 0,
        CursorKind::Pointer => 1,
        CursorKind::Text => 2,
    };
    if LAST_CURSOR_KIND.load(Ordering::Relaxed) == code {
        return;
    }
    unsafe {
        let gdk_win = (cur_api.gtk_widget_get_window)(widget);
        let display = (cur_api.gdk_display_get_default)();
        if gdk_win.is_null() || display.is_null() {
            return;
        }
        let name = match kind {
            CursorKind::Default => c"default",
            CursorKind::Pointer => c"pointer",
            CursorKind::Text => c"text",
        };
        let cursor = (cur_api.gdk_cursor_new_from_name)(display, name.as_ptr());
        (cur_api.gdk_window_set_cursor)(gdk_win, cursor);
        if !cursor.is_null() {
            (cur_api.g_object_unref)(cursor);
        }
        LAST_CURSOR_KIND.store(code, Ordering::Relaxed);
    }
}

const GTK_STYLE_PROVIDER_PRIORITY_APPLICATION: u32 = 600;

/// GTK3 CSS tema ve modernize edilmiş Chrome kontrolleri için opsiyonel stil API'si:
struct ChromeStyleApi {
    gtk_css_provider_new: unsafe extern "C" fn() -> *mut c_void,
    gtk_css_provider_load_from_data:
        unsafe extern "C" fn(*mut c_void, *const c_char, isize, *mut *mut c_void) -> c_int,
    gtk_style_context_add_provider_for_screen:
        unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
    gtk_widget_get_style_context: unsafe extern "C" fn(*mut GtkWidget) -> *mut c_void,
    gtk_style_context_add_class: unsafe extern "C" fn(*mut c_void, *const c_char),
    gtk_style_context_remove_class: unsafe extern "C" fn(*mut c_void, *const c_char),
    gtk_widget_set_name: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    gtk_widget_set_tooltip_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    gtk_entry_set_placeholder_text: unsafe extern "C" fn(*mut GtkEntry, *const c_char),
    gdk_screen_get_default: unsafe extern "C" fn() -> *mut c_void,
    gtk_menu_popup_at_widget:
        unsafe extern "C" fn(*mut c_void, *mut GtkWidget, c_int, c_int, *const GdkEvent),
}

unsafe fn load_chrome_style_api(gtk: *mut c_void, gdk: *mut c_void) -> Option<ChromeStyleApi> {
    unsafe {
        Some(ChromeStyleApi {
            gtk_css_provider_new: load_sym(gtk, c"gtk_css_provider_new")?,
            gtk_css_provider_load_from_data: load_sym(gtk, c"gtk_css_provider_load_from_data")?,
            gtk_style_context_add_provider_for_screen: load_sym(
                gtk,
                c"gtk_style_context_add_provider_for_screen",
            )?,
            gtk_widget_get_style_context: load_sym(gtk, c"gtk_widget_get_style_context")?,
            gtk_style_context_add_class: load_sym(gtk, c"gtk_style_context_add_class")?,
            gtk_style_context_remove_class: load_sym(gtk, c"gtk_style_context_remove_class")?,
            gtk_widget_set_name: load_sym(gtk, c"gtk_widget_set_name")?,
            gtk_widget_set_tooltip_text: load_sym(gtk, c"gtk_widget_set_tooltip_text")?,
            gtk_entry_set_placeholder_text: load_sym(gtk, c"gtk_entry_set_placeholder_text")?,
            gdk_screen_get_default: load_sym(gdk, c"gdk_screen_get_default")?,
            gtk_menu_popup_at_widget: load_sym(gtk, c"gtk_menu_popup_at_widget")?,
        })
    }
}

const ANKA_CHROME_CSS_LIGHT: &str = r#"
#anka-tabbar {
    background-color: #eef2f6;
    padding: 6px 10px 0px 10px;
}
#anka-tabbar .anka-tab-wrap {
    background-color: transparent;
    border-radius: 10px 10px 0px 0px;
    margin-right: 4px;
}
#anka-tabbar .anka-tab-wrap:hover {
    background-color: #dce3ec;
}
#anka-tabbar .anka-tab-wrap-active {
    background-color: #ffffff;
    box-shadow: inset 0px 2px 0px #2563eb;
}
#anka-tabbar button.anka-tab {
    background-image: none;
    background-color: transparent;
    color: #475569;
    border: none;
    border-radius: 10px 0px 0px 0px;
    padding: 6px 6px 6px 12px;
    margin: 0px;
    font-weight: 500;
    box-shadow: none;
}
#anka-tabbar button.anka-tab:hover {
    color: #0f172a;
}
#anka-tabbar button.anka-tab-active {
    background-image: none;
    background-color: transparent;
    color: #0f172a;
    font-weight: 700;
    box-shadow: none;
}
#anka-tabbar button.anka-tab-close {
    background-image: none;
    background-color: transparent;
    color: #64748b;
    border: none;
    border-radius: 999px;
    padding: 2px 6px;
    margin: 3px 4px 3px 0px;
    font-weight: 700;
    font-size: 12px;
    box-shadow: none;
}
#anka-tabbar button.anka-tab-close:hover {
    background-color: #fee2e2;
    color: #dc2626;
}
#anka-tabbar .anka-tab-pinned button.anka-tab {
    padding: 6px 10px;
}
#anka-tabbar .anka-tab-pinned {
    background-color: rgba(37, 99, 235, 0.12);
}
#anka-tabbar button.anka-tab-action {
    background-image: none;
    background-color: transparent;
    color: #334155;
    border: none;
    border-radius: 999px;
    padding: 4px 10px;
    margin-bottom: 4px;
    font-weight: 700;
    box-shadow: none;
}
#anka-tabbar button.anka-tab-action:hover {
    background-color: #dce3ec;
}
#anka-sec-pill {
    background-image: none;
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 12px;
    font-weight: 700;
    box-shadow: none;
}
#anka-sec-pill.anka-sec-safe {
    background-color: #ecfdf5;
    color: #065f46;
    border: 1px solid #a7f3d0;
}
#anka-sec-pill.anka-sec-local {
    background-color: #eff6ff;
    color: #1e40af;
    border: 1px solid #bfdbfe;
}
#anka-sec-pill.anka-sec-warn {
    background-color: #fef3c7;
    color: #92400e;
    border: 1px solid #fde68a;
}
#anka-toolbar {
    background-color: #ffffff;
    border-bottom: 1px solid #cbd5e1;
    padding: 6px 10px;
}
#anka-toolbar button.anka-nav {
    background-image: none;
    background-color: transparent;
    color: #334155;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 5px 10px;
    box-shadow: none;
}
#anka-toolbar button.anka-nav:hover {
    background-color: #f1f5f9;
    border-color: #e2e8f0;
    color: #0f172a;
}
#anka-toolbar button.anka-bookmark-saved {
    color: #d97706;
    font-weight: 700;
}
#anka-toolbar button.anka-shield-on {
    background-image: none;
    background-color: #ecfdf5;
    color: #065f46;
    border: 1px solid #a7f3d0;
    border-radius: 999px;
    padding: 4px 12px;
    font-weight: 600;
}
#anka-toolbar button.anka-shield-on:hover {
    background-color: #d1fae5;
}
#anka-toolbar button.anka-shield-off {
    background-image: none;
    background-color: #fef2f2;
    color: #991b1b;
    border: 1px solid #fecaca;
    border-radius: 999px;
    padding: 4px 12px;
}
#anka-toolbar button.anka-reader-on {
    background-image: none;
    background-color: #dbeafe;
    color: #1d4ed8;
    border: 1px solid #93c5fd;
    border-radius: 999px;
    padding: 4px 10px;
    font-weight: 700;
}
#anka-toolbar button.anka-zoom-active {
    background-image: none;
    background-color: #dbeafe;
    color: #1d4ed8;
    border: 1px solid #93c5fd;
    border-radius: 999px;
    padding: 4px 10px;
    font-weight: 700;
}
#anka-bookmarks-bar {
    background-color: #f8fafc;
    border-bottom: 1px solid #e2e8f0;
    padding: 3px 10px;
}
#anka-bookmarks-bar button.anka-bm-btn {
    background-image: none;
    background-color: transparent;
    color: #334155;
    border: 1px solid transparent;
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
    box-shadow: none;
}
#anka-bookmarks-bar button.anka-bm-btn:hover {
    background-color: #e2e8f0;
    color: #0f172a;
}
entry#anka-omnibox {
    background-image: none;
    background-color: #f1f5f9;
    color: #0f172a;
    border: 1px solid #cbd5e1;
    border-radius: 999px;
    padding: 5px 14px;
    box-shadow: none;
}
entry#anka-omnibox:focus {
    background-color: #ffffff;
    border-color: #2563eb;
}
#anka-siteinfo {
    background-color: #eff6ff;
    border-bottom: 1px solid #bfdbfe;
    color: #1e3a8a;
    font-size: 12px;
    font-weight: 600;
    padding: 4px 12px;
}
#anka-siteinfo button.anka-info-btn {
    background-image: none;
    background-color: #dbeafe;
    color: #1e40af;
    border: 1px solid #93c5fd;
    border-radius: 6px;
    padding: 2px 8px;
    margin-left: 6px;
    font-size: 11px;
    box-shadow: none;
}
#anka-findbar,
#anka-tab-search-bar {
    background-color: #f8fafc;
    border-bottom: 1px solid #cbd5e1;
    padding: 4px 10px;
}
#anka-find-entry,
#anka-tab-search-entry {
    background-color: #ffffff;
    color: #0f172a;
    border: 1px solid #cbd5e1;
    border-radius: 6px;
    padding: 4px 8px;
}
#anka-find-entry:focus,
#anka-tab-search-entry:focus {
    border-color: #2563eb;
}
#anka-suggest-bar {
    background-color: #ffffff;
    border-bottom: 1px solid #cbd5e1;
    padding: 4px 10px;
}
#anka-suggest-bar button.anka-suggest-btn {
    background-image: none;
    background-color: #f8fafc;
    color: #1e293b;
    border: 1px solid #e2e8f0;
    border-radius: 999px;
    padding: 3px 10px;
    margin-right: 4px;
    font-size: 12px;
    box-shadow: none;
}
#anka-suggest-bar button.anka-suggest-btn:hover {
    background-color: #dbeafe;
    border-color: #93c5fd;
    color: #1d4ed8;
}
#anka-dl-toast {
    background-color: #ecfdf5;
    border-bottom: 1px solid #a7f3d0;
    color: #065f46;
    font-size: 12px;
    font-weight: 600;
    padding: 4px 12px;
}
#anka-dl-toast button.anka-toast-btn {
    background-image: none;
    background-color: #d1fae5;
    color: #065f46;
    border: 1px solid #6ee7b7;
    border-radius: 6px;
    padding: 2px 8px;
    margin-left: 6px;
    font-size: 11px;
    box-shadow: none;
}
#anka-dl-toast button.anka-toast-btn:hover {
    background-color: #a7f3d0;
}
#anka-statusbar {
    background-color: #f8fafc;
    border-top: 1px solid #e2e8f0;
    color: #64748b;
    font-size: 12px;
    padding: 3px 10px;
}
#anka-load-pill {
    border-radius: 999px;
    padding: 1px 8px;
    font-size: 11px;
    font-weight: bold;
}
.anka-load-ok {
    background-color: #dcfce7;
    color: #166534;
}
.anka-load-busy {
    background-color: #dbeafe;
    color: #1d4ed8;
}
.anka-load-cache {
    background-color: #fef3c7;
    color: #92400e;
}
.anka-load-err {
    background-color: #fee2e2;
    color: #991b1b;
}
"#;

const ANKA_CHROME_CSS_DARK: &str = r#"
#anka-tabbar {
    background-color: #0b1120;
    padding: 6px 10px 0px 10px;
}
#anka-tabbar .anka-tab-wrap {
    background-color: transparent;
    border-radius: 10px 10px 0px 0px;
    margin-right: 4px;
}
#anka-tabbar .anka-tab-wrap:hover {
    background-color: #1e293b;
}
#anka-tabbar .anka-tab-wrap-active {
    background-color: #1e293b;
    box-shadow: inset 0px 2px 0px #38bdf8;
}
#anka-tabbar button.anka-tab {
    background-image: none;
    background-color: transparent;
    color: #94a3b8;
    border: none;
    border-radius: 10px 0px 0px 0px;
    padding: 6px 6px 6px 12px;
    margin: 0px;
    font-weight: 500;
    box-shadow: none;
}
#anka-tabbar button.anka-tab:hover {
    color: #f1f5f9;
}
#anka-tabbar button.anka-tab-active {
    background-image: none;
    background-color: transparent;
    color: #f8fafc;
    font-weight: 700;
    box-shadow: none;
}
#anka-tabbar button.anka-tab-close {
    background-image: none;
    background-color: transparent;
    color: #94a3b8;
    border: none;
    border-radius: 999px;
    padding: 2px 6px;
    margin: 3px 4px 3px 0px;
    font-weight: 700;
    font-size: 12px;
    box-shadow: none;
}
#anka-tabbar button.anka-tab-close:hover {
    background-color: #7f1d1d;
    color: #fecaca;
}
#anka-tabbar .anka-tab-pinned button.anka-tab {
    padding: 6px 10px;
}
#anka-tabbar .anka-tab-pinned {
    background-color: rgba(59, 130, 246, 0.18);
}
#anka-tabbar button.anka-tab-action {
    background-image: none;
    background-color: transparent;
    color: #cbd5e1;
    border: none;
    border-radius: 999px;
    padding: 4px 10px;
    margin-bottom: 4px;
    font-weight: 700;
    box-shadow: none;
}
#anka-tabbar button.anka-tab-action:hover {
    background-color: #1e293b;
}
#anka-sec-pill {
    background-image: none;
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 12px;
    font-weight: 700;
    box-shadow: none;
}
#anka-sec-pill.anka-sec-safe {
    background-color: #064e3b;
    color: #a7f3d0;
    border: 1px solid #059669;
}
#anka-sec-pill.anka-sec-local {
    background-color: #172554;
    color: #93c5fd;
    border: 1px solid #2563eb;
}
#anka-sec-pill.anka-sec-warn {
    background-color: #78350f;
    color: #fde68a;
    border: 1px solid #d97706;
}
#anka-toolbar {
    background-color: #1e293b;
    border-bottom: 1px solid #334155;
    padding: 6px 10px;
}
#anka-toolbar button.anka-nav {
    background-image: none;
    background-color: transparent;
    color: #e2e8f0;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 5px 10px;
    box-shadow: none;
}
#anka-toolbar button.anka-nav:hover {
    background-color: #334155;
    border-color: #475569;
    color: #ffffff;
}
#anka-toolbar button.anka-bookmark-saved {
    color: #fbbf24;
    font-weight: 700;
}
#anka-toolbar button.anka-shield-on {
    background-image: none;
    background-color: #064e3b;
    color: #a7f3d0;
    border: 1px solid #059669;
    border-radius: 999px;
    padding: 4px 12px;
    font-weight: 600;
}
#anka-toolbar button.anka-shield-off {
    background-image: none;
    background-color: #7f1d1d;
    color: #fecaca;
    border: 1px solid #dc2626;
    border-radius: 999px;
    padding: 4px 12px;
}
#anka-toolbar button.anka-reader-on {
    background-image: none;
    background-color: #172554;
    color: #93c5fd;
    border: 1px solid #2563eb;
    border-radius: 999px;
    padding: 4px 10px;
    font-weight: 700;
}
entry#anka-omnibox {
    background-image: none;
    background-color: #0f172a;
    color: #f8fafc;
    border: 1px solid #334155;
    border-radius: 999px;
    padding: 5px 14px;
    box-shadow: none;
}
entry#anka-omnibox:focus {
    background-color: #020617;
    border-color: #38bdf8;
}
#anka-siteinfo {
    background-color: #172554;
    border-bottom: 1px solid #1d4ed8;
    color: #dbeafe;
    font-size: 12px;
    font-weight: 600;
    padding: 4px 12px;
}
#anka-siteinfo button.anka-info-btn {
    background-image: none;
    background-color: #1e3a8a;
    color: #dbeafe;
    border: 1px solid #3b82f6;
    border-radius: 6px;
    padding: 2px 8px;
    margin-left: 6px;
    font-size: 11px;
    box-shadow: none;
}
#anka-findbar,
#anka-tab-search-bar {
    background-color: #0f172a;
    border-bottom: 1px solid #334155;
    color: #e2e8f0;
    padding: 4px 10px;
}
#anka-findbar label,
#anka-tab-search-bar label {
    color: #cbd5e1;
}
#anka-findbar button,
#anka-tab-search-bar button {
    background-color: #1e293b;
    color: #e2e8f0;
    border: 1px solid #334155;
    border-radius: 6px;
}
#anka-find-entry,
#anka-tab-search-entry {
    background-color: #1e293b;
    color: #f8fafc;
    caret-color: #38bdf8;
    border: 1px solid #334155;
    border-radius: 6px;
    padding: 4px 8px;
}
#anka-find-entry:focus,
#anka-tab-search-entry:focus {
    border-color: #38bdf8;
}
#anka-find-entry selection {
    background-color: #0369a1;
    color: #f8fafc;
}
#anka-suggest-bar {
    background-color: #1e293b;
    border-bottom: 1px solid #334155;
    padding: 4px 10px;
}
#anka-suggest-bar button.anka-suggest-btn {
    background-image: none;
    background-color: #0f172a;
    color: #e2e8f0;
    border: 1px solid #334155;
    border-radius: 999px;
    padding: 3px 10px;
    margin-right: 4px;
    font-size: 12px;
    box-shadow: none;
}
#anka-suggest-bar button.anka-suggest-btn:hover {
    background-color: #1e3a8a;
    border-color: #38bdf8;
    color: #ffffff;
}
#anka-dl-toast {
    background-color: #064e3b;
    border-bottom: 1px solid #059669;
    color: #d1fae5;
    font-size: 12px;
    font-weight: 600;
    padding: 4px 12px;
}
#anka-dl-toast button.anka-toast-btn {
    background-image: none;
    background-color: #065f46;
    color: #d1fae5;
    border: 1px solid #10b981;
    border-radius: 6px;
    padding: 2px 8px;
    margin-left: 6px;
    font-size: 11px;
    box-shadow: none;
}
#anka-toolbar button.anka-zoom-active {
    background-image: none;
    background-color: #1e3a8a;
    color: #bae6fd;
    border: 1px solid #38bdf8;
    border-radius: 999px;
    padding: 4px 10px;
    font-weight: 700;
}
#anka-bookmarks-bar {
    background-color: #111827;
    border-bottom: 1px solid #334155;
    padding: 3px 10px;
}
#anka-bookmarks-bar button.anka-bm-btn {
    background-image: none;
    background-color: transparent;
    color: #cbd5e1;
    border: 1px solid transparent;
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
    box-shadow: none;
}
#anka-bookmarks-bar button.anka-bm-btn:hover {
    background-color: #1e293b;
    color: #ffffff;
}
#anka-statusbar {
    background-color: #0f172a;
    border-top: 1px solid #334155;
    color: #94a3b8;
    font-size: 12px;
    padding: 3px 10px;
}
#anka-load-pill {
    border-radius: 999px;
    padding: 1px 8px;
    font-size: 11px;
    font-weight: bold;
}
.anka-load-ok {
    background-color: #14532d;
    color: #bbf7d0;
}
.anka-load-busy {
    background-color: #1e3a8a;
    color: #bfdbfe;
}
.anka-load-cache {
    background-color: #78350f;
    color: #fde68a;
}
.anka-load-err {
    background-color: #7f1d1d;
    color: #fecaca;
}
"#;

/// Yerel "Farklı Kaydet" / "Dosya Aç" iletişim kutusu (`GtkFileChooserDialog`) opsiyonel API'si:
struct FileDialogApi {
    gtk_file_chooser_dialog_new:
        unsafe extern "C" fn(*const c_char, *mut GtkWindow, c_int, *const c_char, ...) -> *mut GtkWidget,
    gtk_dialog_run: unsafe extern "C" fn(*mut c_void) -> c_int,
    gtk_file_chooser_set_current_name: unsafe extern "C" fn(*mut c_void, *const c_char),
    gtk_file_chooser_get_filename: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
    gtk_widget_destroy: unsafe extern "C" fn(*mut GtkWidget),
    g_free: unsafe extern "C" fn(*mut c_void),
}

unsafe fn load_file_dialog_api(gtk: *mut c_void) -> Option<FileDialogApi> {
    let glib = unsafe { open_lib(&[c"libglib-2.0.so.0", c"libglib-2.0.so"]) };
    if glib.is_null() {
        return None;
    }
    unsafe {
        Some(FileDialogApi {
            gtk_file_chooser_dialog_new: load_sym(gtk, c"gtk_file_chooser_dialog_new")?,
            gtk_dialog_run: load_sym(gtk, c"gtk_dialog_run")?,
            gtk_file_chooser_set_current_name: load_sym(
                gtk,
                c"gtk_file_chooser_set_current_name",
            )?,
            gtk_file_chooser_get_filename: load_sym(gtk, c"gtk_file_chooser_get_filename")?,
            gtk_widget_destroy: load_sym(gtk, c"gtk_widget_destroy")?,
            g_free: load_sym(glib, c"g_free")?,
        })
    }
}

/// Sistem panosu (`GtkClipboard`) ve adres çubuğu seçim yardımcıları (`v0.4.6`):
struct ClipboardApi {
    gtk_clipboard_get: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    gtk_clipboard_set_text: unsafe extern "C" fn(*mut c_void, *const c_char, c_int),
    gtk_clipboard_wait_for_text: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
    gtk_editable_select_region: unsafe extern "C" fn(*mut GtkEntry, c_int, c_int),
    gdk_atom_intern: unsafe extern "C" fn(*const c_char, c_int) -> *mut c_void,
    g_free: unsafe extern "C" fn(*mut c_void),
}

unsafe fn load_clipboard_api(gtk: *mut c_void, gdk: *mut c_void) -> Option<ClipboardApi> {
    let glib = unsafe { open_lib(&[c"libglib-2.0.so.0", c"libglib-2.0.so"]) };
    if glib.is_null() {
        return None;
    }
    unsafe {
        Some(ClipboardApi {
            gtk_clipboard_get: load_sym(gtk, c"gtk_clipboard_get")?,
            gtk_clipboard_set_text: load_sym(gtk, c"gtk_clipboard_set_text")?,
            gtk_clipboard_wait_for_text: load_sym(gtk, c"gtk_clipboard_wait_for_text")?,
            gtk_editable_select_region: load_sym(gtk, c"gtk_editable_select_region")?,
            gdk_atom_intern: load_sym(gdk, c"gdk_atom_intern")?,
            g_free: load_sym(glib, c"g_free")?,
        })
    }
}

fn gtk_copy_to_clipboard(api: &GtkCairoApi, text: &str) {
    let Some(clip) = &api.clipboard else {
        return;
    };
    let c_txt = to_cstr(text);
    unsafe {
        let atom = (clip.gdk_atom_intern)(c"CLIPBOARD".as_ptr(), 0);
        let cb = (clip.gtk_clipboard_get)(atom);
        if !cb.is_null() {
            (clip.gtk_clipboard_set_text)(cb, c_txt.as_ptr(), c_txt.as_bytes().len() as c_int);
        }
    }
}

fn gtk_read_from_clipboard(api: &GtkCairoApi) -> Option<String> {
    let clip = api.clipboard.as_ref()?;
    unsafe {
        let atom = (clip.gdk_atom_intern)(c"CLIPBOARD".as_ptr(), 0);
        let cb = (clip.gtk_clipboard_get)(atom);
        if cb.is_null() {
            return None;
        }
        let raw = (clip.gtk_clipboard_wait_for_text)(cb);
        if raw.is_null() {
            return None;
        }
        let s = CStr::from_ptr(raw).to_string_lossy().into_owned();
        (clip.g_free)(raw as *mut c_void);
        Some(s)
    }
}

unsafe impl Send for GtkCairoApi {}
unsafe impl Sync for GtkCairoApi {}

static GTK_API: OnceLock<Option<GtkCairoApi>> = OnceLock::new();

unsafe fn open_lib(candidates: &[&CStr]) -> *mut c_void {
    for name in candidates {
        let h = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
        if !h.is_null() {
            return h;
        }
    }
    null_mut()
}

unsafe fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
    let ptr = unsafe { dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { std::mem::transmute_copy(&ptr) })
    }
}

unsafe fn load_pango_api(gobj: *mut c_void) -> Option<PangoApi> {
    let pango = unsafe { open_lib(&[c"libpango-1.0.so.0", c"libpango-1.0.so"]) };
    let pangocairo = unsafe { open_lib(&[c"libpangocairo-1.0.so.0", c"libpangocairo-1.0.so"]) };
    if pango.is_null() || pangocairo.is_null() {
        return None;
    }

    unsafe {
        Some(PangoApi {
            pango_cairo_create_layout: load_sym(pangocairo, c"pango_cairo_create_layout")?,
            pango_cairo_show_layout: load_sym(pangocairo, c"pango_cairo_show_layout")?,
            pango_font_description_from_string: load_sym(
                pango,
                c"pango_font_description_from_string",
            )?,
            pango_font_description_set_absolute_size: load_sym(
                pango,
                c"pango_font_description_set_absolute_size",
            )?,
            pango_font_description_free: load_sym(pango, c"pango_font_description_free")?,
            pango_layout_set_text: load_sym(pango, c"pango_layout_set_text")?,
            pango_layout_set_font_description: load_sym(
                pango,
                c"pango_layout_set_font_description",
            )?,
            pango_layout_get_pixel_size: load_sym(pango, c"pango_layout_get_pixel_size")?,
            g_object_unref: load_sym(gobj, c"g_object_unref")?,
        })
    }
}

fn gtk_api() -> Option<&'static GtkCairoApi> {
    GTK_API
        .get_or_init(|| unsafe {
            let gtk = open_lib(&[c"libgtk-3.so.0", c"libgtk-3.so"]);
            let gdk = open_lib(&[c"libgdk-3.so.0", c"libgdk-3.so"]);
            let gobj = open_lib(&[c"libgobject-2.0.so.0", c"libgobject-2.0.so"]);
            let cairo = open_lib(&[c"libcairo.so.2", c"libcairo.so"]);
            if gtk.is_null() || gdk.is_null() || gobj.is_null() || cairo.is_null() {
                return None;
            }

            Some(GtkCairoApi {
                gtk_init_check: load_sym(gtk, c"gtk_init_check")?,
                gtk_main: load_sym(gtk, c"gtk_main")?,
                gtk_main_quit: load_sym(gtk, c"gtk_main_quit")?,
                gtk_window_new: load_sym(gtk, c"gtk_window_new")?,
                gtk_window_set_title: load_sym(gtk, c"gtk_window_set_title")?,
                gtk_window_set_default_size: load_sym(gtk, c"gtk_window_set_default_size")?,
                gtk_box_new: load_sym(gtk, c"gtk_box_new")?,
                gtk_box_pack_start: load_sym(gtk, c"gtk_box_pack_start")?,
                gtk_container_add: load_sym(gtk, c"gtk_container_add")?,
                gtk_button_new_with_label: load_sym(gtk, c"gtk_button_new_with_label")?,
                gtk_button_set_label: load_sym(gtk, c"gtk_button_set_label")?,
                gtk_entry_new: load_sym(gtk, c"gtk_entry_new")?,
                gtk_entry_set_text: load_sym(gtk, c"gtk_entry_set_text")?,
                gtk_entry_get_text: load_sym(gtk, c"gtk_entry_get_text")?,
                gtk_label_new: load_sym(gtk, c"gtk_label_new")?,
                gtk_label_set_text: load_sym(gtk, c"gtk_label_set_text")?,
                gtk_widget_set_halign: load_sym(gtk, c"gtk_widget_set_halign")?,
                gtk_drawing_area_new: load_sym(gtk, c"gtk_drawing_area_new")?,
                gtk_widget_add_events: load_sym(gtk, c"gtk_widget_add_events")?,
                gtk_widget_queue_draw: load_sym(gtk, c"gtk_widget_queue_draw")?,
                gtk_widget_get_allocated_width: load_sym(gtk, c"gtk_widget_get_allocated_width")?,
                gtk_widget_get_allocated_height: load_sym(
                    gtk,
                    c"gtk_widget_get_allocated_height",
                )?,
                gtk_widget_show: load_sym(gtk, c"gtk_widget_show")?,
                gtk_widget_hide: load_sym(gtk, c"gtk_widget_hide")?,
                gtk_widget_show_all: load_sym(gtk, c"gtk_widget_show_all")?,
                gtk_widget_set_can_focus: load_sym(gtk, c"gtk_widget_set_can_focus")?,
                gtk_widget_grab_focus: load_sym(gtk, c"gtk_widget_grab_focus")?,
                gtk_menu_new: load_sym(gtk, c"gtk_menu_new")?,
                gtk_menu_item_new_with_label: load_sym(gtk, c"gtk_menu_item_new_with_label")?,
                gtk_menu_shell_append: load_sym(gtk, c"gtk_menu_shell_append")?,
                gtk_menu_popup_at_pointer: load_sym(gtk, c"gtk_menu_popup_at_pointer")?,

                gdk_event_get_coords: load_sym(gdk, c"gdk_event_get_coords")?,
                gdk_event_get_button: load_sym(gdk, c"gdk_event_get_button")?,
                gdk_event_get_scroll_direction: load_sym(gdk, c"gdk_event_get_scroll_direction")?,
                gdk_event_get_scroll_deltas: load_sym(gdk, c"gdk_event_get_scroll_deltas")?,
                gdk_event_get_keyval: load_sym(gdk, c"gdk_event_get_keyval")?,
                gdk_event_get_state: load_sym(gdk, c"gdk_event_get_state")?,
                gdk_keyval_to_unicode: load_sym(gdk, c"gdk_keyval_to_unicode")?,
                gdk_threads_add_timeout: load_sym(gdk, c"gdk_threads_add_timeout")?,

                g_signal_connect_data: load_sym(gobj, c"g_signal_connect_data")?,

                cairo_set_source_rgb: load_sym(cairo, c"cairo_set_source_rgb")?,
                cairo_set_source_rgba: load_sym(cairo, c"cairo_set_source_rgba")?,
                cairo_rectangle: load_sym(cairo, c"cairo_rectangle")?,
                cairo_new_sub_path: load_sym(cairo, c"cairo_new_sub_path")?,
                cairo_arc: load_sym(cairo, c"cairo_arc")?,
                cairo_close_path: load_sym(cairo, c"cairo_close_path")?,
                cairo_clip: load_sym(cairo, c"cairo_clip")?,
                cairo_fill: load_sym(cairo, c"cairo_fill")?,
                cairo_stroke: load_sym(cairo, c"cairo_stroke")?,
                cairo_set_line_width: load_sym(cairo, c"cairo_set_line_width")?,
                cairo_select_font_face: load_sym(cairo, c"cairo_select_font_face")?,
                cairo_set_font_size: load_sym(cairo, c"cairo_set_font_size")?,
                cairo_move_to: load_sym(cairo, c"cairo_move_to")?,
                cairo_show_text: load_sym(cairo, c"cairo_show_text")?,
                cairo_image_surface_create_for_data: load_sym(
                    cairo,
                    c"cairo_image_surface_create_for_data",
                )?,
                cairo_set_source_surface: load_sym(cairo, c"cairo_set_source_surface")?,
                cairo_surface_destroy: load_sym(cairo, c"cairo_surface_destroy")?,
                cairo_save: load_sym(cairo, c"cairo_save")?,
                cairo_restore: load_sym(cairo, c"cairo_restore")?,
                cairo_translate: load_sym(cairo, c"cairo_translate")?,
                cairo_rotate: load_sym(cairo, c"cairo_rotate")?,
                cairo_scale: load_sym(cairo, c"cairo_scale")?,
                cairo_paint: load_sym(cairo, c"cairo_paint")?,
                pango: load_pango_api(gobj),
                file_dialog: load_file_dialog_api(gtk),
                chrome_style: load_chrome_style_api(gtk, gdk),
                clipboard: load_clipboard_api(gtk, gdk),
                cursor: load_cursor_api(gtk, gdk, gobj),
            })
        })
        .as_ref()
}

/// Linux penceresinin arayüz bileşenlerini ve ortak `BrowserState` durumunu tutan yapı:
struct LinuxGuiApp {
    window: usize,
    tab_wraps: [usize; MAX_TAB_SLOTS],
    tab_buttons: [usize; MAX_TAB_SLOTS],
    tab_close_buttons: [usize; MAX_TAB_SLOTS],
    css_provider: usize,
    sec_badge_label: usize,
    site_info_bar: usize,
    site_info_label: usize,
    btn_info_site_shield: usize,
    btn_reload: usize,
    btn_bookmark_toggle: usize,
    btn_reader: usize,
    btn_shield: usize,
    btn_zoom_reset: usize,
    url_entry: usize,
    bookmarks_bar: usize,
    bookmark_bar_buttons: [usize; MAX_BOOKMARK_BAR_ITEMS],
    suggest_bar: usize,
    suggest_buttons: [usize; MAX_OMNIBOX_SUGGESTIONS],
    dl_toast: usize,
    dl_toast_label: usize,
    find_bar: usize,
    find_entry: usize,
    find_info_label: usize,
    tab_search_open: bool,
    tab_search_query: String,
    tab_search_selected: usize,
    tab_search_bar: usize,
    tab_search_entry: usize,
    tab_search_info_label: usize,
    canvas: usize,
    status_label: usize,
    load_pill_label: usize,
    state: BrowserState,
}

static LINUX_APP: Mutex<Option<LinuxGuiApp>> = Mutex::new(None);
static CONTEXT_MENU_TARGET: Mutex<(Option<String>, Option<String>, Option<String>)> =
    Mutex::new((None, None, None));
static ACTIVE_SELECT_ORD: Mutex<Option<usize>> = Mutex::new(None);
static RIGHT_CLICKED_TAB: Mutex<Option<usize>> = Mutex::new(None);
static TAB_DRAG_PRESS: Mutex<Option<(usize, f64)>> = Mutex::new(None);
static OMNIBOX_SUGGEST_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SUPPRESS_URL_SUGGESTIONS: AtomicBool = AtomicBool::new(false);
static ACTIVE_DARK_THEME: AtomicBool = AtomicBool::new(false);
static CANVAS_LMB_DOWN: AtomicBool = AtomicBool::new(false);
static LAST_SYNCED_URL_KEY: Mutex<(usize, String)> = Mutex::new((usize::MAX, String::new()));

fn to_cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_else(|_| CString::new("").unwrap())
}

unsafe fn connect_signal_with_data(
    api: &GtkCairoApi,
    instance: *mut GtkWidget,
    signal_name: &str,
    callback: GCallback,
    user_data: usize,
) {
    let c_sig = to_cstr(signal_name);
    unsafe {
        (api.g_signal_connect_data)(
            instance,
            c_sig.as_ptr(),
            callback,
            user_data as *mut c_void,
            null(),
            0,
        );
    }
}

unsafe fn connect_signal(
    api: &GtkCairoApi,
    instance: *mut GtkWidget,
    signal_name: &str,
    callback: GCallback,
) {
    unsafe {
        connect_signal_with_data(api, instance, signal_name, callback, 0);
    }
}

fn set_widget_class(api: &GtkCairoApi, w: *mut GtkWidget, cls: &str, add: bool) {
    let Some(st) = &api.chrome_style else {
        return;
    };
    let c_cls = to_cstr(cls);
    unsafe {
        let ctx = (st.gtk_widget_get_style_context)(w);
        if !ctx.is_null() {
            if add {
                (st.gtk_style_context_add_class)(ctx, c_cls.as_ptr());
            } else {
                (st.gtk_style_context_remove_class)(ctx, c_cls.as_ptr());
            }
        }
    }
}

fn tag_chrome_widget(api: &GtkCairoApi, w: *mut GtkWidget, name: Option<&str>, cls: Option<&str>, tip: Option<&str>) {
    let Some(st) = &api.chrome_style else {
        return;
    };
    unsafe {
        if let Some(n) = name {
            (st.gtk_widget_set_name)(w, to_cstr(n).as_ptr());
        }
        if let Some(c) = cls {
            let ctx = (st.gtk_widget_get_style_context)(w);
            if !ctx.is_null() {
                (st.gtk_style_context_add_class)(ctx, to_cstr(c).as_ptr());
            }
        }
        if let Some(t) = tip {
            (st.gtk_widget_set_tooltip_text)(w, to_cstr(t).as_ptr());
        }
    }
}

fn yukleme_rozetini_yenile(api: &GtkCairoApi, app: &LinuxGuiApp) {
    let (load_txt, load_kind) = app.state.page_load_badge();
    let load_c = to_cstr(&load_txt);
    let load_w = app.load_pill_label as *mut GtkWidget;
    unsafe {
        (api.gtk_label_set_text)(load_w as *mut GtkLabel, load_c.as_ptr());
    }
    set_widget_class(api, load_w, "anka-load-ok", load_kind == "ok");
    set_widget_class(api, load_w, "anka-load-busy", load_kind == "busy");
    set_widget_class(api, load_w, "anka-load-cache", load_kind == "cache");
    set_widget_class(api, load_w, "anka-load-err", load_kind == "err");
}

fn arayuzu_guncelle(api: &GtkCairoApi, app: &LinuxGuiApp) {
    let title_c = to_cstr(&app.state.window_title());
    let url_c = to_cstr(app.state.display_url());
    let status_c = to_cstr(&app.state.status_message());
    let reload_c = to_cstr(app.state.reload_button_label());
    let bookmarked = app.state.is_current_bookmarked();
    let bm_label = if bookmarked { "★" } else { "☆" };
    let bm_c = to_cstr(bm_label);
    let shield_c = to_cstr(&app.state.shield_button_label());
    let zoom_c = to_cstr(&format!("%{}", app.state.zoom_percent()));
    let find_info_c = to_cstr(&app.state.find_status_text());
    let (sec_text, sec_kind) = app.state.security_badge();
    let sec_c = to_cstr(sec_text);
    let want_dark = app.state.is_dark_theme();
    if app.css_provider != 0
        && ACTIVE_DARK_THEME.swap(want_dark, Ordering::SeqCst) != want_dark
        && let Some(st) = &api.chrome_style
    {
        let css = if want_dark {
            ANKA_CHROME_CSS_DARK
        } else {
            ANKA_CHROME_CSS_LIGHT
        };
        let css_c = to_cstr(css);
        unsafe {
            (st.gtk_css_provider_load_from_data)(
                app.css_provider as *mut c_void,
                css_c.as_ptr(),
                css.len() as isize,
                null_mut(),
            );
        }
    }

    unsafe {
        (api.gtk_window_set_title)(app.window as *mut GtkWindow, title_c.as_ptr());
        (api.gtk_button_set_label)(app.btn_reload as *mut GtkButton, reload_c.as_ptr());
        (api.gtk_button_set_label)(app.sec_badge_label as *mut GtkButton, sec_c.as_ptr());
        let sec_w = app.sec_badge_label as *mut GtkWidget;
        set_widget_class(api, sec_w, "anka-sec-safe", sec_kind == "safe");
        set_widget_class(api, sec_w, "anka-sec-local", sec_kind == "local");
        set_widget_class(api, sec_w, "anka-sec-warn", sec_kind == "insecure");
        yukleme_rozetini_yenile(api, app);
        if app.state.is_site_info_open() {
            let info_c = to_cstr(&app.state.site_info_summary());
            (api.gtk_label_set_text)(app.site_info_label as *mut GtkLabel, info_c.as_ptr());
            let site_sh_c = to_cstr(&app.state.site_shield_button_label());
            (api.gtk_button_set_label)(
                app.btn_info_site_shield as *mut GtkButton,
                site_sh_c.as_ptr(),
            );
            (api.gtk_widget_show_all)(app.site_info_bar as *mut GtkWidget);
        } else {
            (api.gtk_widget_hide)(app.site_info_bar as *mut GtkWidget);
        }
        let cur_url_key = (app.state.active_tab, app.state.display_url().to_string());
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
        if url_changed {
            SUPPRESS_URL_SUGGESTIONS.store(true, Ordering::SeqCst);
            (api.gtk_entry_set_text)(app.url_entry as *mut GtkEntry, url_c.as_ptr());
            SUPPRESS_URL_SUGGESTIONS.store(false, Ordering::SeqCst);
            (api.gtk_widget_hide)(app.suggest_bar as *mut GtkWidget);
        }
        if let Some(dl_msg) = app.state.download_notice() {
            let dl_c = to_cstr(dl_msg);
            (api.gtk_label_set_text)(app.dl_toast_label as *mut GtkLabel, dl_c.as_ptr());
            (api.gtk_widget_show_all)(app.dl_toast as *mut GtkWidget);
        } else {
            (api.gtk_widget_hide)(app.dl_toast as *mut GtkWidget);
        }
        (api.gtk_label_set_text)(app.status_label as *mut GtkLabel, status_c.as_ptr());
        (api.gtk_button_set_label)(app.btn_bookmark_toggle as *mut GtkButton, bm_c.as_ptr());
        set_widget_class(
            api,
            app.btn_bookmark_toggle as *mut GtkWidget,
            "anka-bookmark-saved",
            bookmarked,
        );
        set_widget_class(
            api,
            app.btn_reader as *mut GtkWidget,
            "anka-reader-on",
            app.state.is_reader_mode(),
        );
        let eff_shield = app.state.is_current_site_shield_enabled();
        (api.gtk_button_set_label)(app.btn_shield as *mut GtkButton, shield_c.as_ptr());
        set_widget_class(
            api,
            app.btn_shield as *mut GtkWidget,
            "anka-shield-on",
            eff_shield,
        );
        set_widget_class(
            api,
            app.btn_shield as *mut GtkWidget,
            "anka-shield-off",
            !eff_shield,
        );
        (api.gtk_button_set_label)(app.btn_zoom_reset as *mut GtkButton, zoom_c.as_ptr());
        set_widget_class(
            api,
            app.btn_zoom_reset as *mut GtkWidget,
            "anka-zoom-active",
            app.state.zoom_percent() != 100,
        );
        let bm_bar_w = app.bookmarks_bar as *mut GtkWidget;
        let bm_items = app.state.bookmarks_bar_items(MAX_BOOKMARK_BAR_ITEMS);
        if app.state.is_bookmarks_bar_open() && !bm_items.is_empty() {
            for (idx, &btn_ptr) in app.bookmark_bar_buttons.iter().enumerate() {
                let w = btn_ptr as *mut GtkWidget;
                if let Some((title, _url)) = bm_items.get(idx) {
                    let short: String = if title.chars().count() > 22 {
                        let s: String = title.chars().take(20).collect();
                        format!("★ {s}…")
                    } else {
                        format!("★ {title}")
                    };
                    let lbl_c = to_cstr(&short);
                    (api.gtk_button_set_label)(w as *mut GtkButton, lbl_c.as_ptr());
                    (api.gtk_widget_show)(w);
                } else {
                    (api.gtk_widget_hide)(w);
                }
            }
            (api.gtk_widget_show)(bm_bar_w);
        } else {
            (api.gtk_widget_hide)(bm_bar_w);
        }
        (api.gtk_label_set_text)(
            app.find_info_label as *mut GtkLabel,
            find_info_c.as_ptr(),
        );

        let find_bar = app.find_bar as *mut GtkWidget;
        if app.state.is_find_open() {
            let entry = app.find_entry as *mut GtkEntry;
            let raw_cur = (api.gtk_entry_get_text)(entry);
            let cur_text = if raw_cur.is_null() {
                String::new()
            } else {
                CStr::from_ptr(raw_cur).to_string_lossy().into_owned()
            };
            if cur_text != app.state.find_query() {
                let q_c = to_cstr(app.state.find_query());
                (api.gtk_entry_set_text)(entry, q_c.as_ptr());
            }
            (api.gtk_widget_show_all)(find_bar);
        } else {
            (api.gtk_widget_hide)(find_bar);
        }

        let tab_search_bar = app.tab_search_bar as *mut GtkWidget;
        if app.tab_search_open {
            let entry = app.tab_search_entry as *mut GtkEntry;
            let raw_cur = (api.gtk_entry_get_text)(entry);
            let cur_text = if raw_cur.is_null() {
                String::new()
            } else {
                CStr::from_ptr(raw_cur).to_string_lossy().into_owned()
            };
            if cur_text != app.tab_search_query {
                let q_c = to_cstr(&app.tab_search_query);
                (api.gtk_entry_set_text)(entry, q_c.as_ptr());
            }
            let ts_info_c = to_cstr(&format_tab_search_status(app));
            (api.gtk_label_set_text)(
                app.tab_search_info_label as *mut GtkLabel,
                ts_info_c.as_ptr(),
            );
            (api.gtk_widget_show_all)(tab_search_bar);
        } else {
            (api.gtk_widget_hide)(tab_search_bar);
        }

        let show_close_x = app.state.tabs.len() > 1;
        for (idx, (&wrap_ptr, (&btn_ptr, &close_ptr))) in app
            .tab_wraps
            .iter()
            .zip(app.tab_buttons.iter().zip(app.tab_close_buttons.iter()))
            .enumerate()
        {
            let wrap = wrap_ptr as *mut GtkWidget;
            let btn = btn_ptr as *mut GtkWidget;
            let close_btn = close_ptr as *mut GtkWidget;
            if idx < app.state.tabs.len() {
                let is_active = idx == app.state.active_tab;
                let is_pinned = app.state.is_tab_pinned(idx);
                let lbl_c = to_cstr(&app.state.tab_label(idx));
                (api.gtk_button_set_label)(btn as *mut GtkButton, lbl_c.as_ptr());
                set_widget_class(api, wrap, "anka-tab-wrap-active", is_active);
                set_widget_class(api, wrap, "anka-tab-pinned", is_pinned);
                set_widget_class(api, btn, "anka-tab-active", is_active);
                (api.gtk_widget_show)(wrap);
                (api.gtk_widget_show)(btn);
                if show_close_x && !is_pinned {
                    (api.gtk_widget_show)(close_btn);
                } else {
                    (api.gtk_widget_hide)(close_btn);
                }
            } else {
                set_widget_class(api, wrap, "anka-tab-wrap-active", false);
                set_widget_class(api, wrap, "anka-tab-pinned", false);
                set_widget_class(api, btn, "anka-tab-active", false);
                (api.gtk_widget_hide)(wrap);
            }
        }

        (api.gtk_widget_queue_draw)(app.canvas as *mut GtkWidget);
    }
}

fn istegi_yukle(hedef: &str, post_body: Option<&str>, gecmise_ekle: bool) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let alloc_w = unsafe { (api.gtk_widget_get_allocated_width)(app.canvas as *mut GtkWidget) };
        if alloc_w > 300 {
            app.state.viewport_width = alloc_w as u32;
        }
        let _ = app.state.start_navigate_async(hedef, post_body, gecmise_ekle);
        arayuzu_guncelle(api, app);
    }
}

fn adres_yukle(hedef: &str, gecmise_ekle: bool) {
    istegi_yukle(hedef, None, gecmise_ekle);
}

fn omnibox_yukle(girdi: &str) {
    let hedef = LINUX_APP
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref()
                .map(|app| app.state.resolve_omnibox_address(girdi))
        })
        .unwrap_or_default();
    if !hedef.is_empty() {
        adres_yukle(&hedef, true);
    }
}

fn sayfa_eylemi_uygula(action: ClickAction) {
    match action {
        ClickAction::Navigate(yeni_url) => istegi_yukle(&yeni_url, None, true),
        ClickAction::SubmitPost { url, body } => istegi_yukle(&url, Some(&body), true),
        ClickAction::Redraw | ClickAction::None => {}
    }
}

// ============================================================================
// GTK OLAY GERİ ÇAĞIRIMLARI (EVENT CALLBACKS)
// ============================================================================

unsafe extern "C" fn on_window_destroy(_widget: *mut GtkWidget, _data: *mut c_void) {
    if let Some(api) = gtk_api() {
        unsafe {
            (api.gtk_main_quit)();
        }
    }
}

unsafe extern "C" fn on_tab_clicked(_widget: *mut GtkWidget, data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let tab_index = data as usize;
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.switch_tab(tab_index)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_new_tab_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.tabs.len() < MAX_TAB_SLOTS
    {
        app.state.new_tab_home();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_new_incognito_tab_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.tabs.len() < MAX_TAB_SLOTS
    {
        app.state.new_incognito_tab_home();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_ctx_duplicate(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let idx = RIGHT_CLICKED_TAB.lock().ok().and_then(|g| *g).unwrap_or(0);
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.duplicate_tab_at(idx)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_ctx_move_left(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let idx = RIGHT_CLICKED_TAB.lock().ok().and_then(|g| *g).unwrap_or(0);
    if idx > 0
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.move_tab(idx, idx - 1)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_ctx_move_right(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let idx = RIGHT_CLICKED_TAB.lock().ok().and_then(|g| *g).unwrap_or(0);
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && idx + 1 < app.state.tabs.len()
        && app.state.move_tab(idx, idx + 1)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_ctx_close_others(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let idx = RIGHT_CLICKED_TAB.lock().ok().and_then(|g| *g).unwrap_or(0);
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.close_other_tabs(idx)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_ctx_close(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let idx = RIGHT_CLICKED_TAB.lock().ok().and_then(|g| *g).unwrap_or(0);
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.close_tab_at(idx)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_ctx_toggle_pin(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let idx = RIGHT_CLICKED_TAB.lock().ok().and_then(|g| *g).unwrap_or(0);
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.toggle_pin_tab(idx)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_button_press(
    _widget: *mut GtkWidget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut button: u32 = 1;
    let _ = unsafe { (api.gdk_event_get_button)(event, &mut button) };
    let tab_index = data as usize;
    if button == 1 {
        let mut px = 0.0;
        let mut py = 0.0;
        if unsafe { (api.gdk_event_get_coords)(event, &mut px, &mut py) } != 0
            && let Ok(mut g) = TAB_DRAG_PRESS.lock()
        {
            *g = Some((tab_index, px));
        }
        return 0;
    }
    if button == 2 {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && !app.state.is_tab_pinned(tab_index)
            && app.state.close_tab_at(tab_index)
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }
    if button == 3 {
        if let Ok(mut g) = RIGHT_CLICKED_TAB.lock() {
            *g = Some(tab_index);
        }
        let (tab_count, is_pinned) = LINUX_APP
            .lock()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .map(|a| (a.state.tabs.len(), a.state.is_tab_pinned(tab_index)))
            })
            .unwrap_or((1, false));
        unsafe {
            let menu = (api.gtk_menu_new)();
            let pin_lbl = if is_pinned {
                "Sabitlemeyi Kaldir"
            } else {
                "Sekmeyi Sabitle"
            };
            let item_pin = (api.gtk_menu_item_new_with_label)(to_cstr(pin_lbl).as_ptr());
            (api.gtk_menu_shell_append)(menu, item_pin);
            connect_signal(api, item_pin, "activate", on_tab_ctx_toggle_pin as GCallback);
            let item_dup = (api.gtk_menu_item_new_with_label)(to_cstr("Sekmeyi Cogalt").as_ptr());
            (api.gtk_menu_shell_append)(menu, item_dup);
            connect_signal(api, item_dup, "activate", on_tab_ctx_duplicate as GCallback);
            if tab_index > 0 {
                let item_left =
                    (api.gtk_menu_item_new_with_label)(to_cstr("Sekmeyi Sola Tasi").as_ptr());
                (api.gtk_menu_shell_append)(menu, item_left);
                connect_signal(
                    api,
                    item_left,
                    "activate",
                    on_tab_ctx_move_left as GCallback,
                );
            }
            if tab_index + 1 < tab_count {
                let item_right =
                    (api.gtk_menu_item_new_with_label)(to_cstr("Sekmeyi Saga Tasi").as_ptr());
                (api.gtk_menu_shell_append)(menu, item_right);
                connect_signal(
                    api,
                    item_right,
                    "activate",
                    on_tab_ctx_move_right as GCallback,
                );
            }
            let item_others =
                (api.gtk_menu_item_new_with_label)(to_cstr("Diger Sekmeleri Kapat").as_ptr());
            (api.gtk_menu_shell_append)(menu, item_others);
            connect_signal(
                api,
                item_others,
                "activate",
                on_tab_ctx_close_others as GCallback,
            );
            if !is_pinned && tab_count > 1 {
                let item_close =
                    (api.gtk_menu_item_new_with_label)(to_cstr("Sekmeyi Kapat").as_ptr());
                (api.gtk_menu_shell_append)(menu, item_close);
                connect_signal(api, item_close, "activate", on_tab_ctx_close as GCallback);
            }
            (api.gtk_widget_show_all)(menu);
            (api.gtk_menu_popup_at_pointer)(menu, event);
        }
        return 1;
    }
    0
}

unsafe extern "C" fn on_tab_button_release(
    _widget: *mut GtkWidget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut button: u32 = 1;
    let _ = unsafe { (api.gdk_event_get_button)(event, &mut button) };
    if button != 1 {
        return 0;
    }
    let press = TAB_DRAG_PRESS.lock().ok().and_then(|mut g| g.take());
    let tab_index = data as usize;
    let Some((press_idx, press_x)) = press else {
        return 0;
    };
    if press_idx != tab_index {
        return 0;
    }
    let mut rel_x = 0.0;
    let mut rel_y = 0.0;
    if unsafe { (api.gdk_event_get_coords)(event, &mut rel_x, &mut rel_y) } == 0 {
        return 0;
    }
    let dx = rel_x - press_x;
    if dx.abs() < 60.0 {
        return 0;
    }
    let slot_delta = (dx / 140.0).round() as isize;
    let step = if slot_delta == 0 {
        if dx > 0.0 { 1 } else { -1 }
    } else {
        slot_delta
    };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && !app.state.tabs.is_empty()
    {
        let max_idx = (app.state.tabs.len() - 1) as isize;
        let to_idx = (tab_index as isize + step).clamp(0, max_idx) as usize;
        if app.state.move_tab(tab_index, to_idx) {
            arayuzu_guncelle(api, app);
            return 1;
        }
    }
    0
}

unsafe extern "C" fn on_sec_badge_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.toggle_site_info();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_site_info_settings_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    adres_yukle("http://anka.local/ayarlar", true);
}

unsafe extern "C" fn on_site_info_shield_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.toggle_site_shield();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_site_info_close_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.close_site_info();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_url_entry_changed(widget: *mut GtkWidget, _data: *mut c_void) {
    if SUPPRESS_URL_SUGGESTIONS.load(Ordering::SeqCst) {
        return;
    }
    let Some(api) = gtk_api() else { return };
    let query = unsafe {
        let raw = (api.gtk_entry_get_text)(widget as *mut GtkEntry);
        if raw.is_null() {
            String::new()
        } else {
            CStr::from_ptr(raw).to_string_lossy().into_owned()
        }
    };
    if let Ok(guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_ref()
    {
        let matches = app.state.omnibox_suggestions(&query, MAX_OMNIBOX_SUGGESTIONS);
        if let Ok(mut urls) = OMNIBOX_SUGGEST_URLS.lock() {
            urls.clear();
            for (u, _, _) in &matches {
                urls.push(u.clone());
            }
        }
        unsafe {
            let bar = app.suggest_bar as *mut GtkWidget;
            if matches.is_empty() {
                (api.gtk_widget_hide)(bar);
            } else {
                for (idx, &btn_ptr) in app.suggest_buttons.iter().enumerate() {
                    let btn = btn_ptr as *mut GtkWidget;
                    if let Some((url, title, kind)) = matches.get(idx) {
                        let short_title: String = title.chars().take(18).collect();
                        let label = format!("[{kind}] {short_title} — {url}");
                        (api.gtk_button_set_label)(btn as *mut GtkButton, to_cstr(&label).as_ptr());
                        (api.gtk_widget_show)(btn);
                    } else {
                        (api.gtk_widget_hide)(btn);
                    }
                }
                (api.gtk_widget_show)(bar);
            }
        }
    }
}

unsafe extern "C" fn on_url_entry_key_press(
    widget: *mut GtkWidget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut keyval: u32 = 0;
    if unsafe { (api.gdk_event_get_keyval)(event, &mut keyval) } != 0 {
        if matches!(keyval, GDK_KEY_RETURN | GDK_KEY_KP_ENTER) {
            unsafe {
                on_navigate_triggered(widget, data);
            }
            return 1;
        }
        if keyval == GDK_KEY_ESCAPE
            && let Ok(guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_ref()
        {
            unsafe {
                (api.gtk_widget_hide)(app.suggest_bar as *mut GtkWidget);
            }
            return 1;
        }
    }
    0
}

unsafe extern "C" fn on_url_entry_focus_in(
    _widget: *mut GtkWidget,
    _event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.blur_input()
    {
        unsafe {
            (api.gtk_widget_queue_draw)(app.canvas as *mut GtkWidget);
        }
    }
    0
}

unsafe extern "C" fn on_suggest_clicked(_widget: *mut GtkWidget, data: *mut c_void) {
    let idx = data as usize;
    let url_opt = OMNIBOX_SUGGEST_URLS
        .lock()
        .ok()
        .and_then(|u| u.get(idx).cloned());
    if let Some(url) = url_opt {
        adres_yukle(&url, true);
    }
}

unsafe extern "C" fn on_dl_toast_open(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.dismiss_download_notice();
        let _ = app
            .state
            .start_navigate_async("http://anka.local/indirilenler", None, true);
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_dl_toast_dismiss(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.dismiss_download_notice();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_close_specific_tab_clicked(_widget: *mut GtkWidget, data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let tab_index = data as usize;
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.close_tab_at(tab_index)
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_bookmark_toggle_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.toggle_bookmark();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_bookmarks_page_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    adres_yukle("http://anka.local/yer-imleri", true);
}

unsafe extern "C" fn on_shield_toggle_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.toggle_shield();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_navigate_triggered(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let girilen_adres = if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.blur_input();
        unsafe {
            (api.gtk_widget_hide)(app.suggest_bar as *mut GtkWidget);
            (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
            let ptr = (api.gtk_entry_get_text)(app.url_entry as *mut GtkEntry);
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    } else {
        String::new()
    };

    if !girilen_adres.trim().is_empty() {
        omnibox_yukle(&girilen_adres);
    }
}

unsafe extern "C" fn on_back_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.go_back_async()
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_forward_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.go_forward_async()
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_reload_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.reload_or_stop_async()
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_home_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let home = LINUX_APP
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|a| a.state.home_url().to_string()))
        .unwrap_or_else(|| "http://anka.local/hosgeldiniz".to_string());
    adres_yukle(&home, true);
}

unsafe extern "C" fn on_reader_toggle_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.toggle_reader_mode_async()
    {
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_tab_search_menu_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.tab_search_open = true;
        app.tab_search_query.clear();
        app.tab_search_selected = 0;
        arayuzu_guncelle(api, app);
        unsafe {
            (api.gtk_widget_grab_focus)(app.tab_search_entry as *mut GtkWidget);
        }
    }
}

unsafe extern "C" fn on_bookmarks_bar_toggle_clicked(
    _widget: *mut GtkWidget,
    _data: *mut c_void,
) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.toggle_bookmarks_bar();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_bookmark_bar_item_clicked(_widget: *mut GtkWidget, data: *mut c_void) {
    let idx = data as usize;
    let url_opt = LINUX_APP.lock().ok().and_then(|g| {
        g.as_ref().and_then(|app| {
            app.state
                .bookmarks_bar_items(MAX_BOOKMARK_BAR_ITEMS)
                .get(idx)
                .map(|(_, u)| (*u).to_string())
        })
    });
    if let Some(url) = url_opt {
        adres_yukle(&url, true);
    }
}

unsafe extern "C" fn on_chrome_menu_clicked(widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    unsafe {
        let menu = (api.gtk_menu_new)();
        append_context_item(
            api,
            menu,
            "Yeni Gizli Sekme (Ctrl+Shift+N)",
            on_new_incognito_tab_clicked as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Okuma Modu (F9)",
            on_reader_toggle_clicked as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Yer Imleri Cubugu (Ctrl+Shift+B)",
            on_bookmarks_bar_toggle_clicked as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Sekmelerde Ara (Ctrl+Shift+A)",
            on_tab_search_menu_clicked as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Yer Imlerim",
            on_bookmarks_page_clicked as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Yer Imi HTML Ice Aktar...",
            on_ctx_import_bookmarks as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Gecmis (Ctrl+H)",
            on_ctx_open_route as GCallback,
            2,
        );
        append_context_item(
            api,
            menu,
            "Indirilenler (Ctrl+J)",
            on_ctx_open_route as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Ayarlar",
            on_ctx_open_route as GCallback,
            3,
        );
        append_context_item(
            api,
            menu,
            "Yerel Dosya Ac... (Ctrl+O)",
            on_ctx_open_file as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Sayfayi Farkli Kaydet... (Ctrl+S)",
            on_ctx_save_page as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Sayfa Kaynagini Gor (Ctrl+U)",
            on_ctx_view_source as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Gelistirici Araclari (DevTools)",
            on_ctx_open_route as GCallback,
            1,
        );
        (api.gtk_widget_show_all)(menu);
        if let Some(st) = &api.chrome_style {
            // GDK_GRAVITY_SOUTH_WEST = 7, GDK_GRAVITY_NORTH_WEST = 1
            (st.gtk_menu_popup_at_widget)(menu, widget, 7, 1, null());
        } else {
            (api.gtk_menu_popup_at_pointer)(menu, null());
        }
    }
}

unsafe extern "C" fn on_ctx_open_new_tab(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let target = CONTEXT_MENU_TARGET.lock().ok().and_then(|g| g.0.clone());
    if let Some(url) = target
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        if app.state.tabs.len() < MAX_TAB_SLOTS {
            app.state.new_tab_async(&url);
        } else {
            let _ = app.state.start_navigate_async(&url, None, true);
        }
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_ctx_open_image_new_tab(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let target = CONTEXT_MENU_TARGET.lock().ok().and_then(|g| g.1.clone());
    if let Some(raw_url) = target
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let resolved = app.state.resolve_target_url(&raw_url).unwrap_or(raw_url);
        if app.state.tabs.len() < MAX_TAB_SLOTS {
            app.state.new_tab_async(&resolved);
        } else {
            let _ = app.state.start_navigate_async(&resolved, None, true);
        }
        arayuzu_guncelle(api, app);
    }
}

enum DialogOutcome {
    Selected(PathBuf),
    Cancelled,
    Unavailable,
}

fn suggested_download_name(raw_url: &str, fallback: &str) -> String {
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

fn prompt_file_dialog(
    api: &GtkCairoApi,
    save_mode: bool,
    title: &str,
    suggested_name: Option<&str>,
) -> DialogOutcome {
    let Some(fd) = &api.file_dialog else {
        return DialogOutcome::Unavailable;
    };
    let parent = LINUX_APP
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|a| a.window as *mut GtkWindow))
        .unwrap_or(null_mut());
    let c_title = to_cstr(title);
    let c_cancel = to_cstr("Iptal");
    let c_accept = to_cstr(if save_mode { "Kaydet" } else { "Ac" });
    let action = if save_mode {
        GTK_FILE_CHOOSER_ACTION_SAVE
    } else {
        GTK_FILE_CHOOSER_ACTION_OPEN
    };

    unsafe {
        let dialog = (fd.gtk_file_chooser_dialog_new)(
            c_title.as_ptr(),
            parent,
            action,
            c_cancel.as_ptr(),
            GTK_RESPONSE_CANCEL,
            c_accept.as_ptr(),
            GTK_RESPONSE_ACCEPT,
            null::<c_void>(),
        );
        if dialog.is_null() {
            return DialogOutcome::Unavailable;
        }
        if save_mode && let Some(name) = suggested_name {
            let c_name = to_cstr(name);
            (fd.gtk_file_chooser_set_current_name)(dialog, c_name.as_ptr());
        }
        let resp = (fd.gtk_dialog_run)(dialog);
        let out = if resp == GTK_RESPONSE_ACCEPT {
            let raw_path = (fd.gtk_file_chooser_get_filename)(dialog);
            if raw_path.is_null() {
                DialogOutcome::Cancelled
            } else {
                let pb = PathBuf::from(CStr::from_ptr(raw_path).to_string_lossy().as_ref());
                (fd.g_free)(raw_path as *mut c_void);
                DialogOutcome::Selected(pb)
            }
        } else {
            DialogOutcome::Cancelled
        };
        (fd.gtk_widget_destroy)(dialog);
        out
    }
}

fn gui_download_url_with_dialog(api: &GtkCairoApi, url: &str) {
    let suggested = suggested_download_name(url, "indirilen-dosya.bin");
    let dest = match prompt_file_dialog(api, true, "Dosyayi Farkli Kaydet", Some(&suggested)) {
        DialogOutcome::Selected(p) => Some(p),
        DialogOutcome::Cancelled => return,
        DialogOutcome::Unavailable => None,
    };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let _ = app.state.start_download_async(url, dest);
        arayuzu_guncelle(api, app);
    }
}

fn gui_save_page_with_dialog(api: &GtkCairoApi) {
    let cur = LINUX_APP
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|a| a.state.current_url().to_string()))
        .unwrap_or_default();
    if cur.is_empty() {
        return;
    }
    let suggested = suggested_download_name(&cur, "anka-sayfa.html");
    let dest = match prompt_file_dialog(
        api,
        true,
        "Sayfayi HTML Olarak Kaydet",
        Some(&suggested),
    ) {
        DialogOutcome::Selected(p) => Some(p),
        DialogOutcome::Cancelled => return,
        DialogOutcome::Unavailable => None,
    };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let _ = app.state.save_current_page_async(dest);
        arayuzu_guncelle(api, app);
    }
}

fn gui_open_file_with_dialog(api: &GtkCairoApi) {
    if let DialogOutcome::Selected(path) =
        prompt_file_dialog(api, false, "Yerel HTML veya Gorsel Dosyasi Ac", None)
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.open_local_file_path(&path);
        arayuzu_guncelle(api, app);
    }
}

fn gui_import_bookmarks_with_dialog(api: &GtkCairoApi) {
    if let DialogOutcome::Selected(path) = prompt_file_dialog(
        api,
        false,
        "Netscape Yer Imi HTML Dosyasi Sec (bookmarks.html)",
        None,
    ) && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && let Ok(added) = app.state.import_bookmarks_html_file(&path)
    {
        let _ = app.state.start_navigate_async(
            &format!("http://anka.local/yer-imleri?eklenen={added}"),
            None,
            true,
        );
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_ctx_import_bookmarks(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    gui_import_bookmarks_with_dialog(api);
}

unsafe extern "C" fn on_ctx_download_target(_widget: *mut GtkWidget, data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let use_img = (data as usize) == 1;
    let target = CONTEXT_MENU_TARGET
        .lock()
        .ok()
        .and_then(|g| if use_img { g.1.clone() } else { g.0.clone() });
    if let Some(url) = target {
        gui_download_url_with_dialog(api, &url);
    }
}

unsafe extern "C" fn on_ctx_copy_target(_widget: *mut GtkWidget, data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let val = CONTEXT_MENU_TARGET.lock().ok().and_then(|g| match data as usize {
        1 => g.1.clone(),
        2 => g.2.clone(),
        _ => g.0.clone(),
    });
    if let Some(txt) = val
        && !txt.is_empty()
    {
        gtk_copy_to_clipboard(api, &txt);
    }
}

unsafe extern "C" fn on_ctx_save_page(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    gui_save_page_with_dialog(api);
}

unsafe extern "C" fn on_ctx_open_file(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    gui_open_file_with_dialog(api);
}

unsafe extern "C" fn on_ctx_open_route(_widget: *mut GtkWidget, data: *mut c_void) {
    let route = match data as usize {
        1 => "http://anka.local/gelistirici",
        2 => "http://anka.local/gecmis",
        3 => "http://anka.local/ayarlar",
        _ => "http://anka.local/indirilenler",
    };
    adres_yukle(route, true);
}

unsafe extern "C" fn on_ctx_view_source(_widget: *mut GtkWidget, _data: *mut c_void) {
    let cur = LINUX_APP
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|a| a.state.current_url().to_string()))
        .unwrap_or_default();
    if !cur.is_empty() && !cur.starts_with("view-source:") {
        adres_yukle(&format!("view-source:{cur}"), true);
    }
}

unsafe fn append_context_item(
    api: &GtkCairoApi,
    menu: *mut GtkWidget,
    label: &str,
    cb: GCallback,
    user_data: usize,
) {
    let c_label = to_cstr(label);
    unsafe {
        let item = (api.gtk_menu_item_new_with_label)(c_label.as_ptr());
        connect_signal_with_data(api, item, "activate", cb, user_data);
        (api.gtk_menu_shell_append)(menu, item);
    }
}

unsafe fn show_canvas_context_menu(
    api: &GtkCairoApi,
    event: *const GdkEvent,
    href: Option<String>,
    img: Option<String>,
    text: Option<String>,
) {
    let has_href = href.is_some();
    let has_img = img.is_some();
    let has_text = text.as_ref().is_some_and(|t| !t.trim().is_empty());
    if let Ok(mut slot) = CONTEXT_MENU_TARGET.lock() {
        *slot = (href, img, text);
    }
    unsafe {
        let menu = (api.gtk_menu_new)();
        if has_href {
            append_context_item(
                api,
                menu,
                "Baglantiyi Yeni Sekmede Ac",
                on_ctx_open_new_tab as GCallback,
                0,
            );
            append_context_item(
                api,
                menu,
                "Baglantiyi Indir",
                on_ctx_download_target as GCallback,
                0,
            );
            append_context_item(
                api,
                menu,
                "Baglanti Adresini Kopyala",
                on_ctx_copy_target as GCallback,
                0,
            );
        }
        if has_img {
            append_context_item(
                api,
                menu,
                "Resmi Yeni Sekmede Ac",
                on_ctx_open_image_new_tab as GCallback,
                0,
            );
            append_context_item(
                api,
                menu,
                "Resmi Indir",
                on_ctx_download_target as GCallback,
                1,
            );
            append_context_item(
                api,
                menu,
                "Resim Adresini Kopyala",
                on_ctx_copy_target as GCallback,
                1,
            );
        }
        if has_text {
            append_context_item(
                api,
                menu,
                "Metni Kopyala",
                on_ctx_copy_target as GCallback,
                2,
            );
        }
        append_context_item(
            api,
            menu,
            "Okuma Modu (F9)",
            on_reader_toggle_clicked as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Sayfayi HTML Olarak Kaydet (Ctrl+S)",
            on_ctx_save_page as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Yerel Dosya Ac... (Ctrl+O)",
            on_ctx_open_file as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Indirilenler (Ctrl+J)",
            on_ctx_open_route as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Sayfa Kaynagini Gor (Ctrl+U)",
            on_ctx_view_source as GCallback,
            0,
        );
        append_context_item(
            api,
            menu,
            "Gelistirici Araclari (DevTools)",
            on_ctx_open_route as GCallback,
            1,
        );
        (api.gtk_widget_show_all)(menu);
        (api.gtk_menu_popup_at_pointer)(menu, event);
    }
}

unsafe extern "C" fn on_select_option_chosen(_widget: *mut GtkWidget, data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let opt_idx = data as usize;
    let ord_opt = ACTIVE_SELECT_ORD.lock().ok().and_then(|mut s| s.take());
    if let Some(ord) = ord_opt
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.choose_select_option(ord, opt_idx);
        arayuzu_guncelle(api, app);
    }
}

unsafe fn show_select_popup_menu(
    api: &GtkCairoApi,
    event: *const GdkEvent,
    ord: usize,
    opts: &[(String, bool)],
) {
    if let Ok(mut slot) = ACTIVE_SELECT_ORD.lock() {
        *slot = Some(ord);
    }
    unsafe {
        let menu = (api.gtk_menu_new)();
        for (i, (label, active)) in opts.iter().enumerate() {
            let text = if *active {
                format!("✓ {label}")
            } else {
                format!("   {label}")
            };
            append_context_item(api, menu, &text, on_select_option_chosen as GCallback, i);
        }
        (api.gtk_widget_show_all)(menu);
        (api.gtk_menu_popup_at_pointer)(menu, event);
    }
}

unsafe extern "C" fn on_async_timer_tick(_data: *mut c_void) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.tick_async(100)
    {
        arayuzu_guncelle(api, app);
    }
    1
}

fn pango_font_desc_string(
    tag: &str,
    font_family: Option<&str>,
    font_weight: u16,
    is_bold_flag: bool,
    is_italic_flag: bool,
) -> String {
    let is_bold = is_bold_flag
        || font_weight >= 600
        || matches!(tag, "h1" | "h2" | "h3" | "strong" | "b");
    let eff_weight = if font_weight >= 100 {
        font_weight
    } else if is_bold {
        700
    } else {
        400
    };
    let is_italic = is_italic_flag || matches!(tag, "em" | "i");
    let is_code = tag == "code" || tag == "pre";
    let base_fam = if is_code {
        "Monospace"
    } else {
        font_family.unwrap_or("Sans")
    };
    let mut pango_desc = base_fam.to_string();
    match eff_weight {
        100..=349 => pango_desc.push_str(" Light"),
        450..=549 => pango_desc.push_str(" Medium"),
        550..=649 => pango_desc.push_str(" Semi-Bold"),
        650..=749 => pango_desc.push_str(" Bold"),
        750..=849 => pango_desc.push_str(" Ultra-Bold"),
        850..=900 => pango_desc.push_str(" Heavy"),
        _ => {}
    }
    if is_italic {
        pango_desc.push_str(" Italic");
    }
    pango_desc
}

unsafe fn measure_pango_prefix_px(
    api: &GtkCairoApi,
    cr: *mut CairoT,
    pango_desc: &str,
    font_size: u32,
    prefix: &str,
) -> c_double {
    if prefix.is_empty() {
        return 0.0;
    }
    if let Some(pango) = &api.pango {
        let font_desc_c = to_cstr(pango_desc);
        let layout = unsafe { (pango.pango_cairo_create_layout)(cr) };
        let desc = unsafe { (pango.pango_font_description_from_string)(font_desc_c.as_ptr()) };
        let mut tw: c_int = 0;
        let mut th: c_int = 0;
        if !layout.is_null() {
            if !desc.is_null() {
                unsafe {
                    (pango.pango_font_description_set_absolute_size)(
                        desc,
                        (font_size as c_double) * 1024.0,
                    );
                    (pango.pango_layout_set_font_description)(layout, desc);
                }
            }
            let c_txt = to_cstr(prefix);
            unsafe {
                (pango.pango_layout_set_text)(layout, c_txt.as_ptr(), -1);
                (pango.pango_layout_get_pixel_size)(layout, &mut tw, &mut th);
            }
        }
        if !desc.is_null() {
            unsafe { (pango.pango_font_description_free)(desc) };
        }
        if !layout.is_null() {
            unsafe { (pango.g_object_unref)(layout.cast()) };
        }
        if tw > 0 {
            return tw as c_double;
        }
    }
    (prefix.chars().count() as c_double) * (font_size as c_double * 0.56)
}

unsafe extern "C" fn on_canvas_motion_notify(
    widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut x: c_double = 0.0;
    let mut y: c_double = 0.0;
    if unsafe { (api.gdk_event_get_coords)(event, &mut x, &mut y) } == 0 {
        return 0;
    }
    if CANVAS_LMB_DOWN.load(Ordering::SeqCst) {
        let dragged = LINUX_APP.lock().ok().and_then(|mut g| {
            g.as_mut().map(|app| {
                if app.state.is_dragging_scrollbar() {
                    app.state.drag_scrollbar_to(y as i32)
                } else {
                    app.state.drag_input_mouse_to(x as i32)
                }
            })
        });
        if dragged == Some(true) {
            unsafe {
                (api.gtk_widget_queue_draw)(widget);
            }
            return 1;
        }
    }
    let (cursor_kind, update_res) = LINUX_APP
        .lock()
        .ok()
        .and_then(|mut g| {
            g.as_mut().map(|app| {
                let kind = app.state.cursor_kind_at(x as i32, y as i32);
                let status = app
                    .state
                    .update_hover(x as i32, y as i32)
                    .then(|| app.state.status_message());
                (kind, status)
            })
        })
        .unwrap_or((CursorKind::Default, None));
    unsafe {
        update_canvas_cursor(api, widget, cursor_kind);
    }
    if let Some(status_text) = update_res {
        let status_c = to_cstr(&status_text);
        if let Ok(guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_ref()
        {
            unsafe {
                (api.gtk_label_set_text)(app.status_label as *mut GtkLabel, status_c.as_ptr());
            }
        }
        unsafe {
            (api.gtk_widget_queue_draw)(widget);
        }
    }
    0
}

unsafe extern "C" fn on_canvas_button_press(
    widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut x: c_double = 0.0;
    let mut y: c_double = 0.0;
    let ok = unsafe { (api.gdk_event_get_coords)(event, &mut x, &mut y) };
    if ok == 0 {
        return 0;
    }

    let mut button: u32 = 1;
    let _ = unsafe { (api.gdk_event_get_button)(event, &mut button) };
    let mut mod_state: u32 = 0;
    let _ = unsafe { (api.gdk_event_get_state)(event, &mut mod_state) };
    let ctrl = (mod_state & GDK_CONTROL_MASK) != 0;

    if button == 3 {
        let target = LINUX_APP.lock().ok().and_then(|g| {
            g.as_ref()
                .map(|app| app.state.inspect_rich_at(x as i32, y as i32))
        });
        if let Some((href, img, txt)) = target {
            unsafe {
                show_canvas_context_menu(api, event, href, img, txt);
            }
            return 1;
        }
        return 0;
    }

    unsafe {
        (api.gtk_widget_grab_focus)(widget);
    }

    if button == 2 || (button == 1 && ctrl) {
        let opened = if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            let res = if app.state.tabs.len() < MAX_TAB_SLOTS {
                app.state.open_link_in_new_tab_at(x as i32, y as i32)
            } else if let Some(url) = app.state.link_url_at(x as i32, y as i32) {
                let _ = app.state.start_navigate_async(&url, None, true);
                true
            } else {
                false
            };
            if res {
                arayuzu_guncelle(api, app);
            }
            res
        } else {
            false
        };
        if opened || button == 2 {
            return 1;
        }
    }

    if button == 1 {
        CANVAS_LMB_DOWN.store(true, Ordering::SeqCst);
        let cw = unsafe { (api.gtk_widget_get_allocated_width)(widget) }.max(120);
        let ch = unsafe { (api.gtk_widget_get_allocated_height)(widget) }.max(120);
        let started_scroll = LINUX_APP
            .lock()
            .ok()
            .and_then(|mut g| {
                g.as_mut().map(|app| {
                    app.state.try_start_scrollbar_drag(x as i32, y as i32)
                        || app.state.try_start_main_scrollbar_drag(x as i32, y as i32, cw, ch)
                })
            })
            .unwrap_or(false);
        if started_scroll {
            unsafe {
                (api.gtk_widget_queue_draw)(widget);
            }
            return 1;
        }
    }

    let select_popup = LINUX_APP.lock().ok().and_then(|g| {
        g.as_ref().and_then(|app| {
            app.state
                .select_menu_at(x as i32, y as i32)
                .filter(|(_, opts)| opts.len() > 1)
        })
    });
    if let Some((ord, opts)) = select_popup {
        unsafe {
            show_select_popup_menu(api, event, ord, &opts);
        }
        return 1;
    }

    let action = if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let act = app.state.click_at(x as i32, y as i32);
        if act == ClickAction::Redraw {
            arayuzu_guncelle(api, app);
        }
        act
    } else {
        ClickAction::None
    };

    sayfa_eylemi_uygula(action);

    0
}

unsafe extern "C" fn on_canvas_button_release(
    widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut button: u32 = 1;
    let _ = unsafe { (api.gdk_event_get_button)(event, &mut button) };
    if button == 1 {
        CANVAS_LMB_DOWN.store(false, Ordering::SeqCst);
        let changed = LINUX_APP
            .lock()
            .ok()
            .and_then(|mut g| {
                g.as_mut().map(|app| {
                    let s = app.state.end_scrollbar_drag();
                    let i = app.state.end_input_mouse_drag();
                    s || i
                })
            })
            .unwrap_or(false);
        if changed {
            unsafe {
                (api.gtk_widget_queue_draw)(widget);
            }
        }
        return 1;
    }
    0
}

/// Tuval üzerindeki klavye olaylarını (form girişi, `Tab`/`Shift+Tab` veya ok tuşlarıyla sayfa kaydırma) işler!
unsafe extern "C" fn on_canvas_key_press(
    widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut keyval: u32 = 0;
    if unsafe { (api.gdk_event_get_keyval)(event, &mut keyval) } == 0 {
        return 0;
    }
    let mut mod_state: u32 = 0;
    let _ = unsafe { (api.gdk_event_get_state)(event, &mut mod_state) };
    let ctrl = (mod_state & GDK_CONTROL_MASK) != 0;
    let shift = (mod_state & GDK_SHIFT_MASK) != 0;
    let alt = (mod_state & GDK_MOD1_MASK) != 0;
    if alt || keyval == GDK_KEY_F5 || keyval == GDK_KEY_F12 {
        // Pencere seviyesi kısayolların üst pencereye kabarcıklanmasına izin ver!
        return 0;
    }
    if ctrl {
        if matches!(keyval, 0x0076 | 0x0056) {
            let has_focus = LINUX_APP
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|a| a.state.focused_input().is_some()))
                .unwrap_or(false);
            if !has_focus {
                return 0;
            }
            if let Some(pasted) = gtk_read_from_clipboard(api)
                && let Ok(mut guard) = LINUX_APP.lock()
                && let Some(app) = guard.as_mut()
                && app.state.paste_into_focused_input(&pasted)
            {
                unsafe {
                    (api.gtk_widget_queue_draw)(widget);
                }
            }
            return 1;
        }
        if !shift && matches!(keyval, 0x0061 | 0x0041 | 0x0063 | 0x0043 | 0x0078 | 0x0058) {
            let mut copy_out: Option<String> = None;
            let mut redraw = false;
            let intercepted = if let Ok(mut guard) = LINUX_APP.lock()
                && let Some(app) = guard.as_mut()
                && app.state.focused_input().is_some()
            {
                if matches!(keyval, 0x0061 | 0x0041) {
                    redraw = app.state.select_all_input();
                } else if matches!(keyval, 0x0063 | 0x0043) {
                    copy_out = app.state.copy_focused_input();
                } else {
                    copy_out = app.state.cut_focused_input();
                    redraw = copy_out.is_some();
                }
                true
            } else {
                false
            };
            if redraw {
                unsafe {
                    (api.gtk_widget_queue_draw)(widget);
                }
            }
            if let Some(txt) = copy_out {
                gtk_copy_to_clipboard(api, &txt);
            }
            return if intercepted { 1 } else { 0 };
        }
        return 0;
    }

    let mut submit_action = ClickAction::None;
    let mut handled = false;
    let visible_h = unsafe { (api.gtk_widget_get_allocated_height)(widget) }.max(200);

    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let zoom_vh = ((visible_h * 100) / app.state.zoom_percent().max(50) as i32).max(200);
        if keyval == GDK_KEY_TAB || keyval == GDK_KEY_ISO_LEFT_TAB {
            let reverse = keyval == GDK_KEY_ISO_LEFT_TAB || shift;
            handled = app.state.focus_next_interactive(reverse);
            if handled {
                app.state.ensure_focused_visible(zoom_vh);
            }
        } else if keyval == GDK_KEY_ESCAPE
            && (app.state.focused_input().is_some() || app.state.focused_nav_cmd().is_some())
        {
            handled = app.state.blur_focus();
        } else if app.state.focused_input().is_some() {
            if keyval == GDK_KEY_BACKSPACE {
                handled = app.state.backspace_input();
            } else if keyval == GDK_KEY_DELETE {
                handled = app.state.delete_input_char();
            } else if keyval == GDK_KEY_LEFT {
                handled = if shift {
                    app.state.extend_input_selection_left()
                } else {
                    app.state.move_input_cursor_left()
                };
            } else if keyval == GDK_KEY_RIGHT {
                handled = if shift {
                    app.state.extend_input_selection_right()
                } else {
                    app.state.move_input_cursor_right()
                };
            } else if keyval == GDK_KEY_HOME {
                handled = if shift {
                    app.state.extend_input_selection_home()
                } else {
                    app.state.move_input_cursor_home()
                };
            } else if keyval == GDK_KEY_END {
                handled = if shift {
                    app.state.extend_input_selection_end()
                } else {
                    app.state.move_input_cursor_end()
                };
            } else if keyval == GDK_KEY_RETURN || keyval == GDK_KEY_KP_ENTER {
                if app.state.focused_is_multiline() {
                    handled = app.state.type_char('\n');
                } else {
                    submit_action = app.state.submit_focused_form();
                    handled = true;
                }
            } else {
                let uni = unsafe { (api.gdk_keyval_to_unicode)(keyval) };
                if let Some(ch) = char::from_u32(uni)
                    && !ch.is_control()
                {
                    handled = app.state.type_char(ch);
                }
            }
        } else if app.state.focused_nav_cmd().is_some()
            && matches!(keyval, GDK_KEY_RETURN | GDK_KEY_KP_ENTER | GDK_KEY_SPACE)
        {
            submit_action = app.state.activate_focused_interactive();
            if submit_action == ClickAction::Redraw {
                arayuzu_guncelle(api, app);
            }
            handled = submit_action != ClickAction::None;
        } else {
            handled = match keyval {
                GDK_KEY_UP => {
                    app.state.scroll_by_clamped(-48, zoom_vh);
                    true
                }
                GDK_KEY_DOWN => {
                    app.state.scroll_by_clamped(48, zoom_vh);
                    true
                }
                GDK_KEY_PAGE_UP => {
                    app.state.scroll_page(zoom_vh, true);
                    true
                }
                GDK_KEY_PAGE_DOWN => {
                    app.state.scroll_page(zoom_vh, false);
                    true
                }
                GDK_KEY_HOME => {
                    app.state.scroll_home();
                    true
                }
                GDK_KEY_END => {
                    app.state.scroll_end(zoom_vh);
                    true
                }
                _ => false,
            };
        }
        if handled {
            unsafe {
                (api.gtk_widget_queue_draw)(widget);
            }
        }
    }

    sayfa_eylemi_uygula(submit_action);

    if handled { 1 } else { 0 }
}

fn arama_durumu_yenile(api: &GtkCairoApi, app: &LinuxGuiApp) {
    let find_info_c = to_cstr(&app.state.find_status_text());
    let status_c = to_cstr(&app.state.status_message());
    unsafe {
        (api.gtk_label_set_text)(app.find_info_label as *mut GtkLabel, find_info_c.as_ptr());
        (api.gtk_label_set_text)(app.status_label as *mut GtkLabel, status_c.as_ptr());
        (api.gtk_widget_queue_draw)(app.canvas as *mut GtkWidget);
    }
}

fn truncate_tab_search_label(s: &str, max_chars: usize) -> String {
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

fn format_tab_search_status(app: &LinuxGuiApp) -> String {
    let hits = app.state.search_open_tabs(&app.tab_search_query);
    if hits.is_empty() {
        return "0 eslesme".to_string();
    }
    let sel = app.tab_search_selected % hits.len();
    let hit = &hits[sel];
    let title = truncate_tab_search_label(&hit.title, 26);
    let short_url = truncate_tab_search_label(&hit.url, 32);
    let mut flags = String::new();
    if hit.pinned {
        flags.push_str("[Sabit] ");
    }
    if hit.incognito {
        flags.push_str("[Gizli] ");
    }
    let badge = if hit.is_active { " (aktif)" } else { "" };
    format!(
        "[{}/{}] #{}: {}{}{} — {}",
        sel + 1,
        hits.len(),
        hit.index + 1,
        flags,
        title,
        badge,
        short_url
    )
}

unsafe fn tab_arama_durumu_yenile(api: &GtkCairoApi, app: &LinuxGuiApp) {
    let info_c = to_cstr(&format_tab_search_status(app));
    unsafe {
        (api.gtk_label_set_text)(app.tab_search_info_label as *mut GtkLabel, info_c.as_ptr());
    }
}

unsafe extern "C" fn on_tab_search_entry_changed(widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let query = unsafe {
        let raw = (api.gtk_entry_get_text)(widget as *mut GtkEntry);
        if raw.is_null() {
            String::new()
        } else {
            CStr::from_ptr(raw).to_string_lossy().into_owned()
        }
    };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.tab_search_query = query;
        app.tab_search_selected = 0;
        unsafe {
            tab_arama_durumu_yenile(api, app);
        }
    }
}

unsafe extern "C" fn activate_selected_tab_search(api: &GtkCairoApi) {
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let hits = app.state.search_open_tabs(&app.tab_search_query);
        if !hits.is_empty() {
            let sel = app.tab_search_selected % hits.len();
            let _ = app.state.switch_tab(hits[sel].index);
        }
        app.tab_search_open = false;
        app.tab_search_query.clear();
        app.tab_search_selected = 0;
        arayuzu_guncelle(api, app);
        unsafe {
            (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
        }
    }
}

unsafe extern "C" fn on_tab_search_entry_activate(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    unsafe {
        activate_selected_tab_search(api);
    }
}

unsafe extern "C" fn on_tab_search_entry_key_press(
    _widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut keyval: u32 = 0;
    if unsafe { (api.gdk_event_get_keyval)(event, &mut keyval) } == 0 {
        return 0;
    }
    if matches!(keyval, GDK_KEY_UP | GDK_KEY_DOWN) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            let count = app.state.search_open_tabs(&app.tab_search_query).len();
            if count > 0 {
                let cur = app.tab_search_selected % count;
                app.tab_search_selected = if keyval == GDK_KEY_UP {
                    (cur + count - 1) % count
                } else {
                    (cur + 1) % count
                };
            } else {
                app.tab_search_selected = 0;
            }
            unsafe {
                tab_arama_durumu_yenile(api, app);
            }
        }
        return 1;
    }
    if keyval == GDK_KEY_ESCAPE {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.tab_search_open = false;
            app.tab_search_query.clear();
            app.tab_search_selected = 0;
            arayuzu_guncelle(api, app);
            unsafe {
                (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
            }
        }
        return 1;
    }
    0
}

unsafe extern "C" fn on_tab_search_step_clicked(_widget: *mut GtkWidget, data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let prev = (data as usize) == 1;
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let count = app.state.search_open_tabs(&app.tab_search_query).len();
        if count > 0 {
            let cur = app.tab_search_selected % count;
            app.tab_search_selected = if prev {
                (cur + count - 1) % count
            } else {
                (cur + 1) % count
            };
        }
        unsafe {
            tab_arama_durumu_yenile(api, app);
        }
    }
}

unsafe extern "C" fn on_tab_search_go_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    unsafe {
        activate_selected_tab_search(api);
    }
}

unsafe extern "C" fn on_tab_search_close_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.tab_search_open = false;
        app.tab_search_query.clear();
        app.tab_search_selected = 0;
        arayuzu_guncelle(api, app);
        unsafe {
            (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
        }
    }
}

unsafe extern "C" fn on_find_entry_changed(widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    let query = unsafe {
        let raw = (api.gtk_entry_get_text)(widget as *mut GtkEntry);
        if raw.is_null() {
            String::new()
        } else {
            CStr::from_ptr(raw).to_string_lossy().into_owned()
        }
    };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.set_find_query(&query);
        arama_durumu_yenile(api, app);
    }
}

unsafe extern "C" fn on_find_entry_activate(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.find_next(false);
        arama_durumu_yenile(api, app);
    }
}

unsafe extern "C" fn on_find_entry_key_press(
    _widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut keyval: u32 = 0;
    if unsafe { (api.gdk_event_get_keyval)(event, &mut keyval) } == 0 {
        return 0;
    }
    let mut mod_state: u32 = 0;
    let _ = unsafe { (api.gdk_event_get_state)(event, &mut mod_state) };
    let shift = (mod_state & GDK_SHIFT_MASK) != 0;

    if shift && matches!(keyval, GDK_KEY_RETURN | GDK_KEY_KP_ENTER) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.find_next(true);
            arama_durumu_yenile(api, app);
        }
        return 1;
    }

    if keyval == GDK_KEY_ESCAPE {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.close_find();
            arayuzu_guncelle(api, app);
            unsafe {
                (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
            }
        }
        return 1;
    }

    0
}

unsafe extern "C" fn on_find_prev_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.find_next(true);
        arama_durumu_yenile(api, app);
    }
}

unsafe extern "C" fn on_find_next_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.find_next(false);
        arama_durumu_yenile(api, app);
    }
}

unsafe extern "C" fn on_find_close_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.close_find();
        arayuzu_guncelle(api, app);
        unsafe {
            (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
        }
    }
}

unsafe extern "C" fn on_zoom_out_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.zoom_out();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_zoom_reset_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.zoom_reset();
        arayuzu_guncelle(api, app);
    }
}

unsafe extern "C" fn on_zoom_in_clicked(_widget: *mut GtkWidget, _data: *mut c_void) {
    let Some(api) = gtk_api() else { return };
    if let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        app.state.zoom_in();
        arayuzu_guncelle(api, app);
    }
}

/// Pencere geneli tarayıcı kısayolları (`Ctrl+T`, `Ctrl+Shift+T`, `Ctrl+W`, `Ctrl+L`, `Ctrl+R`, `F5`, `Ctrl+U`, `Ctrl+F`, `Ctrl+`/`-`/`0`):
unsafe extern "C" fn on_window_key_press(
    _widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut keyval: u32 = 0;
    if unsafe { (api.gdk_event_get_keyval)(event, &mut keyval) } == 0 {
        return 0;
    }
    let mut mod_state: u32 = 0;
    let _ = unsafe { (api.gdk_event_get_state)(event, &mut mod_state) };
    let ctrl = (mod_state & GDK_CONTROL_MASK) != 0;
    let alt = (mod_state & GDK_MOD1_MASK) != 0;

    if alt && keyval == GDK_KEY_LEFT {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.go_back_async()
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if alt && keyval == GDK_KEY_RIGHT {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.go_forward_async()
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if keyval == GDK_KEY_F12 {
        adres_yukle("http://anka.local/gelistirici", true);
        return 1;
    }

    if ctrl && keyval == 0x002c {
        adres_yukle("http://anka.local/ayarlar", true);
        return 1;
    }

    if (ctrl && matches!(keyval, 0x0067 | 0x0047)) || keyval == GDK_KEY_F3 {
        let reverse = (mod_state & GDK_SHIFT_MASK) != 0;
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            if app.state.is_find_open() {
                app.state.find_next(reverse);
            } else {
                app.state.open_find();
                unsafe {
                    (api.gtk_widget_grab_focus)(app.find_entry as *mut GtkWidget);
                }
            }
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x0066 | 0x0046) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.open_find();
            arayuzu_guncelle(api, app);
            unsafe {
                (api.gtk_widget_grab_focus)(app.find_entry as *mut GtkWidget);
            }
        }
        return 1;
    }

    if keyval == GDK_KEY_ESCAPE
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
        && app.state.is_find_open()
    {
        app.state.close_find();
        arayuzu_guncelle(api, app);
        unsafe {
            (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x002b | 0x003d | GDK_KEY_KP_ADD) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.zoom_in();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x002d | 0x005f | GDK_KEY_KP_SUBTRACT) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.zoom_out();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x0030 | GDK_KEY_KP_0) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.zoom_reset();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if keyval == GDK_KEY_F9
        || (ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && matches!(keyval, 0x0072 | 0x0052))
    {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.toggle_reader_mode_async()
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && matches!(keyval, 0x0061 | 0x0041) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            if app.tab_search_open {
                app.tab_search_open = false;
                app.tab_search_query.clear();
                app.tab_search_selected = 0;
                arayuzu_guncelle(api, app);
                unsafe {
                    (api.gtk_widget_grab_focus)(app.canvas as *mut GtkWidget);
                }
            } else {
                app.tab_search_open = true;
                app.tab_search_query.clear();
                app.tab_search_selected = 0;
                arayuzu_guncelle(api, app);
                unsafe {
                    (api.gtk_widget_grab_focus)(app.tab_search_entry as *mut GtkWidget);
                }
            }
        }
        return 1;
    }

    if ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && matches!(keyval, 0x0062 | 0x0042) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.toggle_bookmarks_bar();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if keyval == GDK_KEY_F5 || (ctrl && matches!(keyval, 0x0072 | 0x0052)) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.reload_or_stop_async()
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && keyval == GDK_KEY_PAGE_UP {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.active_tab > 0
            && app.state.move_tab(app.state.active_tab, app.state.active_tab - 1)
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && keyval == GDK_KEY_PAGE_DOWN {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.active_tab + 1 < app.state.tabs.len()
            && app.state.move_tab(app.state.active_tab, app.state.active_tab + 1)
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && matches!(keyval, 0x006e | 0x004e) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.tabs.len() < MAX_TAB_SLOTS
        {
            app.state.new_incognito_tab_home();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && (mod_state & GDK_SHIFT_MASK) != 0 && matches!(keyval, 0x0074 | 0x0054) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.reopen_closed_tab()
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x0074 | 0x0054) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.tabs.len() < MAX_TAB_SLOTS
        {
            app.state.new_tab_home();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x0077 | 0x0057) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.close_active_tab();
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x006c | 0x004c) {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            app.state.blur_input();
            unsafe {
                (api.gtk_widget_grab_focus)(app.url_entry as *mut GtkWidget);
                if let Some(clip) = &api.clipboard {
                    (clip.gtk_editable_select_region)(app.url_entry as *mut GtkEntry, 0, -1);
                }
                (api.gtk_widget_queue_draw)(app.canvas as *mut GtkWidget);
            }
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x0068 | 0x0048) {
        adres_yukle("http://anka.local/gecmis", true);
        return 1;
    }

    if ctrl && matches!(keyval, 0x006a | 0x004a) {
        adres_yukle("http://anka.local/indirilenler", true);
        return 1;
    }

    if ctrl && (keyval == GDK_KEY_TAB || keyval == GDK_KEY_ISO_LEFT_TAB) {
        let reverse = keyval == GDK_KEY_ISO_LEFT_TAB || (mod_state & GDK_SHIFT_MASK) != 0;
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.cycle_tab(reverse)
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl
        && let Some(tab_num) = match keyval {
            0x0031 | 0xffb1 => Some(1),
            0x0032 | 0xffb2 => Some(2),
            0x0033 | 0xffb3 => Some(3),
            0x0034 | 0xffb4 => Some(4),
            0x0035 | 0xffb5 => Some(5),
            _ => None,
        }
    {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
            && app.state.switch_tab_number(tab_num)
        {
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if ctrl && matches!(keyval, 0x006f | 0x004f) {
        gui_open_file_with_dialog(api);
        return 1;
    }

    if ctrl && matches!(keyval, 0x0073 | 0x0053) {
        gui_save_page_with_dialog(api);
        return 1;
    }

    if ctrl && matches!(keyval, 0x0075 | 0x0055) {
        let cur = LINUX_APP
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|a| a.state.current_url().to_string()))
            .unwrap_or_default();
        if !cur.is_empty() && !cur.starts_with("view-source:") {
            adres_yukle(&format!("view-source:{cur}"), true);
        }
        return 1;
    }

    0
}

unsafe fn cairo_draw_box_path(
    api: &GtkCairoApi,
    cr: *mut CairoT,
    x: c_double,
    y: c_double,
    w: c_double,
    h: c_double,
    radius_px: u32,
) {
    let r = (radius_px as c_double).min(w / 2.0).min(h / 2.0);
    if r <= 0.5 {
        unsafe {
            (api.cairo_rectangle)(cr, x, y, w, h);
        }
        return;
    }
    let half_pi = std::f64::consts::FRAC_PI_2;
    let pi = std::f64::consts::PI;
    unsafe {
        (api.cairo_new_sub_path)(cr);
        (api.cairo_arc)(cr, x + w - r, y + r, r, -half_pi, 0.0);
        (api.cairo_arc)(cr, x + w - r, y + h - r, r, 0.0, half_pi);
        (api.cairo_arc)(cr, x + r, y + h - r, r, half_pi, pi);
        (api.cairo_arc)(cr, x + r, y + r, r, pi, 3.0 * half_pi);
        (api.cairo_close_path)(cr);
    }
}

unsafe extern "C" fn on_canvas_scroll(
    widget: *mut GtkWidget,
    event: *const GdkEvent,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    let mut dir: c_int = -1;
    let mut delta_x: c_double = 0.0;
    let mut delta_y: c_double = 0.0;
    let mut mod_state: u32 = 0;

    let scroll_step = unsafe {
        let _ = (api.gdk_event_get_state)(event, &mut mod_state);
        if (api.gdk_event_get_scroll_direction)(event, &mut dir) != 0 {
            match dir {
                GDK_SCROLL_UP => -40,
                GDK_SCROLL_DOWN => 40,
                _ => 0,
            }
        } else if (api.gdk_event_get_scroll_deltas)(event, &mut delta_x, &mut delta_y) != 0 {
            (delta_y * 36.0) as i32
        } else {
            0
        }
    };

    if (mod_state & GDK_CONTROL_MASK) != 0 && scroll_step != 0 {
        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            if scroll_step < 0 {
                app.state.zoom_in();
            } else {
                app.state.zoom_out();
            }
            arayuzu_guncelle(api, app);
        }
        return 1;
    }

    if scroll_step != 0
        && let Ok(mut guard) = LINUX_APP.lock()
        && let Some(app) = guard.as_mut()
    {
        let mut sx: c_double = 0.0;
        let mut sy: c_double = 0.0;
        let _ = unsafe { (api.gdk_event_get_coords)(event, &mut sx, &mut sy) };
        let alloc_h = unsafe { (api.gtk_widget_get_allocated_height)(widget) }.max(200);
        if app
            .state
            .scroll_wheel_at(sx as i32, sy as i32, scroll_step, alloc_h)
        {
            unsafe {
                (api.gtk_widget_queue_draw)(widget);
            }
        }
    }

    0
}

unsafe extern "C" fn on_canvas_draw(
    widget: *mut GtkWidget,
    cr: *mut CairoT,
    _data: *mut c_void,
) -> c_int {
    let Some(api) = gtk_api() else { return 0 };
    unsafe {
        let width = (api.gtk_widget_get_allocated_width)(widget) as c_double;
        let height = (api.gtk_widget_get_allocated_height)(widget) as c_double;

        let font_family = to_cstr("Sans");
        let mono_font_family = to_cstr("Monospace");
        let serif_font_family = to_cstr("Serif");

        if let Ok(mut guard) = LINUX_APP.lock()
            && let Some(app) = guard.as_mut()
        {
            if width > 240.0 {
                let _ = app.state.set_viewport_width(width as u32);
                app.state.viewport_height = (height as u32).max(200);
            }
            // 1. Sayfanın kendi <body> arka planını (yoksa beyazı) boya
            let page_bg = app.state.page_bg().unwrap_or(anka_paint::RgbColor {
                r: 255,
                g: 255,
                b: 255,
            });
            (api.cairo_set_source_rgb)(
                cr,
                page_bg.r as c_double / 255.0,
                page_bg.g as c_double / 255.0,
                page_bg.b as c_double / 255.0,
            );
            (api.cairo_rectangle)(cr, 0.0, 0.0, width, height);
            (api.cairo_fill)(cr);

            let zoom_scale = (app.state.zoom_percent() as c_double) / 100.0;
            let visible_w = width / zoom_scale.min(1.0);
            let visible_h = height / zoom_scale;
            let scroll_y = app.state.scroll_y();
            (api.cairo_save)(cr);
            (api.cairo_scale)(cr, zoom_scale, zoom_scale);
            for (cmd_idx, komut) in app.state.display_list().iter().enumerate() {
                let (ex, ey) = anka_paint::effective_draw_rect(
                    komut,
                    0,
                    scroll_y,
                    visible_w as i32,
                    visible_h as i32,
                );
                let draw_x = (ex as c_double) + 8.0;
                let draw_y = ey as c_double;
                let box_w = (komut.width as c_double).min((visible_w - 24.0).max(100.0));
                let box_h = komut.height as c_double;

                if draw_y + box_h < 0.0 || draw_y > visible_h {
                    continue;
                }

                let has_cmd_clip = komut.clip_rect.is_some();
                if let Some((cx0, cy0, cx1, cy1)) = komut.clip_rect {
                    let clip_top = if komut.is_fixed {
                        cy0 as c_double
                    } else {
                        (cy0 - scroll_y) as c_double
                    };
                    (api.cairo_save)(cr);
                    cairo_draw_box_path(
                        api,
                        cr,
                        (cx0 as c_double) + 4.0,
                        clip_top - 2.0,
                        ((cx1 - cx0).max(1)) as c_double,
                        ((cy1 - cy0).max(1)) as c_double + 2.0,
                        komut.clip_radius,
                    );
                    (api.cairo_clip)(cr);
                }

                let has_cmd_rotate = komut.rotate_mdeg != 0;
                if has_cmd_rotate {
                    let cx = (draw_x - 4.0) + box_w * 0.5;
                    let cy = (draw_y - 2.0) + box_h * 0.5;
                    let rad = (komut.rotate_mdeg as c_double / 1000.0).to_radians();
                    (api.cairo_save)(cr);
                    (api.cairo_translate)(cr, cx, cy);
                    (api.cairo_rotate)(cr, rad);
                    (api.cairo_translate)(cr, -cx, -cy);
                }

                // 1.5. Kutunun CSS `box-shadow` gölgesi varsa ofset, bulanıklık ve renge göre yumuşak halka çiz
                if komut.has_shadow {
                    let (sr, sg, sb) = komut.shadow_color.map_or((0.06, 0.09, 0.16), |c| {
                        (
                            f64::from(c.r) / 255.0,
                            f64::from(c.g) / 255.0,
                            f64::from(c.b) / 255.0,
                        )
                    });
                    let base_a = if komut.shadow_alpha > 0 {
                        f64::from(komut.shadow_alpha) / 255.0
                    } else {
                        0.16
                    };
                    if komut.shadow_blur > 0 || komut.shadow_dx != 0 || komut.shadow_dy != 0 {
                        let s_dx = f64::from(komut.shadow_dx);
                        let s_dy = f64::from(komut.shadow_dy);
                        if komut.shadow_blur > 0 {
                            let blur = f64::from(komut.shadow_blur);
                            let mut rings = (usize::from(komut.shadow_blur) / 3).clamp(2, 6);
                            if komut.shadow_layers >= 2 {
                                rings = rings.max(3);
                            }
                            for ring_i in 0..rings {
                                let t = (rings - 1 - ring_i) as f64 / (rings as f64 - 1.0);
                                let expand = blur * 0.5 * t;
                                let alpha =
                                    (base_a / rings as f64) * (1.4 - 0.9 * t).max(0.15);
                                (api.cairo_set_source_rgba)(cr, sr, sg, sb, alpha);
                                cairo_draw_box_path(
                                    api,
                                    cr,
                                    (draw_x - 4.0) + s_dx - expand,
                                    (draw_y - 2.0) + s_dy - expand,
                                    box_w + expand * 2.0,
                                    box_h + expand * 2.0,
                                    komut.border_radius + expand.round() as u32 / 2,
                                );
                                (api.cairo_fill)(cr);
                            }
                        } else {
                            (api.cairo_set_source_rgba)(cr, sr, sg, sb, base_a);
                            cairo_draw_box_path(
                                api,
                                cr,
                                (draw_x - 4.0) + s_dx,
                                (draw_y - 2.0) + s_dy,
                                box_w,
                                box_h,
                                komut.border_radius,
                            );
                            (api.cairo_fill)(cr);
                        }
                    } else {
                        if komut.shadow_layers >= 2 {
                            (api.cairo_set_source_rgba)(cr, sr, sg, sb, 0.045);
                            cairo_draw_box_path(
                                api,
                                cr,
                                draw_x - 4.0 + 6.0,
                                draw_y - 2.0 + 10.0,
                                box_w,
                                box_h,
                                komut.border_radius,
                            );
                            (api.cairo_fill)(cr);
                        }
                        (api.cairo_set_source_rgba)(cr, sr, sg, sb, 0.07);
                        cairo_draw_box_path(
                            api,
                            cr,
                            draw_x - 4.0 + 4.0,
                            draw_y - 2.0 + 6.0,
                            box_w,
                            box_h,
                            komut.border_radius,
                        );
                        (api.cairo_fill)(cr);

                        (api.cairo_set_source_rgba)(cr, sr, sg, sb, 0.14);
                        cairo_draw_box_path(
                            api,
                            cr,
                            draw_x - 4.0 + 2.0,
                            draw_y - 2.0 + 3.0,
                            box_w,
                            box_h,
                            komut.border_radius,
                        );
                        (api.cairo_fill)(cr);
                    }
                }

                let is_hovered = app.state.is_cmd_hovered(cmd_idx);
                let is_focused_input = komut.input_name.is_some()
                    && app.state.focused_input() == komut.input_name.as_deref();
                let is_focused_nav =
                    !is_focused_input && app.state.focused_nav_cmd() == Some(cmd_idx);
                let eff_bg = if is_focused_input && komut.focus_bg_color.is_some() {
                    komut.focus_bg_color
                } else if is_hovered {
                    komut.hover_bg_color.or(komut.bg_color)
                } else {
                    komut.bg_color
                };
                let use_gradient = !is_hovered || komut.hover_bg_color.is_none();

                // 2. Kutu arka plan rengi veya `linear-gradient(...)`
                if use_gradient && let Some((c1, c2, vertical)) = komut.bg_gradient {
                    (api.cairo_save)(cr);
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 4.0,
                        draw_y - 2.0,
                        box_w,
                        box_h,
                        komut.border_radius,
                    );
                    (api.cairo_clip)(cr);
                    let steps = 32usize;
                    for step in 0..steps {
                        let t = step as c_double / (steps.saturating_sub(1).max(1)) as c_double;
                        let mixed = crate::interpolate_gradient_stops(&komut.bg_gradient_stops, (c1, c2), t);
                        (api.cairo_set_source_rgb)(
                            cr,
                            mixed.r as c_double / 255.0,
                            mixed.g as c_double / 255.0,
                            mixed.b as c_double / 255.0,
                        );
                        if vertical {
                            let sy = (draw_y - 2.0) + (step as c_double * box_h) / steps as c_double;
                            let sh = (box_h / steps as c_double) + 1.0;
                            (api.cairo_rectangle)(cr, draw_x - 4.0, sy, box_w, sh);
                        } else {
                            let sx = (draw_x - 4.0) + (step as c_double * box_w) / steps as c_double;
                            let sw = (box_w / steps as c_double) + 1.0;
                            (api.cairo_rectangle)(cr, sx, draw_y - 2.0, sw, box_h);
                        }
                        (api.cairo_fill)(cr);
                    }
                    (api.cairo_restore)(cr);
                } else if let Some(bg) = &eff_bg {
                    (api.cairo_set_source_rgb)(
                        cr,
                        bg.r as c_double / 255.0,
                        bg.g as c_double / 255.0,
                        bg.b as c_double / 255.0,
                    );
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 4.0,
                        draw_y - 2.0,
                        box_w,
                        box_h,
                        komut.border_radius,
                    );
                    (api.cairo_fill)(cr);
                }

                // 2A. `<progress>` ilerleme çubuğu dolgu katmanı
                if let Some(pct) = komut.progress_pct
                    && komut.media_kind == 0
                {
                    let frac = (pct.min(100) as c_double) / 100.0;
                    let fill_w = (box_w * frac).max(if pct > 0 { 2.0 } else { 0.0 });
                    if fill_w > 0.0 {
                        (api.cairo_save)(cr);
                        cairo_draw_box_path(
                            api,
                            cr,
                            draw_x - 4.0,
                            draw_y - 2.0,
                            box_w,
                            box_h,
                            komut.border_radius,
                        );
                        (api.cairo_clip)(cr);
                        (api.cairo_set_source_rgb)(
                            cr,
                            komut.color.r as c_double / 255.0,
                            komut.color.g as c_double / 255.0,
                            komut.color.b as c_double / 255.0,
                        );
                        (api.cairo_rectangle)(cr, draw_x - 4.0, draw_y - 2.0, fill_w, box_h);
                        (api.cairo_fill)(cr);
                        (api.cairo_restore)(cr);
                    }
                }

                // 2B. Gerçek `<img>` piksel çizimi (`object-fit` + `border-radius` kırpması ile)
                let mut gorsel_cizildi = false;
                if let Some(img) = &komut.image
                    && img.width > 0
                    && img.height > 0
                {
                    let mut bgra = Vec::with_capacity(img.rgba.len());
                    let (px_chunks, _) = img.rgba.as_chunks::<4>();
                    for &[r_raw, g_raw, b_raw, a_raw] in px_chunks {
                        let a = a_raw as u16;
                        let r = ((r_raw as u16 * a) / 255) as u8;
                        let g = ((g_raw as u16 * a) / 255) as u8;
                        let b = ((b_raw as u16 * a) / 255) as u8;
                        bgra.push(b);
                        bgra.push(g);
                        bgra.push(r);
                        bgra.push(a_raw);
                    }
                    let stride = (img.width * 4) as c_int;
                    let surface = (api.cairo_image_surface_create_for_data)(
                        bgra.as_mut_ptr(),
                        CAIRO_FORMAT_ARGB32,
                        img.width as c_int,
                        img.height as c_int,
                        stride,
                    );
                    if !surface.is_null() {
                        (api.cairo_save)(cr);
                        cairo_draw_box_path(
                            api,
                            cr,
                            draw_x - 4.0,
                            draw_y - 2.0,
                            box_w,
                            box_h,
                            komut.border_radius,
                        );
                        (api.cairo_clip)(cr);
                        if komut.object_fit == 0 {
                            (api.cairo_translate)(cr, draw_x - 4.0, draw_y - 2.0);
                            (api.cairo_scale)(
                                cr,
                                box_w / (img.width as c_double),
                                box_h / (img.height as c_double),
                            );
                        } else {
                            let fit = anka_paint::compute_object_fit(
                                box_w.round().max(1.0) as u32,
                                box_h.round().max(1.0) as u32,
                                img.width,
                                img.height,
                                komut.object_fit,
                            );
                            if komut.object_fit == 2 {
                                let sx = box_w / fit.src_w.max(1.0);
                                let sy = box_h / fit.src_h.max(1.0);
                                (api.cairo_translate)(
                                    cr,
                                    (draw_x - 4.0) - fit.src_x * sx,
                                    (draw_y - 2.0) - fit.src_y * sy,
                                );
                                (api.cairo_scale)(cr, sx, sy);
                            } else {
                                (api.cairo_translate)(
                                    cr,
                                    (draw_x - 4.0) + fit.dst_x,
                                    (draw_y - 2.0) + fit.dst_y,
                                );
                                (api.cairo_scale)(
                                    cr,
                                    fit.dst_w / (img.width as c_double),
                                    fit.dst_h / (img.height as c_double),
                                );
                            }
                        }
                        (api.cairo_set_source_surface)(cr, surface, 0.0, 0.0);
                        (api.cairo_paint)(cr);
                        (api.cairo_restore)(cr);
                        (api.cairo_surface_destroy)(surface);
                        gorsel_cizildi = true;
                    }
                }

                // 3. Kutu çerçevesi (`border`) + Odaklı `<input>` veya klavye `Tab` odak halkası çiz!
                if !is_focused_input
                    && let Some(border) = &komut.border_color
                    && komut.border_sides != 0
                {
                    (api.cairo_set_source_rgb)(
                        cr,
                        border.r as c_double / 255.0,
                        border.g as c_double / 255.0,
                        border.b as c_double / 255.0,
                    );
                    if komut.border_sides == 15 {
                        (api.cairo_set_line_width)(cr, 1.0);
                        cairo_draw_box_path(
                            api,
                            cr,
                            draw_x - 4.0,
                            draw_y - 2.0,
                            box_w,
                            box_h,
                            komut.border_radius,
                        );
                        (api.cairo_stroke)(cr);
                    } else {
                        let bx = draw_x - 4.0;
                        let by = draw_y - 2.0;
                        let t_side = 1.5;
                        let left_w = if komut.border_sides == 8 { 3.0 } else { 1.5 };
                        if (komut.border_sides & 1) != 0 {
                            (api.cairo_rectangle)(cr, bx, by, box_w, t_side);
                            (api.cairo_fill)(cr);
                        }
                        if (komut.border_sides & 2) != 0 {
                            (api.cairo_rectangle)(cr, bx + box_w - t_side, by, t_side, box_h);
                            (api.cairo_fill)(cr);
                        }
                        if (komut.border_sides & 4) != 0 {
                            (api.cairo_rectangle)(cr, bx, by + box_h - t_side, box_w, t_side);
                            (api.cairo_fill)(cr);
                        }
                        if (komut.border_sides & 8) != 0 {
                            (api.cairo_rectangle)(cr, bx, by, left_w, box_h);
                            (api.cairo_fill)(cr);
                        }
                    }
                }
                if is_focused_input || is_focused_nav {
                    let ring = komut.focus_border_color.unwrap_or(anka_paint::RgbColor {
                        r: 37,
                        g: 99,
                        b: 235,
                    });
                    (api.cairo_set_source_rgba)(
                        cr,
                        ring.r as c_double / 255.0,
                        ring.g as c_double / 255.0,
                        ring.b as c_double / 255.0,
                        0.28,
                    );
                    (api.cairo_set_line_width)(cr, 5.0);
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 5.5,
                        draw_y - 3.5,
                        box_w + 3.0,
                        box_h + 3.0,
                        komut.border_radius.saturating_add(2),
                    );
                    (api.cairo_stroke)(cr);

                    (api.cairo_set_source_rgb)(
                        cr,
                        ring.r as c_double / 255.0,
                        ring.g as c_double / 255.0,
                        ring.b as c_double / 255.0,
                    );
                    (api.cairo_set_line_width)(cr, 2.0);
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 4.0,
                        draw_y - 2.0,
                        box_w,
                        box_h,
                        komut.border_radius,
                    );
                    (api.cairo_stroke)(cr);
                }

                // 3.4. `<audio>` / `<video>` kontrol alt çubuğu ve zaman çizgisi
                if komut.media_kind > 0 {
                    (api.cairo_save)(cr);
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 4.0,
                        draw_y - 2.0,
                        box_w,
                        box_h,
                        komut.border_radius,
                    );
                    (api.cairo_clip)(cr);
                    if komut.media_kind == 2 {
                        let strip_h = 28.0_f64.min(box_h);
                        let strip_y = draw_y - 2.0 + (box_h - strip_h);
                        (api.cairo_set_source_rgba)(cr, 15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.82);
                        (api.cairo_rectangle)(cr, draw_x - 4.0, strip_y, box_w, strip_h);
                        (api.cairo_fill)(cr);
                    }
                    let track_y = (draw_y - 2.0 + box_h - 5.0).max(draw_y);
                    (api.cairo_set_source_rgba)(cr, 148.0 / 255.0, 163.0 / 255.0, 184.0 / 255.0, 0.45);
                    (api.cairo_rectangle)(cr, draw_x, track_y, (box_w - 8.0).max(8.0), 4.0);
                    (api.cairo_fill)(cr);
                    if let Some(pct) = komut.progress_pct
                        && pct > 0
                    {
                        let fw = ((box_w - 8.0).max(8.0) * (pct.min(100) as c_double)) / 100.0;
                        (api.cairo_set_source_rgb)(cr, 56.0 / 255.0, 189.0 / 255.0, 248.0 / 255.0);
                        (api.cairo_rectangle)(cr, draw_x, track_y, fw.max(2.0), 4.0);
                        (api.cairo_fill)(cr);
                    }
                    (api.cairo_restore)(cr);
                }

                // 3.5. `Ctrl+F` sayfa içi arama eşleşmesi vurgusu (aktif turuncu, diğerleri sarı)
                if let Some(is_active_match) = app.state.find_match_kind(cmd_idx) {
                    if is_active_match {
                        (api.cairo_set_source_rgba)(cr, 251.0 / 255.0, 146.0 / 255.0, 60.0 / 255.0, 0.46);
                    } else {
                        (api.cairo_set_source_rgba)(cr, 254.0 / 255.0, 240.0 / 255.0, 138.0 / 255.0, 0.46);
                    }
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 4.0,
                        draw_y - 2.0,
                        box_w,
                        box_h,
                        komut.border_radius,
                    );
                    (api.cairo_fill)(cr);

                    if is_active_match {
                        (api.cairo_set_source_rgb)(cr, 234.0 / 255.0, 88.0 / 255.0, 12.0 / 255.0);
                    } else {
                        (api.cairo_set_source_rgb)(cr, 234.0 / 255.0, 179.0 / 255.0, 8.0 / 255.0);
                    }
                    (api.cairo_set_line_width)(cr, if is_active_match { 2.0 } else { 1.2 });
                    cairo_draw_box_path(
                        api,
                        cr,
                        draw_x - 4.0,
                        draw_y - 2.0,
                        box_w,
                        box_h,
                        komut.border_radius,
                    );
                    (api.cairo_stroke)(cr);
                }

                // 4. Metin ve link alt çizgisi (`<input>` ise kullanıcının yazdığı canlı değeri göster!)
                let mut live_text_color = if is_hovered {
                    komut.hover_color.unwrap_or(komut.color)
                } else {
                    komut.color
                };
                let render_text: String = if let Some(input_name) = &komut.input_name {
                    if let Some(typed) = app.state.input_value(input_name)
                        && !typed.is_empty()
                    {
                        live_text_color = anka_paint::RgbColor {
                            r: 15,
                            g: 23,
                            b: 42,
                        };
                        let visible = if komut.is_password {
                            "\u{2022}".repeat(typed.chars().count())
                        } else {
                            typed.to_string()
                        };
                        let inner_w = (komut.width as i32 - (komut.padding as i32 * 2) - 10).max(24);
                        if is_focused_input
                            && let Some((sel_s, sel_e)) = app.state.input_selection_range()
                        {
                            let char_len = visible.chars().count();
                            let pad_v = komut.padding as c_double;
                            let max_hl_w = (box_w - 6.0).max(4.0);
                            let sel_bg = komut.selection_bg.unwrap_or(anka_paint::RgbColor {
                                r: 219,
                                g: 234,
                                b: 254,
                            });
                            if sel_e > sel_s
                                && sel_s == 0
                                && sel_e >= char_len
                                && let Some(sc) = komut.selection_color
                            {
                                live_text_color = sc;
                            }
                            (api.cairo_set_source_rgba)(
                                cr,
                                sel_bg.r as c_double / 255.0,
                                sel_bg.g as c_double / 255.0,
                                sel_bg.b as c_double / 255.0,
                                0.92,
                            );
                            if (sel_s == 0 && sel_e >= char_len) || komut.is_multiline {
                                (api.cairo_rectangle)(
                                    cr,
                                    draw_x - 1.0,
                                    draw_y + 1.0,
                                    max_hl_w,
                                    (box_h - 4.0).max(6.0),
                                );
                                (api.cairo_fill)(cr);
                                visible
                            } else {
                                let (win_str, h_off, rel_cur) =
                                    BrowserState::format_focused_window_with_caret(
                                        &visible,
                                        app.state.input_cursor(),
                                        inner_w,
                                        komut.font_size as i32,
                                    );
                                let win_len = win_str.chars().count();
                                let vis_sel_s = sel_s.saturating_sub(h_off).min(win_len);
                                let vis_sel_e = sel_e.saturating_sub(h_off).min(win_len);
                                let pango_desc = pango_font_desc_string(
                                    &komut.tag,
                                    komut.font_family.as_deref(),
                                    komut.font_weight,
                                    komut.is_bold,
                                    komut.is_italic,
                                );
                                let prefix_s: String = win_str.chars().take(vis_sel_s).collect();
                                let prefix_e: String = win_str.chars().take(vis_sel_e).collect();
                                let x0 = measure_pango_prefix_px(
                                    api,
                                    cr,
                                    &pango_desc,
                                    komut.font_size,
                                    &prefix_s,
                                );
                                let x1 = measure_pango_prefix_px(
                                    api,
                                    cr,
                                    &pango_desc,
                                    komut.font_size,
                                    &prefix_e,
                                );
                                let base_x = draw_x + 4.0 + pad_v;
                                let hl_x = (base_x + x0).max(draw_x - 1.0);
                                let hl_right = (base_x + x1).min(draw_x - 1.0 + max_hl_w);
                                let hl_w = (hl_right - hl_x).max(4.0);
                                if vis_sel_e > vis_sel_s {
                                    (api.cairo_rectangle)(
                                        cr,
                                        hl_x,
                                        draw_y + 2.0,
                                        hl_w,
                                        (box_h - 6.0).max(6.0),
                                    );
                                    (api.cairo_fill)(cr);
                                }
                                let cursor_prefix: String =
                                    win_str.chars().take(rel_cur).collect();
                                let cx = measure_pango_prefix_px(
                                    api,
                                    cr,
                                    &pango_desc,
                                    komut.font_size,
                                    &cursor_prefix,
                                );
                                let caret_x = (base_x + cx).min(draw_x - 1.0 + max_hl_w);
                                (api.cairo_set_source_rgb)(
                                    cr,
                                    37.0 / 255.0,
                                    99.0 / 255.0,
                                    235.0 / 255.0,
                                );
                                (api.cairo_rectangle)(
                                    cr,
                                    caret_x,
                                    draw_y + 3.0,
                                    1.5,
                                    (box_h - 8.0).max(6.0),
                                );
                                (api.cairo_fill)(cr);
                                win_str
                            }
                        } else if is_focused_input && !komut.is_multiline {
                            let (win_str, _h_off, rel_cur) =
                                BrowserState::format_focused_window_with_caret(
                                    &visible,
                                    app.state.input_cursor(),
                                    inner_w,
                                    komut.font_size as i32,
                                );
                            BrowserState::format_focused_with_caret(&win_str, rel_cur)
                        } else if is_focused_input {
                            BrowserState::format_focused_with_caret(
                                &visible,
                                app.state.input_cursor(),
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
                    let clip_text = komut.input_name.is_some()
                        || komut.tag == "button"
                        || komut.is_submit
                        || komut.bg_color.is_some()
                        || komut.border_color.is_some();
                    if clip_text {
                        (api.cairo_save)(cr);
                        (api.cairo_rectangle)(
                            cr,
                            draw_x - 2.0,
                            draw_y - 1.0,
                            (box_w - 2.0).max(8.0),
                            (box_h + 2.0).max(8.0),
                        );
                        (api.cairo_clip)(cr);
                    }
                    let is_bold = komut.is_bold
                        || komut.font_weight >= 600
                        || matches!(
                            komut.tag.as_str(),
                            "h1" | "h2" | "h3" | "strong" | "b"
                        );
                    let is_italic = komut.is_italic || matches!(komut.tag.as_str(), "em" | "i");
                    let is_code = komut.tag == "code" || komut.tag == "pre";
                    let is_link_text = komut.tag == "a"
                        || (komut.href.is_some()
                            && !matches!(
                                komut.tag.as_str(),
                                "img" | "svg" | "canvas" | "button" | "input" | "select"
                            ));
                    let has_underline = (komut.text_decoration & 2) != 0
                        || ((komut.text_decoration & 1) == 0 && is_link_text);
                    let has_line_through = (komut.text_decoration & 4) != 0;

                    (api.cairo_set_source_rgb)(
                        cr,
                        live_text_color.r as c_double / 255.0,
                        live_text_color.g as c_double / 255.0,
                        live_text_color.b as c_double / 255.0,
                    );

                    let pad = komut.padding as c_double;
                    let lines: Vec<String> = if komut.is_multiline {
                        let max_chars = ((box_w - pad * 2.0).max(40.0) as usize) / 8;
                        BrowserState::wrap_display_lines(&render_text, max_chars)
                    } else {
                        vec![render_text]
                    };
                    let line_step = (komut.font_size as c_double + 5.0).max(18.0);
                    let max_bottom = draw_y - 2.0 + box_h - (komut.font_size as c_double) * 0.4;

                    if let Some(pango) = &api.pango {
                        let pango_desc = pango_font_desc_string(
                            &komut.tag,
                            komut.font_family.as_deref(),
                            komut.font_weight,
                            komut.is_bold,
                            komut.is_italic,
                        );
                        let font_desc_c = to_cstr(&pango_desc);
                        let layout = (pango.pango_cairo_create_layout)(cr);
                        let desc = (pango.pango_font_description_from_string)(font_desc_c.as_ptr());
                        if !layout.is_null() {
                            if !desc.is_null() {
                                (pango.pango_font_description_set_absolute_size)(
                                    desc,
                                    (komut.font_size as c_double) * 1024.0,
                                );
                                (pango.pango_layout_set_font_description)(layout, desc);
                            }

                            for (idx, line_str) in lines.iter().enumerate() {
                                let top_y = draw_y + pad + 2.0 + (idx as c_double) * line_step;
                                if komut.is_multiline && top_y > max_bottom {
                                    break;
                                }
                                if line_str.is_empty() {
                                    continue;
                                }
                                let ls_px = komut.letter_spacing as c_double;
                                let (real_w, line_h) = if komut.letter_spacing == 0 {
                                    let c_line = to_cstr(line_str);
                                    (pango.pango_layout_set_text)(layout, c_line.as_ptr(), -1);
                                    let mut tw: c_int = 0;
                                    let mut th: c_int = 0;
                                    (pango.pango_layout_get_pixel_size)(layout, &mut tw, &mut th);
                                    (
                                        (tw as c_double).min((box_w - pad * 2.0).max(0.0)).max(0.0),
                                        (th as c_double).max(komut.font_size as c_double),
                                    )
                                } else {
                                    let mut total_w = 0.0f64;
                                    let mut max_h = komut.font_size as c_double;
                                    let char_cnt = line_str.chars().count();
                                    for (ci, ch) in line_str.chars().enumerate() {
                                        let mut utf8_buf = [0u8; 4];
                                        let s = ch.encode_utf8(&mut utf8_buf);
                                        let c_ch = to_cstr(s);
                                        (pango.pango_layout_set_text)(layout, c_ch.as_ptr(), -1);
                                        let mut cw: c_int = 0;
                                        let mut ch_px: c_int = 0;
                                        (pango.pango_layout_get_pixel_size)(layout, &mut cw, &mut ch_px);
                                        total_w += cw as c_double;
                                        if ci + 1 < char_cnt {
                                            total_w += ls_px;
                                        }
                                        max_h = max_h.max(ch_px as c_double);
                                    }
                                    (
                                        total_w.min((box_w - pad * 2.0).max(0.0)).max(0.0),
                                        max_h,
                                    )
                                };
                                let text_x = if komut.is_multiline {
                                    draw_x + 4.0 + pad
                                } else {
                                    match komut.text_align.as_str() {
                                        "center" => {
                                            (draw_x - 4.0) + ((box_w - real_w) / 2.0).max(pad)
                                        }
                                        "right" => {
                                            (draw_x - 4.0) + (box_w - real_w - pad).max(pad)
                                        }
                                        _ => draw_x + 4.0 + pad,
                                    }
                                };

                                if komut.letter_spacing == 0 {
                                    (api.cairo_move_to)(cr, text_x, top_y);
                                    (pango.pango_cairo_show_layout)(cr, layout);
                                } else {
                                    let mut cur_x = text_x;
                                    for ch in line_str.chars() {
                                        let mut utf8_buf = [0u8; 4];
                                        let s = ch.encode_utf8(&mut utf8_buf);
                                        let c_ch = to_cstr(s);
                                        (pango.pango_layout_set_text)(layout, c_ch.as_ptr(), -1);
                                        let mut cw: c_int = 0;
                                        let mut ch_px: c_int = 0;
                                        (pango.pango_layout_get_pixel_size)(layout, &mut cw, &mut ch_px);
                                        (api.cairo_move_to)(cr, cur_x, top_y);
                                        (pango.pango_cairo_show_layout)(cr, layout);
                                        cur_x += (cw as c_double) + ls_px;
                                    }
                                }

                                if has_underline && !komut.is_multiline {
                                    let underline_y = top_y + line_h - 1.0;
                                    (api.cairo_set_line_width)(cr, 1.0);
                                    (api.cairo_rectangle)(cr, text_x, underline_y, real_w, 1.0);
                                    (api.cairo_fill)(cr);
                                }
                                if has_line_through && !komut.is_multiline {
                                    let strike_y = top_y + line_h * 0.54;
                                    (api.cairo_rectangle)(cr, text_x, strike_y, real_w, 1.2);
                                    (api.cairo_fill)(cr);
                                }
                            }
                        }
                        if !desc.is_null() {
                            (pango.pango_font_description_free)(desc);
                        }
                        if !layout.is_null() {
                            (pango.g_object_unref)(layout.cast());
                        }
                    } else {
                        let weight = if is_bold {
                            CAIRO_FONT_WEIGHT_BOLD
                        } else {
                            CAIRO_FONT_WEIGHT_NORMAL
                        };
                        let slant = if is_italic {
                            CAIRO_FONT_SLANT_ITALIC
                        } else {
                            CAIRO_FONT_SLANT_NORMAL
                        };

                        let cairo_ff = if is_code
                            || komut.font_family.as_deref().is_some_and(|f| {
                                let l = f.to_lowercase();
                                l.contains("mono") || l.contains("courier") || l.contains("consolas")
                            }) {
                            &mono_font_family
                        } else if komut.font_family.as_deref().is_some_and(|f| {
                            let l = f.to_lowercase();
                            (l.contains("serif") && !l.contains("sans-serif"))
                                || l.contains("georgia")
                                || l.contains("times")
                        }) {
                            &serif_font_family
                        } else {
                            &font_family
                        };

                        (api.cairo_select_font_face)(
                            cr,
                            cairo_ff.as_ptr(),
                            slant,
                            weight,
                        );
                        (api.cairo_set_font_size)(cr, komut.font_size as c_double);

                        for (idx, line_str) in lines.iter().enumerate() {
                            let baseline_y = draw_y
                                + pad
                                + (komut.font_size as c_double)
                                + (idx as c_double) * line_step;
                            if komut.is_multiline && baseline_y > max_bottom + (komut.font_size as c_double) * 0.4 {
                                break;
                            }
                            if line_str.is_empty() {
                                continue;
                            }
                            let c_line = to_cstr(line_str);
                            let chars_len = line_str.chars().count();
                            let approx_text_w = ((chars_len as c_double)
                                * (komut.font_size as c_double * 0.56)
                                + (chars_len.saturating_sub(1) as c_double)
                                    * (komut.letter_spacing as c_double))
                                .min(box_w - pad * 2.0)
                                .max(0.0);

                            let text_x = if komut.is_multiline {
                                draw_x + 4.0 + pad
                            } else {
                                match komut.text_align.as_str() {
                                    "center" => {
                                        (draw_x - 4.0) + ((box_w - approx_text_w) / 2.0).max(pad)
                                    }
                                    "right" => {
                                        (draw_x - 4.0) + (box_w - approx_text_w - pad).max(pad)
                                    }
                                    _ => draw_x + 4.0 + pad,
                                }
                            };

                            if komut.letter_spacing == 0 {
                                (api.cairo_move_to)(cr, text_x, baseline_y);
                                (api.cairo_show_text)(cr, c_line.as_ptr());
                            } else {
                                let step_ch = (komut.font_size as c_double * 0.56)
                                    + (komut.letter_spacing as c_double);
                                let mut cur_x = text_x;
                                for ch in line_str.chars() {
                                    let mut utf8_buf = [0u8; 4];
                                    let s = ch.encode_utf8(&mut utf8_buf);
                                    let c_ch = to_cstr(s);
                                    (api.cairo_move_to)(cr, cur_x, baseline_y);
                                    (api.cairo_show_text)(cr, c_ch.as_ptr());
                                    cur_x += step_ch.max(2.0);
                                }
                            }

                            if has_underline && !komut.is_multiline {
                                (api.cairo_set_line_width)(cr, 1.0);
                                (api.cairo_rectangle)(cr, text_x, baseline_y + 2.0, approx_text_w, 1.0);
                                (api.cairo_fill)(cr);
                            }
                            if has_line_through && !komut.is_multiline {
                                let strike_y = baseline_y - (komut.font_size as c_double) * 0.34;
                                (api.cairo_rectangle)(cr, text_x, strike_y, approx_text_w, 1.2);
                                (api.cairo_fill)(cr);
                            }
                        }
                    }
                    if clip_text {
                        (api.cairo_restore)(cr);
                    }
                }

                // 5. Taşmalı iç kapsayıcı (`overflow: auto | scroll`) dikey kaydırma çubuğu
                if komut.scroll_max_y > 0 && box_h > 14.0 && box_w > 16.0 {
                    let track_x = draw_x - 4.0 + box_w - 7.0;
                    let track_y = draw_y + 2.0;
                    let track_h = (box_h - 6.0).max(8.0);
                    (api.cairo_set_source_rgba)(cr, 0.58, 0.64, 0.72, 0.25);
                    (api.cairo_rectangle)(cr, track_x, track_y, 5.0, track_h);
                    (api.cairo_fill)(cr);

                    let total_h = box_h + komut.scroll_max_y as c_double;
                    let thumb_h = ((box_h / total_h) * track_h).clamp(14.0, track_h);
                    let ratio = (komut.scroll_offset_y as c_double
                        / komut.scroll_max_y as c_double)
                        .clamp(0.0, 1.0);
                    let thumb_y = track_y + ratio * (track_h - thumb_h);
                    (api.cairo_set_source_rgba)(cr, 0.39, 0.45, 0.55, 0.72);
                    cairo_draw_box_path(api, cr, track_x, thumb_y, 5.0, thumb_h, 2);
                    (api.cairo_fill)(cr);
                }
                if has_cmd_rotate {
                    (api.cairo_restore)(cr);
                }
                if has_cmd_clip {
                    (api.cairo_restore)(cr);
                }
            }
            (api.cairo_restore)(cr);
            if let Some(sb) = app.state.main_scrollbar_geometry(width as i32, height as i32) {
                (api.cairo_set_source_rgba)(cr, 0.58, 0.64, 0.72, 0.22);
                cairo_draw_box_path(
                    api,
                    cr,
                    sb.track_x as c_double,
                    sb.track_top,
                    sb.track_w as c_double,
                    sb.track_h,
                    5,
                );
                (api.cairo_fill)(cr);

                let thumb_alpha = if app.state.is_dragging_scrollbar() {
                    0.85
                } else {
                    0.62
                };
                (api.cairo_set_source_rgba)(cr, 0.35, 0.43, 0.54, thumb_alpha);
                cairo_draw_box_path(
                    api,
                    cr,
                    (sb.track_x + 1) as c_double,
                    sb.thumb_y,
                    (sb.track_w - 2).max(4) as c_double,
                    sb.thumb_h,
                    4,
                );
                (api.cairo_fill)(cr);
            }
            if app.state.is_loading() {
                let tick = app.state.loading_tick() as c_double;
                (api.cairo_set_source_rgba)(cr, 37.0 / 255.0, 99.0 / 255.0, 235.0 / 255.0, 0.16);
                (api.cairo_rectangle)(cr, 0.0, 0.0, width, 3.0);
                (api.cairo_fill)(cr);

                let bar_w = (width * 0.28).clamp(72.0, 240.0);
                let travel = (width - bar_w).max(0.0);
                let cycle = ((tick * 0.16) % 2.0) - 1.0;
                let phase = 1.0 - cycle.abs();
                (api.cairo_set_source_rgb)(cr, 37.0 / 255.0, 99.0 / 255.0, 235.0 / 255.0);
                (api.cairo_rectangle)(cr, phase * travel, 0.0, bar_w, 3.0);
                (api.cairo_fill)(cr);

                let bx = (width - 134.0).max(8.0);
                let by = 10.0;
                let bw = 122.0;
                let bh = 28.0;
                (api.cairo_set_source_rgba)(cr, 15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.88);
                cairo_draw_box_path(api, cr, bx, by, bw, bh, 14);
                (api.cairo_fill)(cr);
                (api.cairo_set_source_rgba)(cr, 59.0 / 255.0, 130.0 / 255.0, 246.0 / 255.0, 0.85);
                (api.cairo_set_line_width)(cr, 1.0);
                cairo_draw_box_path(api, cr, bx, by, bw, bh, 14);
                (api.cairo_stroke)(cr);

                let spin_angle = tick * 0.65;
                (api.cairo_set_source_rgb)(cr, 96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0);
                (api.cairo_set_line_width)(cr, 2.2);
                (api.cairo_new_sub_path)(cr);
                (api.cairo_arc)(cr, bx + 16.0, by + 14.0, 6.5, spin_angle, spin_angle + 4.4);
                (api.cairo_stroke)(cr);

                (api.cairo_set_source_rgb)(cr, 248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0);
                (api.cairo_select_font_face)(
                    cr,
                    font_family.as_ptr(),
                    CAIRO_FONT_SLANT_NORMAL,
                    CAIRO_FONT_WEIGHT_BOLD,
                );
                (api.cairo_set_font_size)(cr, 12.0);
                let dots = match app.state.loading_tick() % 4 {
                    0 => "",
                    1 => ".",
                    2 => "..",
                    _ => "...",
                };
                let badge_c = to_cstr(&format!("Yukleniyor{dots}"));
                (api.cairo_move_to)(cr, bx + 28.0, by + 18.5);
                (api.cairo_show_text)(cr, badge_c.as_ptr());
            }
        } else {
            (api.cairo_set_source_rgb)(cr, 1.0, 1.0, 1.0);
            (api.cairo_rectangle)(cr, 0.0, 0.0, width, height);
            (api.cairo_fill)(cr);
        }
    }
    0
}

/// Linux masaüstü ortamında (Wayland veya X11) GTK3 penceresini `dlopen` üzerinden başlatır.
pub fn pencereyi_baslat(baslangic_adresi: &str) -> bool {
    let Some(api) = gtk_api() else {
        return false;
    };

    unsafe {
        let mut argc: c_int = 0;
        let mut argv: *mut *mut c_char = null_mut();
        if (api.gtk_init_check)(&mut argc, &mut argv) == 0 {
            return false;
        }

        let state = BrowserState::new(baslangic_adresi, 980);
        let init_dark = state.is_dark_theme();
        ACTIVE_DARK_THEME.store(init_dark, Ordering::SeqCst);
        let mut css_provider_ptr: usize = 0;

        if let Some(st) = &api.chrome_style {
            let screen = (st.gdk_screen_get_default)();
            if !screen.is_null() {
                let provider = (st.gtk_css_provider_new)();
                let init_css = if init_dark {
                    ANKA_CHROME_CSS_DARK
                } else {
                    ANKA_CHROME_CSS_LIGHT
                };
                let css_c = to_cstr(init_css);
                (st.gtk_css_provider_load_from_data)(
                    provider,
                    css_c.as_ptr(),
                    init_css.len() as isize,
                    null_mut(),
                );
                (st.gtk_style_context_add_provider_for_screen)(
                    screen,
                    provider,
                    GTK_STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
                css_provider_ptr = provider as usize;
            }
        }

        let window = (api.gtk_window_new)(GTK_WINDOW_TOPLEVEL);
        let title_c = to_cstr(&state.window_title());
        (api.gtk_window_set_title)(window as *mut GtkWindow, title_c.as_ptr());
        (api.gtk_window_set_default_size)(window as *mut GtkWindow, 1080, 760);
        (api.gtk_widget_add_events)(window, GDK_KEY_PRESS_MASK);
        connect_signal(api, window, "destroy", on_window_destroy as GCallback);
        connect_signal(
            api,
            window,
            "key-press-event",
            on_window_key_press as GCallback,
        );

        let vbox = (api.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 0);
        (api.gtk_container_add)(window as *mut GtkContainer, vbox);

        // ÜST SEKME ÇUBUĞU (Modern Sekme Şeridi)
        let tab_bar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 2);
        tag_chrome_widget(api, tab_bar, Some("anka-tabbar"), None, None);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, tab_bar, 0, 1, 0);

        let mut tab_wraps = [0usize; MAX_TAB_SLOTS];
        let mut tab_buttons = [0usize; MAX_TAB_SLOTS];
        let mut tab_close_buttons = [0usize; MAX_TAB_SLOTS];
        for idx in 0..MAX_TAB_SLOTS {
            let wrap = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 0);
            tag_chrome_widget(api, wrap, None, Some("anka-tab-wrap"), None);
            let lbl = to_cstr(&state.tab_label(idx));
            let btn = (api.gtk_button_new_with_label)(lbl.as_ptr());
            tag_chrome_widget(api, btn, None, Some("anka-tab"), None);
            (api.gtk_widget_add_events)(btn, GDK_BUTTON_PRESS_MASK | GDK_BUTTON_RELEASE_MASK);
            let btn_x = (api.gtk_button_new_with_label)(to_cstr("×").as_ptr());
            tag_chrome_widget(
                api,
                btn_x,
                None,
                Some("anka-tab-close"),
                Some("Sekmeyi Kapat"),
            );
            (api.gtk_box_pack_start)(wrap as *mut GtkBox, btn, 0, 0, 0);
            (api.gtk_box_pack_start)(wrap as *mut GtkBox, btn_x, 0, 0, 0);
            (api.gtk_box_pack_start)(tab_bar as *mut GtkBox, wrap, 0, 0, 0);
            connect_signal_with_data(api, btn, "clicked", on_tab_clicked as GCallback, idx);
            connect_signal_with_data(
                api,
                btn,
                "button-press-event",
                on_tab_button_press as GCallback,
                idx,
            );
            connect_signal_with_data(
                api,
                btn,
                "button-release-event",
                on_tab_button_release as GCallback,
                idx,
            );
            connect_signal_with_data(
                api,
                btn_x,
                "clicked",
                on_close_specific_tab_clicked as GCallback,
                idx,
            );
            tab_wraps[idx] = wrap as usize;
            tab_buttons[idx] = btn as usize;
            tab_close_buttons[idx] = btn_x as usize;
        }

        let btn_new_tab = (api.gtk_button_new_with_label)(to_cstr("+").as_ptr());
        tag_chrome_widget(
            api,
            btn_new_tab,
            None,
            Some("anka-tab-action"),
            Some("Yeni Sekme (Ctrl+T)"),
        );

        (api.gtk_box_pack_start)(tab_bar as *mut GtkBox, btn_new_tab, 0, 0, 2);

        connect_signal(api, btn_new_tab, "clicked", on_new_tab_clicked as GCallback);

        // GEZİNME VE OMNIBOX ADRES ÇUBUĞU
        let toolbar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 4);
        tag_chrome_widget(api, toolbar, Some("anka-toolbar"), None, None);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, toolbar, 0, 1, 0);

        let btn_back = (api.gtk_button_new_with_label)(to_cstr("◀").as_ptr());
        let btn_forward = (api.gtk_button_new_with_label)(to_cstr("▶").as_ptr());
        let btn_reload = (api.gtk_button_new_with_label)(to_cstr("↻").as_ptr());
        let btn_home = (api.gtk_button_new_with_label)(to_cstr("⌂").as_ptr());
        let (init_sec_text, init_sec_kind) = state.security_badge();
        let sec_badge_label = (api.gtk_button_new_with_label)(to_cstr(init_sec_text).as_ptr());
        let url_entry = (api.gtk_entry_new)();
        let btn_go = (api.gtk_button_new_with_label)(to_cstr("→").as_ptr());
        let btn_bookmark_toggle = (api.gtk_button_new_with_label)(to_cstr("☆").as_ptr());
        let btn_reader = (api.gtk_button_new_with_label)(to_cstr("Oku").as_ptr());
        let btn_shield =
            (api.gtk_button_new_with_label)(to_cstr(&state.shield_button_label()).as_ptr());
        let btn_zoom_out = (api.gtk_button_new_with_label)(to_cstr("-").as_ptr());
        let btn_zoom_reset =
            (api.gtk_button_new_with_label)(to_cstr(&format!("%{}", state.zoom_percent())).as_ptr());
        let btn_zoom_in = (api.gtk_button_new_with_label)(to_cstr("+").as_ptr());
        let btn_menu = (api.gtk_button_new_with_label)(to_cstr("☰").as_ptr());

        tag_chrome_widget(api, btn_back, None, Some("anka-nav"), Some("Geri (Alt+Sol)"));
        tag_chrome_widget(api, btn_forward, None, Some("anka-nav"), Some("Ileri (Alt+Sag)"));
        tag_chrome_widget(api, btn_reload, None, Some("anka-nav"), Some("Yenile (Ctrl+R)"));
        tag_chrome_widget(api, btn_home, None, Some("anka-nav"), Some("Ana Sayfa"));
        tag_chrome_widget(
            api,
            sec_badge_label,
            Some("anka-sec-pill"),
            Some(match init_sec_kind {
                "safe" => "anka-sec-safe",
                "local" => "anka-sec-local",
                _ => "anka-sec-warn",
            }),
            Some("Baglanti Guvenlik Durumu"),
        );
        tag_chrome_widget(api, url_entry, Some("anka-omnibox"), None, Some("Web adresi girin (Ctrl+L)"));
        if let Some(st) = &api.chrome_style {
            (st.gtk_entry_set_placeholder_text)(
                url_entry as *mut GtkEntry,
                to_cstr("Web adresi veya anka.local/... yazin").as_ptr(),
            );
        }
        tag_chrome_widget(api, btn_go, None, Some("anka-nav"), Some("Adrese Git"));
        tag_chrome_widget(api, btn_bookmark_toggle, None, Some("anka-nav"), Some("Yer Imine Ekle / Kaldir"));
        tag_chrome_widget(api, btn_reader, None, Some("anka-nav"), Some("Okuma Modu (F9)"));
        tag_chrome_widget(api, btn_shield, None, Some("anka-shield-on"), Some("Anka Kalkan Ac/Kapat"));
        tag_chrome_widget(api, btn_zoom_out, None, Some("anka-nav"), Some("Uzaklastir (Ctrl+-)"));
        tag_chrome_widget(api, btn_zoom_reset, None, Some("anka-nav"), Some("Yakinlastirmayi Sifirla (Ctrl+0)"));
        tag_chrome_widget(api, btn_zoom_in, None, Some("anka-nav"), Some("Yakinlastir (Ctrl++)"));
        tag_chrome_widget(api, btn_menu, None, Some("anka-nav"), Some("Anka Menusu (DevTools: F12, Ayarlar: Ctrl+,)"));

        (api.gtk_entry_set_text)(
            url_entry as *mut GtkEntry,
            to_cstr(state.current_url()).as_ptr(),
        );

        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_back, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_forward, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_reload, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_home, 0, 0, 2);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, sec_badge_label, 0, 0, 2);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, url_entry, 1, 1, 2);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_go, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_bookmark_toggle, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_reader, 0, 0, 2);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_shield, 0, 0, 4);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_zoom_out, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_zoom_reset, 0, 0, 0);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_zoom_in, 0, 0, 2);
        (api.gtk_box_pack_start)(toolbar as *mut GtkBox, btn_menu, 0, 0, 0);

        connect_signal(
            api,
            sec_badge_label,
            "clicked",
            on_sec_badge_clicked as GCallback,
        );
        connect_signal(api, btn_back, "clicked", on_back_clicked as GCallback);
        connect_signal(api, btn_forward, "clicked", on_forward_clicked as GCallback);
        connect_signal(api, btn_reload, "clicked", on_reload_clicked as GCallback);
        connect_signal(api, btn_home, "clicked", on_home_clicked as GCallback);
        connect_signal(api, btn_go, "clicked", on_navigate_triggered as GCallback);
        connect_signal(api, btn_menu, "clicked", on_chrome_menu_clicked as GCallback);
        connect_signal(
            api,
            url_entry,
            "activate",
            on_navigate_triggered as GCallback,
        );
        connect_signal(api, url_entry, "changed", on_url_entry_changed as GCallback);
        connect_signal(
            api,
            url_entry,
            "key-press-event",
            on_url_entry_key_press as GCallback,
        );
        connect_signal(
            api,
            url_entry,
            "focus-in-event",
            on_url_entry_focus_in as GCallback,
        );
        connect_signal(
            api,
            btn_bookmark_toggle,
            "clicked",
            on_bookmark_toggle_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_reader,
            "clicked",
            on_reader_toggle_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_shield,
            "clicked",
            on_shield_toggle_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_zoom_out,
            "clicked",
            on_zoom_out_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_zoom_reset,
            "clicked",
            on_zoom_reset_clicked as GCallback,
        );
        connect_signal(api, btn_zoom_in, "clicked", on_zoom_in_clicked as GCallback);

        // AÇILIR / KAPANIR YER İMLERİ ÇUBUĞU (Ctrl+Shift+B)
        let bookmarks_bar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 4);
        tag_chrome_widget(api, bookmarks_bar, Some("anka-bookmarks-bar"), None, None);
        let mut bookmark_bar_buttons = [0usize; MAX_BOOKMARK_BAR_ITEMS];
        for (idx, slot) in bookmark_bar_buttons.iter_mut().enumerate() {
            let bbtn = (api.gtk_button_new_with_label)(to_cstr("").as_ptr());
            tag_chrome_widget(api, bbtn, None, Some("anka-bm-btn"), None);
            (api.gtk_box_pack_start)(bookmarks_bar as *mut GtkBox, bbtn, 0, 0, 0);
            connect_signal_with_data(
                api,
                bbtn,
                "clicked",
                on_bookmark_bar_item_clicked as GCallback,
                idx,
            );
            *slot = bbtn as usize;
        }
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, bookmarks_bar, 0, 1, 0);

        // TIKLANABİLİR SİTE & BAĞLANTI BİLGİ ÖZET ÇUBUĞU
        let site_info_bar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
        tag_chrome_widget(api, site_info_bar, Some("anka-siteinfo"), None, None);
        let site_info_label = (api.gtk_label_new)(to_cstr(&state.site_info_summary()).as_ptr());
        (api.gtk_widget_set_halign)(site_info_label, 1);
        let btn_info_site_shield =
            (api.gtk_button_new_with_label)(to_cstr(&state.site_shield_button_label()).as_ptr());
        let btn_info_settings = (api.gtk_button_new_with_label)(to_cstr("Ayarlar").as_ptr());
        let btn_info_close = (api.gtk_button_new_with_label)(to_cstr("×").as_ptr());
        tag_chrome_widget(api, btn_info_site_shield, None, Some("anka-info-btn"), None);
        tag_chrome_widget(api, btn_info_settings, None, Some("anka-info-btn"), None);
        tag_chrome_widget(api, btn_info_close, None, Some("anka-info-btn"), None);
        (api.gtk_box_pack_start)(site_info_bar as *mut GtkBox, site_info_label, 1, 1, 2);
        (api.gtk_box_pack_start)(site_info_bar as *mut GtkBox, btn_info_site_shield, 0, 0, 0);
        (api.gtk_box_pack_start)(site_info_bar as *mut GtkBox, btn_info_settings, 0, 0, 0);
        (api.gtk_box_pack_start)(site_info_bar as *mut GtkBox, btn_info_close, 0, 0, 0);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, site_info_bar, 0, 1, 0);
        connect_signal(
            api,
            btn_info_site_shield,
            "clicked",
            on_site_info_shield_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_info_settings,
            "clicked",
            on_site_info_settings_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_info_close,
            "clicked",
            on_site_info_close_clicked as GCallback,
        );

        // ADRES ÇUBUĞU OTOMATİK TAMAMLAMA ÖNERİ ŞERİDİ
        let suggest_bar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 4);
        tag_chrome_widget(api, suggest_bar, Some("anka-suggest-bar"), None, None);
        let mut suggest_buttons = [0usize; MAX_OMNIBOX_SUGGESTIONS];
        for (idx, slot) in suggest_buttons.iter_mut().enumerate() {
            let sbtn = (api.gtk_button_new_with_label)(to_cstr("").as_ptr());
            tag_chrome_widget(api, sbtn, None, Some("anka-suggest-btn"), None);
            (api.gtk_box_pack_start)(suggest_bar as *mut GtkBox, sbtn, 0, 0, 0);
            connect_signal_with_data(api, sbtn, "clicked", on_suggest_clicked as GCallback, idx);
            *slot = sbtn as usize;
        }
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, suggest_bar, 0, 1, 0);

        // İNDİRME BİLDİRİM ÇUBUĞU (Download Toast)
        let dl_toast = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
        tag_chrome_widget(api, dl_toast, Some("anka-dl-toast"), None, None);
        let dl_toast_label = (api.gtk_label_new)(to_cstr("").as_ptr());
        (api.gtk_widget_set_halign)(dl_toast_label, 1);
        let btn_dl_open = (api.gtk_button_new_with_label)(to_cstr("Indirilenleri Gor").as_ptr());
        let btn_dl_close = (api.gtk_button_new_with_label)(to_cstr("×").as_ptr());
        tag_chrome_widget(api, btn_dl_open, None, Some("anka-toast-btn"), None);
        tag_chrome_widget(api, btn_dl_close, None, Some("anka-toast-btn"), None);
        (api.gtk_box_pack_start)(dl_toast as *mut GtkBox, dl_toast_label, 1, 1, 2);
        (api.gtk_box_pack_start)(dl_toast as *mut GtkBox, btn_dl_open, 0, 0, 0);
        (api.gtk_box_pack_start)(dl_toast as *mut GtkBox, btn_dl_close, 0, 0, 0);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, dl_toast, 0, 1, 0);
        connect_signal(api, btn_dl_open, "clicked", on_dl_toast_open as GCallback);
        connect_signal(api, btn_dl_close, "clicked", on_dl_toast_dismiss as GCallback);

        // SAYFA İÇİ ARAMA ÇUBUĞU (`Ctrl+F`, varsayılan olarak gizli)
        let find_bar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
        tag_chrome_widget(api, find_bar, Some("anka-findbar"), None, None);
        let find_prompt = (api.gtk_label_new)(to_cstr("Ara (Ctrl+F):").as_ptr());
        let find_entry = (api.gtk_entry_new)();
        tag_chrome_widget(api, find_entry, Some("anka-find-entry"), None, Some("Sayfa icinde ara"));
        let btn_find_prev = (api.gtk_button_new_with_label)(to_cstr("< Onceki").as_ptr());
        let btn_find_next = (api.gtk_button_new_with_label)(to_cstr("Sonraki >").as_ptr());
        let find_info_label =
            (api.gtk_label_new)(to_cstr(&state.find_status_text()).as_ptr());
        let btn_find_close = (api.gtk_button_new_with_label)(to_cstr("X Kapat").as_ptr());

        (api.gtk_box_pack_start)(find_bar as *mut GtkBox, find_prompt, 0, 0, 2);
        (api.gtk_box_pack_start)(find_bar as *mut GtkBox, find_entry, 1, 1, 2);
        (api.gtk_box_pack_start)(find_bar as *mut GtkBox, btn_find_prev, 0, 0, 0);
        (api.gtk_box_pack_start)(find_bar as *mut GtkBox, btn_find_next, 0, 0, 0);
        (api.gtk_box_pack_start)(find_bar as *mut GtkBox, find_info_label, 0, 0, 6);
        (api.gtk_box_pack_start)(find_bar as *mut GtkBox, btn_find_close, 0, 0, 0);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, find_bar, 0, 1, 0);

        connect_signal(api, find_entry, "changed", on_find_entry_changed as GCallback);
        connect_signal(
            api,
            find_entry,
            "activate",
            on_find_entry_activate as GCallback,
        );
        connect_signal(
            api,
            find_entry,
            "key-press-event",
            on_find_entry_key_press as GCallback,
        );
        connect_signal(
            api,
            btn_find_prev,
            "clicked",
            on_find_prev_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_find_next,
            "clicked",
            on_find_next_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_find_close,
            "clicked",
            on_find_close_clicked as GCallback,
        );

        // HIZLI SEKME ARAMA VE GECIS CUBUGU (`Ctrl+Shift+A`, varsayilan olarak gizli)
        let tab_search_bar = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
        tag_chrome_widget(api, tab_search_bar, Some("anka-tab-search-bar"), None, None);
        let tab_search_prompt = (api.gtk_label_new)(to_cstr("Sekmeler (Ctrl+Shift+A):").as_ptr());
        let tab_search_entry = (api.gtk_entry_new)();
        tag_chrome_widget(
            api,
            tab_search_entry,
            Some("anka-tab-search-entry"),
            None,
            Some("Acik sekmelerde baslik veya URL ara"),
        );
        let btn_tab_prev = (api.gtk_button_new_with_label)(to_cstr("< Onceki").as_ptr());
        let btn_tab_next = (api.gtk_button_new_with_label)(to_cstr("Sonraki >").as_ptr());
        let btn_tab_go = (api.gtk_button_new_with_label)(to_cstr("Sekmeye Gec").as_ptr());
        let tab_search_info_label = (api.gtk_label_new)(to_cstr("").as_ptr());
        let btn_tab_close = (api.gtk_button_new_with_label)(to_cstr("X Kapat").as_ptr());

        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, tab_search_prompt, 0, 0, 2);
        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, tab_search_entry, 1, 1, 2);
        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, btn_tab_prev, 0, 0, 0);
        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, btn_tab_next, 0, 0, 0);
        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, btn_tab_go, 0, 0, 2);
        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, tab_search_info_label, 0, 0, 6);
        (api.gtk_box_pack_start)(tab_search_bar as *mut GtkBox, btn_tab_close, 0, 0, 0);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, tab_search_bar, 0, 1, 0);

        connect_signal(
            api,
            tab_search_entry,
            "changed",
            on_tab_search_entry_changed as GCallback,
        );
        connect_signal(
            api,
            tab_search_entry,
            "activate",
            on_tab_search_entry_activate as GCallback,
        );
        connect_signal(
            api,
            tab_search_entry,
            "key-press-event",
            on_tab_search_entry_key_press as GCallback,
        );
        connect_signal_with_data(
            api,
            btn_tab_prev,
            "clicked",
            on_tab_search_step_clicked as GCallback,
            1,
        );
        connect_signal_with_data(
            api,
            btn_tab_next,
            "clicked",
            on_tab_search_step_clicked as GCallback,
            0,
        );
        connect_signal(
            api,
            btn_tab_go,
            "clicked",
            on_tab_search_go_clicked as GCallback,
        );
        connect_signal(
            api,
            btn_tab_close,
            "clicked",
            on_tab_search_close_clicked as GCallback,
        );

        // ORTA WEB TUVALİ
        let canvas = (api.gtk_drawing_area_new)();
        (api.gtk_widget_set_can_focus)(canvas, 1);
        (api.gtk_widget_add_events)(
            canvas,
            GDK_POINTER_MOTION_MASK
                | GDK_BUTTON_PRESS_MASK
                | GDK_BUTTON_RELEASE_MASK
                | GDK_KEY_PRESS_MASK
                | GDK_SCROLL_MASK
                | GDK_SMOOTH_SCROLL_MASK,
        );
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, canvas, 1, 1, 0);

        connect_signal(api, canvas, "draw", on_canvas_draw as GCallback);
        connect_signal(
            api,
            canvas,
            "motion-notify-event",
            on_canvas_motion_notify as GCallback,
        );
        connect_signal(
            api,
            canvas,
            "button-press-event",
            on_canvas_button_press as GCallback,
        );
        connect_signal(
            api,
            canvas,
            "button-release-event",
            on_canvas_button_release as GCallback,
        );
        connect_signal(
            api,
            canvas,
            "key-press-event",
            on_canvas_key_press as GCallback,
        );
        connect_signal(api, canvas, "scroll-event", on_canvas_scroll as GCallback);

        // ALT DURUM ÇUBUĞU
        let status_box = (api.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 4);
        tag_chrome_widget(api, status_box, Some("anka-statusbar"), None, None);
        let status_label = (api.gtk_label_new)(to_cstr(&state.status_message()).as_ptr());
        (api.gtk_widget_set_halign)(status_label, 1);
        let (init_load_txt, init_load_kind) = state.page_load_badge();
        let load_pill_label = (api.gtk_label_new)(to_cstr(&init_load_txt).as_ptr());
        tag_chrome_widget(
            api,
            load_pill_label,
            Some("anka-load-pill"),
            Some(match init_load_kind {
                "busy" => "anka-load-busy",
                "cache" => "anka-load-cache",
                "err" => "anka-load-err",
                _ => "anka-load-ok",
            }),
            Some("Sayfa yukleme ve ag durumu"),
        );
        (api.gtk_box_pack_start)(status_box as *mut GtkBox, status_label, 1, 1, 2);
        (api.gtk_box_pack_start)(status_box as *mut GtkBox, load_pill_label, 0, 0, 4);
        (api.gtk_box_pack_start)(vbox as *mut GtkBox, status_box, 0, 1, 0);

        let app = LinuxGuiApp {
            window: window as usize,
            tab_wraps,
            tab_buttons,
            tab_close_buttons,
            css_provider: css_provider_ptr,
            sec_badge_label: sec_badge_label as usize,
            site_info_bar: site_info_bar as usize,
            site_info_label: site_info_label as usize,
            btn_info_site_shield: btn_info_site_shield as usize,
            btn_reload: btn_reload as usize,
            btn_bookmark_toggle: btn_bookmark_toggle as usize,
            btn_reader: btn_reader as usize,
            btn_shield: btn_shield as usize,
            btn_zoom_reset: btn_zoom_reset as usize,
            url_entry: url_entry as usize,
            bookmarks_bar: bookmarks_bar as usize,
            bookmark_bar_buttons,
            suggest_bar: suggest_bar as usize,
            suggest_buttons,
            dl_toast: dl_toast as usize,
            dl_toast_label: dl_toast_label as usize,
            find_bar: find_bar as usize,
            find_entry: find_entry as usize,
            find_info_label: find_info_label as usize,
            tab_search_open: false,
            tab_search_query: String::new(),
            tab_search_selected: 0,
            tab_search_bar: tab_search_bar as usize,
            tab_search_entry: tab_search_entry as usize,
            tab_search_info_label: tab_search_info_label as usize,
            canvas: canvas as usize,
            status_label: status_label as usize,
            load_pill_label: load_pill_label as usize,
            state,
        };

        (api.gtk_widget_show_all)(window);
        arayuzu_guncelle(api, &app);

        if let Ok(mut guard) = LINUX_APP.lock() {
            *guard = Some(app);
        }

        (api.gdk_threads_add_timeout)(100, on_async_timer_tick, null_mut());
        (api.gtk_main)();
        true
    }
}
