//! 极简视频播放器（FreeMediaPlayer.exe）
//!
//! 独立的最小播放器：解码与渲染交给 libmpv（自带 FFmpeg 软解，HEVC 等编码也能播），
//! 底部控制条自己绘制，提供播放/暂停、进度拖动、音量、静音、倍速、全屏、截图、
//! 同目录上一个/下一个、循环模式、窗口置顶；支持视频、音频与图片（滚轮缩放、0 还原）；
//! 支持菜单「文件 → 打开文件」、命令行参数、拖拽文件（含拖入字幕）与 Ctrl+O 打开。

#![windows_subsystem = "windows"]

mod mpv;

use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

use mpv::{cstring, wide, MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG};

/* ---------------- Win32 ---------------- */

const CLASS_MAIN: &str = "FreeMediaPlayerWindow";
const CLASS_BAR: &str = "FreeMediaPlayerBar";

const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_POPUP: u32 = 0x8000_0000;
const SW_SHOW: i32 = 5;
const WM_SIZE: u32 = 0x0005;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETICON: u32 = 0x0080;
const WM_COMMAND: u32 = 0x0111;
const WM_KEYDOWN: u32 = 0x0100;
const WM_TIMER: u32 = 0x0113;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_DROPFILES: u32 = 0x0233;
const WM_PAINT: u32 = 0x000F;
const IDC_ARROW: u32 = 32512;
const IDI_APPLICATION: u32 = 32512;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const MB_ICONERROR: u32 = 0x0000_0010;
const MB_ICONINFORMATION: u32 = 0x0000_0040;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const GWL_STYLE: i32 = -16;
const VK_CONTROL: i32 = 0x11;
const HWND_TOPMOST: isize = -1;
const HWND_NOTOPMOST: isize = -2;

/* 菜单项标志 */
const MF_STRING: u32 = 0x0000;
const MF_POPUP: u32 = 0x0010;
const MF_SEPARATOR: u32 = 0x0800;
const MF_CHECKED: u32 = 0x0008;
const MF_GRAYED: u32 = 0x0001;
const MF_BYCOMMAND: u32 = 0x0000;
const MF_BYPOSITION: u32 = 0x0400;

/* 菜单命令 ID */
const CMD_OPEN: usize = 1001;
const CMD_OPEN_FOLDER: usize = 1002;
const CMD_HISTORY_BASE: usize = 1100;
/// 最近打开历史最多保留条数
const HISTORY_MAX: usize = 30;
const CMD_SHOT: usize = 1003;
const CMD_EXIT: usize = 1099;
const CMD_PLAY: usize = 2001;
const CMD_PREV: usize = 2002;
const CMD_NEXT: usize = 2003;
const CMD_LOOP_NONE: usize = 2010;
const CMD_LOOP_ONE: usize = 2011;
const CMD_LOOP_LIST: usize = 2012;
const CMD_SPEED_BASE: usize = 2020;
const CMD_FULLSCREEN: usize = 3001;
const CMD_TOPMOST: usize = 3002;
const CMD_VIS_SPECTRUM: usize = 3010;
const CMD_VIS_WAVE: usize = 3011;
const CMD_KEYS: usize = 4001;
const CMD_ABOUT: usize = 4002;

/// 控制条高度（像素）
const BAR_H: i32 = 56;
const PAD: i32 = 14;
const BTN: i32 = 32;

const COL_BAR: u32 = 0x0022_1d1b; // #1b1d22 深色底（COLORREF 为 0x00BBGGRR）
const COL_LINE: u32 = 0x0034_2d2a; // #2a2d34
const COL_ICON: u32 = 0x00eb_e8e6; // #e6e8eb
const COL_TEXT: u32 = 0x00b8_afa9; // #a9afb8
const COL_ACCENT: u32 = 0x0018_c5f5; // #f5c518 与主程序一致的黄色
const COL_TRACK: u32 = 0x0044_3d3a; // #3a3d44
const COL_KNOB: u32 = 0x00f2_efee; // #eeeff2
const COL_WAVE: u32 = 0x005c_5048; // #48505c 波形总览未播放部分

/// 音频模式的可视化模式：0 频谱柱，1 波形图
const VIS_SPECTRUM: u8 = 0;
const VIS_WAVE: u8 = 1;

/// 频谱柱：showfreqs 先以 32 像素宽渲染 32 根对数频率柱，放大到 1280x360
/// （每根柱 40px：柱宽 32px + 间隔 8px）并用 drawgrid 压黑分隔线，
/// 再上下各补 180 黑边居中到 1280x720，使频谱高度只占画面一半；黑底 + 强调色。
const VIS_SPECTRUM_GRAPH: &str = "[aid1]asplit[ao][vis];\
[vis]aformat=channel_layouts=mono,volume=2,\
showfreqs=s=32x360:mode=bar:ascale=log:fscale=log:win_size=2048:rate=30:colors=0xF5C518,\
scale=1280:360:flags=neighbor,drawgrid=w=40:h=10000:t=8:c=black,\
pad=1280:720:0:180:black,format=rgb24[vo]";

/// 波形图：showwaves 的 p2p 连线模式画成示波器曲线，再经 dilation 加粗，
/// 画面保持 1280x720铺满整个区域（不上下收窄留黑边），
/// volume=0.4 使波形振幅减半显示；黑底，波形以紫色为基色并经 hue 滤镜
/// 随时间随机起点、随机方向与速度做平滑渐变（默认模式），线条随音乐实时变化。
fn vis_graph(mode: u8) -> String {
    if mode == VIS_WAVE {
        use std::sync::atomic::{AtomicU64, Ordering};
        static HUE_SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let seed = nanos
            ^ ((std::process::id() as u64) << 32)
            ^ HUE_SEQ.fetch_add(0x9E37_79B9, Ordering::Relaxed);
        let start = seed % 360;
        let speed = 18 + ((seed >> 16) % 30) as i32;
        let speed = if (seed >> 48) & 1 == 0 { speed } else { -speed };
        format!(
            "[aid1]asplit[ao][vis];\
[vis]aformat=channel_layouts=mono,volume=0.4,\
showwaves=s=1280x720:mode=p2p:colors=0xA855F7:rate=30,\
dilation,hue=h='{start}+({speed})*t',format=rgb24[vo]"
        )
    } else {
        VIS_SPECTRUM_GRAPH.to_string()
    }
}

const DT_CENTER: u32 = 0x0000_0001;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_NOPREFIX: u32 = 0x0000_0800;

/* ---------------- 支持的媒体扩展名 ---------------- */

const IMAGE_EXT: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "gif", "bmp", "webp", "tif", "tiff", "ico", "avif",
];

const AUDIO_EXT: &[&str] = &[
    "mp3", "wav", "flac", "aac", "m4a", "m4b", "ogg", "oga", "opus", "wma", "ape", "aiff", "aif",
    "ac3", "amr", "dts", "mka",
];

const SUB_EXT: &[&str] = &["srt", "ass", "ssa", "vtt", "sub"];

const VIDEO_PATTERN: &str = "*.mp4;*.m4v;*.mov;*.mkv;*.webm;*.avi;*.wmv;*.asf;*.flv;*.f4v;*.mpg;*.mpeg;*.vob;*.ts;*.mts;*.m2ts;*.mxf;*.3gp;*.3g2;*.ogv;*.rm;*.rmvb;*.divx;*.dat";
const AUDIO_PATTERN: &str =
    "*.mp3;*.wav;*.flac;*.aac;*.m4a;*.m4b;*.ogg;*.oga;*.opus;*.wma;*.ape;*.aiff;*.aif;*.ac3;*.amr;*.dts;*.mka";
const IMAGE_PATTERN: &str = "*.jpg;*.jpeg;*.jfif;*.png;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico;*.avif";
const MEDIA_PATTERN: &str = "*.mp4;*.m4v;*.mov;*.mkv;*.webm;*.avi;*.wmv;*.asf;*.flv;*.f4v;*.mpg;*.mpeg;*.vob;*.ts;*.mts;*.m2ts;*.mxf;*.3gp;*.3g2;*.ogv;*.rm;*.rmvb;*.divx;*.dat;*.mp3;*.wav;*.flac;*.aac;*.m4a;*.m4b;*.ogg;*.oga;*.opus;*.wma;*.ape;*.aiff;*.aif;*.ac3;*.amr;*.dts;*.mka;*.jpg;*.jpeg;*.jfif;*.png;*.gif;*.bmp;*.webp;*.tif;*.tiff;*.ico;*.avif";

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_subtitle(path: &Path) -> bool {
    SUB_EXT.contains(&ext_of(path).as_str())
}

/// 按扩展名判断媒体类型：0 视频，1 图片，2 音频
fn mode_for(path: &Path) -> u8 {
    let ext = ext_of(path);
    if IMAGE_EXT.contains(&ext.as_str()) {
        MODE_IMAGE
    } else if AUDIO_EXT.contains(&ext.as_str()) {
        MODE_AUDIO
    } else {
        MODE_VIDEO
    }
}

fn is_media_file(path: &&PathBuf) -> bool {
    let ext = ext_of(path);
    IMAGE_EXT.contains(&ext.as_str())
        || AUDIO_EXT.contains(&ext.as_str())
        || !ext.is_empty() && !SUB_EXT.contains(&ext.as_str())
}

/* ---------------- Win32 FFI ---------------- */

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    private: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RectI {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[repr(C)]
struct PaintStruct {
    hdc: isize,
    f_erase: i32,
    rc_paint: RectI,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

/// OPENFILENAMEW（x64 布局与 C 定义一致）
#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: isize,
    h_instance: isize,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetLocalTime(time: *mut SystemTime);
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *mut c_void,
    ) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn GetClientRect(hwnd: isize, rect: *mut RectI) -> i32;
    fn GetWindowRect(hwnd: isize, rect: *mut RectI) -> i32;
    fn GetSysColorBrush(index: i32) -> isize;
    fn LoadCursorW(instance: isize, name: *const u16) -> isize;
    fn LoadIconW(instance: isize, name: *const u16) -> isize;
    fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn SetWindowTextW(hwnd: isize, text: *const u16) -> i32;
    fn AdjustWindowRect(rect: *mut RectI, style: u32, menu: i32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
    fn SetTimer(hwnd: isize, id: usize, interval: u32, proc: *const c_void) -> usize;
    fn InvalidateRect(hwnd: isize, rect: *const RectI, erase: i32) -> i32;
    fn BeginPaint(hwnd: isize, ps: *mut PaintStruct) -> isize;
    fn EndPaint(hwnd: isize, ps: *const PaintStruct) -> i32;
    fn FillRect(hdc: isize, rect: *const RectI, brush: isize) -> i32;
    fn SetCapture(hwnd: isize) -> isize;
    fn ReleaseCapture() -> i32;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn SetFocus(hwnd: isize) -> isize;
    fn GetKeyState(vkey: i32) -> i16;

    /* 菜单 */
    fn CreateMenu() -> isize;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(menu: isize, flags: u32, id: usize, item: *const u16) -> i32;
    fn DeleteMenu(menu: isize, u: u32, flags: u32) -> i32;
    fn SetMenu(hwnd: isize, menu: isize) -> i32;
    fn CheckMenuRadioItem(menu: isize, first: u32, last: u32, check: u32, flags: u32) -> i32;
    fn CheckMenuItem(menu: isize, id: u32, flags: u32) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(obj: isize) -> i32;
    fn SelectObject(hdc: isize, obj: isize) -> isize;
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn CreateCompatibleBitmap(hdc: isize, width: i32, height: i32) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn BitBlt(
        dst: isize,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        src: isize,
        src_x: i32,
        src_y: i32,
        rop: u32,
    ) -> i32;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn DrawTextW(hdc: isize, text: *const u16, len: i32, rect: *mut RectI, flags: u32) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_family: u32,
        face: *const u16,
    ) -> isize;
    fn Ellipse(hdc: isize, left: i32, top: i32, right: i32, bottom: i32) -> i32;
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn DragAcceptFiles(hwnd: isize, accept: i32);
    fn DragQueryFileW(hdrop: isize, ifile: u32, buffer: *mut u16, cch: u32) -> u32;
    fn DragFinish(hdrop: isize);
    fn ShellExecuteW(
        hwnd: isize,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

/* ---------------- 状态 ---------------- */

static PARENT: AtomicIsize = AtomicIsize::new(0);
static CANVAS: AtomicIsize = AtomicIsize::new(0);
static BAR: AtomicIsize = AtomicIsize::new(0);

static MAIN_MENU: AtomicIsize = AtomicIsize::new(0);
static LOOP_MENU: AtomicIsize = AtomicIsize::new(0);
static SPEED_MENU: AtomicIsize = AtomicIsize::new(0);
static VIEW_MENU: AtomicIsize = AtomicIsize::new(0);
static VIS_MENU: AtomicIsize = AtomicIsize::new(0);

/// 拖拽状态：0 无，1 进度，2 音量
static DRAG: AtomicU8 = AtomicU8::new(0);
static FULLSCREEN: AtomicU8 = AtomicU8::new(0);
const MODE_VIDEO: u8 = 0;
const MODE_IMAGE: u8 = 1;
const MODE_AUDIO: u8 = 2;
static MEDIA_MODE: AtomicU8 = AtomicU8::new(MODE_VIDEO);
/// 循环模式：0 不循环，1 单文件循环，2 列表循环
static LOOP_MODE: AtomicU8 = AtomicU8::new(0);
static TOPMOST: AtomicU8 = AtomicU8::new(0);
/// 音频模式可视化：0 频谱柱，1 波形图
static VIS_MODE: AtomicU8 = AtomicU8::new(VIS_WAVE);
/// 上一帧是否已播完（用于只触发一次循环动作）
static LAST_ENDED: AtomicU8 = AtomicU8::new(0);
/// 音频波形总览：整首音频的（正峰, 负峰）包络（0~1）及对应任务代号，
/// 代号不一致的旧结果直接丢弃；512 个采样点（内部按 2048 桶统计后每 4 桶取 1），
/// 逐像素连续铺满进度区（不收窄、无缝隙）
const PEAK_BARS: usize = 512;
static PEAK_GEN: AtomicU64 = AtomicU64::new(0);
static PEAKS: Mutex<Option<(u64, Vec<(f32, f32)>)>> = Mutex::new(None);
/// 图片缩放（log2 档位，0 为原始适应窗口）
static ZOOM: Mutex<f64> = Mutex::new(0.0);

#[derive(Clone, Copy)]
struct PlayState {
    pos: f64,
    duration: f64,
    paused: bool,
    ended: bool,
    volume: f64,
    muted: bool,
    speed: f64,
}

static STATE: Mutex<PlayState> = Mutex::new(PlayState {
    pos: 0.0,
    duration: 0.0,
    paused: false,
    ended: false,
    volume: 80.0,
    muted: false,
    speed: 1.0,
});

/// 正在播放的文件，截图时用来确定保存目录和文件名
static VIDEO_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

/// 最近打开的文件历史（仅拖拽和菜单主动打开的文件进入，最新在前，最多 30 条）
static HISTORY: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HIST_MENU: AtomicIsize = AtomicIsize::new(0);

/// 历史记录文件位置：%APPDATA%\FreeMediaPlayer\history.txt（每行一个完整路径）
fn history_file_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("FreeMediaPlayer").join("history.txt"))
}

fn load_history() {
    let Some(path) = history_file_path() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let mut items: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(HISTORY_MAX)
        .map(str::to_string)
        .collect();
    items.dedup();
    if let Ok(mut guard) = HISTORY.lock() {
        *guard = items;
    }
}

fn save_history() {
    let Some(path) = history_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let content = HISTORY
        .lock()
        .map(|guard| guard.join("\n"))
        .unwrap_or_default();
    let _ = std::fs::write(path, content);
}

/// 记录一条最近打开历史并立即刷新「文件 → 最近打开」菜单
fn add_history(path: &Path) {
    let value = path.to_string_lossy().to_string();
    if value.is_empty() {
        return;
    }
    let key = value.to_lowercase();
    if let Ok(mut guard) = HISTORY.lock() {
        guard.retain(|item| item.to_lowercase() != key);
        guard.insert(0, value);
        guard.truncate(HISTORY_MAX);
    }
    save_history();
    rebuild_history_menu();
}

fn history_label(path: &str) -> String {
    const MAX_CHARS: usize = 76;
    let chars: Vec<char> = path.chars().collect();
    let shown = if chars.len() <= MAX_CHARS {
        path.to_string()
    } else {
        let half = MAX_CHARS / 2;
        let head: String = chars[..half].iter().collect();
        let tail: String = chars[chars.len() - half..].iter().collect();
        format!("{head}…{tail}")
    };
    shown.replace('&', "&&")
}

fn rebuild_history_menu() {
    let menu = HIST_MENU.load(Ordering::SeqCst);
    if menu == 0 {
        return;
    }
    let items = HISTORY.lock().map(|guard| guard.clone()).unwrap_or_default();
    unsafe {
        while DeleteMenu(menu, 0, MF_BYPOSITION) != 0 {}
        if items.is_empty() {
            append_item(menu, MF_STRING | MF_GRAYED, 0, "（暂无记录）");
        } else {
            for (index, path) in items.iter().enumerate() {
                append_item(
                    menu,
                    MF_STRING,
                    CMD_HISTORY_BASE + index,
                    &history_label(path),
                );
            }
        }
    }
}

fn open_history(index: usize) {
    let Some(path) = HISTORY
        .lock()
        .ok()
        .and_then(|guard| guard.get(index).cloned())
    else {
        return;
    };
    let file = PathBuf::from(&path);
    if file.is_file() {
        add_history(&file);
        open_path(&file);
    } else {
        if let Ok(mut guard) = HISTORY.lock() {
            guard.retain(|item| *item != path);
        }
        save_history();
        rebuild_history_menu();
        mpv_command(&["show-text", "文件不存在，已从历史记录移除", "2500"]);
    }
}

static SAVED_RECT: Mutex<RectI> = Mutex::new(RectI {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
});

struct Ctx {
    api: mpv::MpvApi,
    handle: usize,
}

unsafe impl Send for Ctx {}

static CTX: Mutex<Option<Ctx>> = Mutex::new(None);

fn with_ctx<R>(f: impl FnOnce(&mpv::MpvApi, *mut c_void) -> R) -> Option<R> {
    let guard = CTX.lock().ok()?;
    let ctx = guard.as_ref()?;
    Some(f(&ctx.api, ctx.handle as *mut c_void))
}

fn mpv_command(args: &[&str]) {
    let owned: Vec<CString> = args.iter().map(|value| cstring(value)).collect();
    let mut raw: Vec<*const c_char> = owned.iter().map(|value| value.as_ptr()).collect();
    raw.push(std::ptr::null());
    with_ctx(|api, handle| unsafe { (api.command)(handle, raw.as_ptr()) });
}

fn mpv_double(name: &str) -> Option<f64> {
    let prop = cstring(name);
    with_ctx(|api, handle| {
        let mut value = 0.0f64;
        let code = unsafe {
            (api.get_property)(
                handle,
                prop.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut value as *mut f64 as *mut c_void,
            )
        };
        if code < 0 {
            None
        } else {
            Some(value)
        }
    })
    .flatten()
}

fn mpv_flag(name: &str) -> Option<bool> {
    let prop = cstring(name);
    with_ctx(|api, handle| {
        let mut value = 0i32;
        let code = unsafe {
            (api.get_property)(
                handle,
                prop.as_ptr(),
                MPV_FORMAT_FLAG,
                &mut value as *mut i32 as *mut c_void,
            )
        };
        if code < 0 {
            None
        } else {
            Some(value != 0)
        }
    })
    .flatten()
}

fn refresh_state() {
    let pos = mpv_double("time-pos").unwrap_or(0.0);
    let duration = mpv_double("duration").unwrap_or(0.0);
    let paused = mpv_flag("pause").unwrap_or(false);
    let ended = mpv_flag("eof-reached").unwrap_or(false);
    let volume = mpv_double("volume").unwrap_or(80.0);
    let muted = mpv_flag("mute").unwrap_or(false);
    let speed = mpv_double("speed").unwrap_or(1.0);
    let drag = DRAG.load(Ordering::SeqCst);
    if let Ok(mut state) = STATE.lock() {
        if drag != 1 {
            state.pos = pos;
        }
        if drag != 2 {
            state.volume = volume;
        }
        state.duration = duration;
        state.paused = paused;
        state.ended = ended;
        state.muted = muted;
        state.speed = speed;
    }
}

fn state_snapshot() -> PlayState {
    STATE.lock().map(|value| *value).unwrap_or(PlayState {
        pos: 0.0,
        duration: 0.0,
        paused: false,
        ended: false,
        volume: 80.0,
        muted: false,
        speed: 1.0,
    })
}

fn invalidate_bar() {
    let bar = BAR.load(Ordering::SeqCst);
    if bar != 0 {
        unsafe {
            InvalidateRect(bar, std::ptr::null(), 0);
        }
    }
}

/* ---------------- 菜单 ---------------- */

unsafe fn append_item(menu: isize, flags: u32, id: usize, text: &str) {
    let text = wide(text);
    AppendMenuW(menu, flags, id, text.as_ptr());
}

unsafe fn append_popup(menu: isize, popup: isize, text: &str) {
    let text = wide(text);
    AppendMenuW(menu, MF_POPUP, popup as usize, text.as_ptr());
}

unsafe fn append_separator(menu: isize) {
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
}

/// 倍速菜单项（菜单里给全一些常用档位，控制条按钮仍循环切换）
const SPEED_MENU_ITEMS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

unsafe fn build_menu() -> isize {
    let main = CreateMenu();

    // 文件
    let file = CreatePopupMenu();
    append_item(file, MF_STRING, CMD_OPEN, "打开文件(&O)...\tCtrl+O");
    let history = CreatePopupMenu();
    append_popup(file, history, "最近打开(&H)");
    HIST_MENU.store(history, Ordering::SeqCst);
    rebuild_history_menu();
    append_item(file, MF_STRING, CMD_OPEN_FOLDER, "打开所在文件夹(&E)");
    append_item(file, MF_STRING, CMD_SHOT, "截图(&S)\tS");
    append_separator(file);
    append_item(file, MF_STRING, CMD_EXIT, "退出(&X)");
    append_popup(main, file, "文件(&F)");

    // 播放
    let play = CreatePopupMenu();
    append_item(play, MF_STRING, CMD_PLAY, "播放 / 暂停\t空格");
    append_item(play, MF_STRING, CMD_PREV, "上一个\tPageUp");
    append_item(play, MF_STRING, CMD_NEXT, "下一个\tPageDown");
    append_separator(play);

    let loop_menu = CreatePopupMenu();
    append_item(loop_menu, MF_STRING, CMD_LOOP_NONE, "不循环");
    append_item(loop_menu, MF_STRING, CMD_LOOP_ONE, "单文件循环");
    append_item(loop_menu, MF_STRING, CMD_LOOP_LIST, "列表循环");
    append_popup(play, loop_menu, "循环模式");
    LOOP_MENU.store(loop_menu, Ordering::SeqCst);

    let speed_menu = CreatePopupMenu();
    for (index, speed) in SPEED_MENU_ITEMS.iter().enumerate() {
        let label = fmt_speed(*speed);
        append_item(speed_menu, MF_STRING, CMD_SPEED_BASE + index, &label);
    }
    append_popup(play, speed_menu, "倍速");
    SPEED_MENU.store(speed_menu, Ordering::SeqCst);
    append_popup(main, play, "播放(&P)");

    // 视图
    let view = CreatePopupMenu();
    append_item(view, MF_STRING, CMD_FULLSCREEN, "全屏\tF");
    append_item(view, MF_STRING, CMD_TOPMOST, "窗口置顶");

    let vis_menu = CreatePopupMenu();
    append_item(vis_menu, MF_STRING, CMD_VIS_SPECTRUM, "频谱柱\tV");
    append_item(vis_menu, MF_STRING, CMD_VIS_WAVE, "波形图\tV");
    append_popup(view, vis_menu, "音乐可视化");
    VIS_MENU.store(vis_menu, Ordering::SeqCst);

    append_popup(main, view, "视图(&V)");
    VIEW_MENU.store(view, Ordering::SeqCst);

    // 帮助
    let help = CreatePopupMenu();
    append_item(help, MF_STRING, CMD_KEYS, "快捷键说明");
    append_item(help, MF_STRING, CMD_ABOUT, "关于(&A)");
    append_popup(main, help, "帮助(&H)");

    MAIN_MENU.store(main, Ordering::SeqCst);
    main
}

unsafe fn update_menu_checks() {
    let loop_menu = LOOP_MENU.load(Ordering::SeqCst);
    if loop_menu != 0 {
        let loop_mode = LOOP_MODE.load(Ordering::SeqCst) as usize;
        CheckMenuRadioItem(
            loop_menu,
            CMD_LOOP_NONE as u32,
            CMD_LOOP_LIST as u32,
            (CMD_LOOP_NONE + loop_mode) as u32,
            MF_BYCOMMAND,
        );
    }
    let speed_menu = SPEED_MENU.load(Ordering::SeqCst);
    if speed_menu != 0 {
        let current = state_snapshot().speed;
        let mut best = 2usize;
        let mut best_diff = f64::MAX;
        for (index, value) in SPEED_MENU_ITEMS.iter().enumerate() {
            let diff = (value - current).abs();
            if diff < best_diff {
                best_diff = diff;
                best = index;
            }
        }
        CheckMenuRadioItem(
            speed_menu,
            (CMD_SPEED_BASE) as u32,
            (CMD_SPEED_BASE + SPEED_MENU_ITEMS.len() - 1) as u32,
            (CMD_SPEED_BASE + best) as u32,
            MF_BYCOMMAND,
        );
    }
    let view_menu = VIEW_MENU.load(Ordering::SeqCst);
    if view_menu != 0 {
        let flags = MF_BYCOMMAND
            | if TOPMOST.load(Ordering::SeqCst) == 1 {
                MF_CHECKED
            } else {
                0
            };
        CheckMenuItem(view_menu, CMD_TOPMOST as u32, flags);
    }
    let vis_menu = VIS_MENU.load(Ordering::SeqCst);
    if vis_menu != 0 {
        let current = if VIS_MODE.load(Ordering::SeqCst) == VIS_WAVE {
            CMD_VIS_WAVE
        } else {
            CMD_VIS_SPECTRUM
        };
        CheckMenuRadioItem(
            vis_menu,
            CMD_VIS_SPECTRUM as u32,
            CMD_VIS_WAVE as u32,
            current as u32,
            MF_BYCOMMAND,
        );
    }
}

/* ---------------- 打开文件 ---------------- */

/// 打开文件路径：按扩展名切到视频 / 图片 / 音频模式
fn open_path(path: &Path) {
    let mode = mode_for(path);
    MEDIA_MODE.store(mode, Ordering::SeqCst);
    LAST_ENDED.store(0, Ordering::SeqCst);
    if let Ok(mut zoom) = ZOOM.lock() {
        *zoom = 0.0;
    }
    if let Ok(mut slot) = VIDEO_PATH.lock() {
        *slot = Some(path.to_path_buf());
    }
    mpv_command(&["set", "video-zoom", "0"]);
    if mode == MODE_AUDIO {
        let graph = vis_graph(VIS_MODE.load(Ordering::SeqCst));
        mpv_command(&["set", "lavfi-complex", &graph]);
        mpv_command(&["set", "keepaspect", "no"]);
    } else {
        mpv_command(&["set", "lavfi-complex", ""]);
        mpv_command(&["set", "keepaspect", "yes"]);
        clear_peaks();
    }
    mpv_command(&["loadfile", &path.to_string_lossy(), "replace"]);
    let parent = PARENT.load(Ordering::SeqCst);
    if parent != 0 {
        let title = wide(&window_title(path));
        unsafe {
            SetWindowTextW(parent, title.as_ptr());
        }
    }
    if mode == MODE_AUDIO {
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default();
        let label = format!("♪ {name}");
        mpv_command(&["show-text", &label, "3000"]);
        start_peaks(path);
    }
    refresh_state();
    invalidate_bar();
}

/// 后台提取整首音频的波形峰值（独立 mpv 实例离线解码，不阻塞当前播放）
fn start_peaks(path: &Path) {
    let generation = PEAK_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut guard) = PEAKS.lock() {
        *guard = None;
    }
    let Some(api) = with_ctx(|api, _| *api) else {
        return;
    };
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let peaks = mpv::dump_peaks(&api, &path, PEAK_BARS, &|| {
            PEAK_GEN.load(Ordering::SeqCst) != generation
        });
        let Some(peaks) = peaks else {
            return;
        };
        if PEAK_GEN.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Ok(mut guard) = PEAKS.lock() {
            *guard = Some((generation, peaks));
        }
        invalidate_bar();
    });
    invalidate_bar();
}

fn clear_peaks() {
    PEAK_GEN.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = PEAKS.lock() {
        *guard = None;
    }
    invalidate_bar();
}

/// 同目录下所有媒体文件（视频 / 音频 / 图片），按文件名排序
fn media_siblings(current: &Path) -> Vec<PathBuf> {
    let Some(dir) = current.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut list: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_media_file(&path))
        .collect();
    list.sort_by_key(|path| {
        path.file_name()
            .map(|value| value.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    list
}

/// 切换到同目录的上一个 / 下一个媒体文件（step = -1 / 1，首尾循环）
fn play_step(step: i32) {
    let current = match VIDEO_PATH.lock() {
        Ok(guard) => guard.clone(),
        Err(_) => None,
    };
    let Some(current) = current else {
        return;
    };
    let siblings = media_siblings(&current);
    if siblings.is_empty() {
        return;
    }
    let target_name = current.file_name().map(|value| value.to_os_string());
    let index = siblings
        .iter()
        .position(|path| path.file_name().map(|value| value.to_os_string()) == target_name)
        .unwrap_or(0) as i32;
    let len = siblings.len() as i32;
    let next = ((index + step) % len + len) % len;
    open_path(&siblings[next as usize]);
}

fn open_containing_folder() {
    let current = match VIDEO_PATH.lock() {
        Ok(guard) => guard.clone(),
        Err(_) => None,
    };
    let Some(current) = current else {
        return;
    };
    let Some(dir) = current.parent() else {
        return;
    };
    let verb = wide("open");
    let path = wide(&dir.to_string_lossy());
    unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
}

fn pick_file(owner: isize) -> Option<PathBuf> {
    // 过滤器：名称\0模式\0……\0\0
    let mut filter: Vec<u16> = Vec::new();
    for part in [
        "媒体文件",
        MEDIA_PATTERN,
        "视频文件",
        VIDEO_PATTERN,
        "音频文件",
        AUDIO_PATTERN,
        "图片文件",
        IMAGE_PATTERN,
        "所有文件",
        "*.*",
        "",
    ] {
        filter.extend(part.encode_utf16());
        filter.push(0);
    }
    let mut buffer = vec![0u16; 1024];
    let title = wide("打开媒体文件");
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: owner,
        h_instance: 0,
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buffer.as_mut_ptr(),
        n_max_file: buffer.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: 0x0008_180C, // EXPLORER | FILEMUSTEXIST | PATHMUSTEXIST | HIDEREADONLY | NOCHANGEDIR
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|value| *value == 0).unwrap_or(0);
    if end == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buffer[..end])))
}

/// 处理拖放进来的文件：字幕直接加载到当前视频，媒体文件则打开
fn handle_drop(hdrop: isize) {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), buf.len() as u32) };
    if len > 0 {
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
        if is_subtitle(&path) && path.is_file() {
            mpv_command(&["sub-add", &path.to_string_lossy()]);
            mpv_command(&["show-text", "已加载字幕", "2000"]);
        } else if path.is_file() {
            add_history(&path);
            open_path(&path);
        }
    }
    unsafe {
        DragFinish(hdrop);
    }
}

/* ---------------- 控制操作 ---------------- */

fn toggle_play() {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
        return;
    }
    let state = state_snapshot();
    if state.ended {
        mpv_command(&["seek", "0", "absolute"]);
        mpv_command(&["set", "pause", "no"]);
    } else {
        mpv_command(&["cycle", "pause"]);
    }
    refresh_state();
    invalidate_bar();
}

fn seek_to(seconds: f64) {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
        return;
    }
    let text = format!("{:.3}", seconds.max(0.0));
    mpv_command(&["seek", &text, "absolute"]);
    if let Ok(mut state) = STATE.lock() {
        state.pos = seconds.max(0.0);
    }
    invalidate_bar();
}

fn seek_relative(delta: f64) {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
        return;
    }
    let state = state_snapshot();
    seek_to((state.pos + delta).min(state.duration.max(0.0)));
}

fn set_volume(value: f64) {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
        return;
    }
    let value = value.clamp(0.0, 100.0);
    let text = format!("{:.0}", value);
    mpv_command(&["set", "volume", &text]);
    // 静音时调音量顺手解除静音，符合常见播放器习惯
    if value > 0.0 && mpv_flag("mute").unwrap_or(false) {
        mpv_command(&["set", "mute", "no"]);
    }
    if let Ok(mut state) = STATE.lock() {
        state.volume = value;
    }
    refresh_state();
    invalidate_bar();
}

fn toggle_mute() {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
        return;
    }
    mpv_command(&["cycle", "mute"]);
    refresh_state();
    invalidate_bar();
}

/// 控制条按钮循环切换的倍速档位
const SPEEDS: [f64; 6] = [1.0, 1.25, 1.5, 2.0, 3.0, 0.5];

fn set_speed(value: f64) {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
        return;
    }
    let text = value.to_string();
    mpv_command(&["set", "speed", text.as_str()]);
    if let Ok(mut state) = STATE.lock() {
        state.speed = value;
    }
    refresh_state();
    invalidate_bar();
    unsafe {
        update_menu_checks();
    }
}

fn cycle_speed() {
    let current = state_snapshot().speed;
    let index = SPEEDS
        .iter()
        .position(|value| (value - current).abs() < 0.01)
        .unwrap_or(0);
    let next = SPEEDS[(index + 1) % SPEEDS.len()];
    set_speed(next);
}

fn set_loop_mode(mode: u8) {
    LOOP_MODE.store(mode.min(2), Ordering::SeqCst);
    unsafe {
        update_menu_checks();
    }
    let label = match mode {
        1 => "循环模式：单文件循环",
        2 => "循环模式：列表循环",
        _ => "循环模式：不循环",
    };
    mpv_command(&["show-text", label, "1500"]);
}

fn cycle_loop_mode() {
    let next = (LOOP_MODE.load(Ordering::SeqCst) + 1) % 3;
    set_loop_mode(next);
}

fn set_vis_mode(mode: u8) {
    let mode = if mode == VIS_WAVE {
        VIS_WAVE
    } else {
        VIS_SPECTRUM
    };
    VIS_MODE.store(mode, Ordering::SeqCst);
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_AUDIO {
        let graph = vis_graph(mode);
        mpv_command(&["set", "lavfi-complex", &graph]);
    }
    unsafe {
        update_menu_checks();
    }
    let label = if mode == VIS_WAVE {
        "音乐可视化：波形图"
    } else {
        "音乐可视化：频谱柱"
    };
    mpv_command(&["show-text", label, "1500"]);
}

fn cycle_vis_mode() {
    let next = if VIS_MODE.load(Ordering::SeqCst) == VIS_WAVE {
        VIS_SPECTRUM
    } else {
        VIS_WAVE
    };
    set_vis_mode(next);
}

fn zoom_value() -> f64 {
    ZOOM.lock().map(|value| *value).unwrap_or(0.0)
}

fn zoom_by(delta: f64) {
    if MEDIA_MODE.load(Ordering::SeqCst) != MODE_IMAGE {
        return;
    }
    let next = (zoom_value() + delta).clamp(-1.0, 3.0);
    if let Ok(mut zoom) = ZOOM.lock() {
        *zoom = next;
    }
    let text = format!("{:.3}", next);
    mpv_command(&["set", "video-zoom", &text]);
    invalidate_bar();
}

fn reset_zoom() {
    if MEDIA_MODE.load(Ordering::SeqCst) != MODE_IMAGE {
        return;
    }
    if let Ok(mut zoom) = ZOOM.lock() {
        *zoom = 0.0;
    }
    mpv_command(&["set", "video-zoom", "0"]);
    invalidate_bar();
}

/// 一键截图：存到文件所在目录，文件名带时间戳；截图后在画面上提示路径
fn take_screenshot() {
    if MEDIA_MODE.load(Ordering::SeqCst) == MODE_AUDIO {
        return;
    }
    let video = match VIDEO_PATH.lock() {
        Ok(guard) => guard.clone(),
        Err(_) => None,
    };
    let Some(video) = video else {
        return;
    };
    let dir = video
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let stem = video
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "视频".to_string());
    let mut now: SystemTime = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut now);
    }
    let name = format!(
        "{stem}_截图_{:04}{:02}{:02}_{:02}{:02}{:02}.png",
        now.year, now.month, now.day, now.hour, now.minute, now.second
    );
    let target = dir.join(&name).to_string_lossy().to_string();
    let code = with_ctx(|api, handle| unsafe {
        let args = [
            cstring("screenshot-to-file"),
            cstring(&target),
            cstring("video"),
        ];
        let mut raw: Vec<*const c_char> = args.iter().map(|value| value.as_ptr()).collect();
        raw.push(std::ptr::null());
        (api.command)(handle, raw.as_ptr())
    })
    .unwrap_or(-1);
    let message = if code < 0 {
        format!("截图失败：{target}")
    } else {
        format!("已保存截图：{name}")
    };
    let owned = cstring(&message);
    mpv_command(&["show-text", owned.to_str().unwrap_or(""), "2500"]);
}

fn toggle_fullscreen() {
    let parent = PARENT.load(Ordering::SeqCst);
    if parent == 0 {
        return;
    }
    unsafe {
        if FULLSCREEN.swap(1, Ordering::SeqCst) == 0 {
            let mut rect = RectI::default();
            GetWindowRect(parent, &mut rect);
            if let Ok(mut saved) = SAVED_RECT.lock() {
                *saved = rect;
            }
            let width = GetSystemMetrics(SM_CXSCREEN);
            let height = GetSystemMetrics(SM_CYSCREEN);
            SetMenu(parent, 0);
            SetWindowLongPtrW(parent, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as isize);
            SetWindowPos(
                parent,
                0,
                0,
                0,
                width,
                height,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        } else {
            FULLSCREEN.store(0, Ordering::SeqCst);
            SetWindowLongPtrW(parent, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE) as isize);
            let saved = SAVED_RECT.lock().map(|value| *value).unwrap_or_default();
            SetWindowPos(
                parent,
                0,
                saved.left,
                saved.top,
                saved.right - saved.left,
                saved.bottom - saved.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let menu = MAIN_MENU.load(Ordering::SeqCst);
            if menu != 0 {
                SetMenu(parent, menu);
            }
        }
    }
}

fn toggle_topmost() {
    let parent = PARENT.load(Ordering::SeqCst);
    if parent == 0 {
        return;
    }
    let next = if TOPMOST.load(Ordering::SeqCst) == 1 { 0 } else { 1 };
    TOPMOST.store(next, Ordering::SeqCst);
    let insert_after = if next == 1 {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    unsafe {
        SetWindowPos(
            parent,
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        update_menu_checks();
    }
}

fn show_keys_help(parent: isize) {
    let text = "快捷键\n\n\
        空格\t播放 / 暂停\n\
        ← / →\t后退 / 前进 5 秒\n\
        ↑ / ↓\t音量 +5 / -5\n\
        M\t静音\n\
        F / 回车\t全屏 / 还原\n\
        Esc\t退出全屏\n\
        PageUp / PageDown\t上一个 / 下一个文件\n\
        L\t切换循环模式（不循环 / 单文件 / 列表）\n\
        V\t切换音乐可视化（频谱柱 / 波形图）\n\
        S\t截图\n\
        Ctrl+O\t打开文件\n\
        0\t还原图片缩放（图片模式滚轮缩放）\n\n\
        支持把视频、音频、图片、字幕文件直接拖进窗口。";
    let body = wide(text);
    let caption = wide("快捷键说明");
    unsafe {
        MessageBoxW(parent, body.as_ptr(), caption.as_ptr(), MB_ICONINFORMATION);
    }
}

fn show_about(parent: isize) {
    let text = format!(
        "极简视频播放器 {}\n\n\
        免费、无广告、无内购的本地视频 / 音频 / 图片播放器。\n\
        内置 libmpv 解码内核（FFmpeg 软解），支持 HEVC / H.265、MKV、\n\
        RMVB 等常见格式；不联网、不上传、不建立账号。\n\n\
        窗口菜单「文件 → 打开文件」或 Ctrl+O、拖拽文件到窗口即可打开。",
        env!("CARGO_PKG_VERSION")
    );
    let body = wide(&text);
    let caption = wide("关于 极简视频播放器");
    unsafe {
        MessageBoxW(parent, body.as_ptr(), caption.as_ptr(), MB_ICONINFORMATION);
    }
}

fn handle_command(hwnd: isize, id: usize) {
    match id {
        CMD_OPEN => {
            if let Some(path) = pick_file(hwnd) {
                add_history(&path);
                open_path(&path);
            }
        }
        CMD_OPEN_FOLDER => open_containing_folder(),
        CMD_SHOT => take_screenshot(),
        CMD_EXIT => {
            unsafe {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        CMD_PLAY => toggle_play(),
        CMD_PREV => play_step(-1),
        CMD_NEXT => play_step(1),
        CMD_LOOP_NONE => set_loop_mode(0),
        CMD_LOOP_ONE => set_loop_mode(1),
        CMD_LOOP_LIST => set_loop_mode(2),
        CMD_FULLSCREEN => toggle_fullscreen(),
        CMD_TOPMOST => toggle_topmost(),
        CMD_VIS_SPECTRUM => set_vis_mode(VIS_SPECTRUM),
        CMD_VIS_WAVE => set_vis_mode(VIS_WAVE),
        CMD_KEYS => show_keys_help(hwnd),
        CMD_ABOUT => show_about(hwnd),
        other if other >= CMD_HISTORY_BASE && other < CMD_HISTORY_BASE + HISTORY_MAX => {
            open_history(other - CMD_HISTORY_BASE);
        }
        other if other >= CMD_SPEED_BASE && other < CMD_SPEED_BASE + SPEED_MENU_ITEMS.len() => {
            let speed = SPEED_MENU_ITEMS[other - CMD_SPEED_BASE];
            set_speed(speed);
        }
        _ => {}
    }
}

/* ---------------- 窗口过程 ---------------- */

unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE if hwnd == PARENT.load(Ordering::SeqCst) => {
            let width = (lparam as usize & 0xFFFF) as i32;
            let height = ((lparam as usize >> 16) & 0xFFFF) as i32;
            let canvas = CANVAS.load(Ordering::SeqCst);
            let bar = BAR.load(Ordering::SeqCst);
            let bar_h = BAR_H.min(height.saturating_sub(80));
            if canvas != 0 {
                SetWindowPos(
                    canvas,
                    0,
                    0,
                    0,
                    width.max(1),
                    (height - bar_h).max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if bar != 0 {
                SetWindowPos(
                    bar,
                    0,
                    0,
                    (height - bar_h).max(0),
                    width.max(1),
                    bar_h.max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(bar, std::ptr::null(), 0);
            }
            0
        }
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            handle_command(hwnd, id);
            0
        }
        WM_DROPFILES => {
            handle_drop(wparam as isize);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            zoom_by(delta as f64 / 120.0 * 0.1);
            0
        }
        WM_TIMER => {
            refresh_state();
            let mode = MEDIA_MODE.load(Ordering::SeqCst);
            if mode == MODE_VIDEO || mode == MODE_AUDIO {
                let state = state_snapshot();
                let ended = state.ended && state.duration > 0.0;
                let was_ended = LAST_ENDED.swap(if ended { 1 } else { 0 }, Ordering::SeqCst) == 1;
                if ended && !was_ended {
                    match LOOP_MODE.load(Ordering::SeqCst) {
                        1 => {
                            mpv_command(&["seek", "0", "absolute"]);
                            mpv_command(&["set", "pause", "no"]);
                        }
                        2 => play_step(1),
                        _ => {}
                    }
                }
            }
            invalidate_bar();
            0
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL) < 0;
            if ctrl && wparam as i32 == 0x4F {
                // Ctrl+O：打开文件
                if let Some(path) = pick_file(hwnd) {
                    add_history(&path);
                    open_path(&path);
                }
                return 0;
            }
            match wparam as i32 {
                0x20 => toggle_play(),                  // 空格：播放/暂停
                0x25 => seek_relative(-5.0),            // ← 后退 5 秒
                0x27 => seek_relative(5.0),             // → 前进 5 秒
                0x26 => set_volume(state_snapshot().volume + 5.0),
                0x28 => set_volume(state_snapshot().volume - 5.0),
                0x21 => play_step(-1),                  // PageUp：上一个
                0x22 => play_step(1),                   // PageDown：下一个
                0x4D => toggle_mute(),                  // M：静音
                0x4C => cycle_loop_mode(),              // L：循环模式
                0x56 => cycle_vis_mode(),               // V：切换音乐可视化
                0x53 => take_screenshot(),              // S：截图
                0x46 | 0x0D => toggle_fullscreen(),     // F / 回车：全屏
                0x30 => reset_zoom(),                   // 0：还原图片缩放
                0x1B => {
                    if FULLSCREEN.load(Ordering::SeqCst) == 1 {
                        toggle_fullscreen();
                    }
                }
                _ => {}
            }
            0
        }
        WM_LBUTTONDOWN
            if hwnd != PARENT.load(Ordering::SeqCst) && hwnd != BAR.load(Ordering::SeqCst) =>
        {
            // 点击画面：播放/暂停（图片模式不响应）
            toggle_play();
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, 0);
            PostQuitMessage(0);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

struct BarLayout {
    play: RectI,
    time: RectI,
    volume: RectI,
    seek: RectI,
    mute: RectI,
    speed: RectI,
    shot: RectI,
    fullscreen: RectI,
}

fn bar_layout(width: i32, height: i32) -> BarLayout {
    let center = height / 2;
    let top = center - BTN / 2;
    let play = RectI {
        left: PAD,
        top,
        right: PAD + BTN,
        bottom: top + BTN,
    };
    let time = RectI {
        left: play.right + 12,
        right: play.right + 132,
        top: center - 10,
        bottom: center + 10,
    };
    let fullscreen = RectI {
        left: width - PAD - BTN,
        top,
        right: width - PAD,
        bottom: top + BTN,
    };
    let volume = RectI {
        left: fullscreen.left - 16 - 84,
        right: fullscreen.left - 16,
        top: center - 3,
        bottom: center + 3,
    };
    let mute = RectI {
        left: volume.left - 8 - BTN,
        top,
        right: volume.left - 8,
        bottom: top + BTN,
    };
    // 倍速按钮比图标按钮宽，要放下 "1.25x" 这样的文字
    let speed = RectI {
        left: mute.left - 6 - 44,
        top,
        right: mute.left - 6,
        bottom: top + BTN,
    };
    let shot = RectI {
        left: speed.left - 6 - BTN,
        top,
        right: speed.left - 6,
        bottom: top + BTN,
    };
    let seek_left = time.right + 20;
    let seek_right = (shot.left - 20).max(seek_left + 40);
    let seek = RectI {
        left: seek_left,
        top: center - 3,
        bottom: center + 3,
        right: seek_right,
    };
    BarLayout {
        play,
        time,
        volume,
        seek,
        mute,
        speed,
        shot,
        fullscreen,
    }
}

fn contains(rect: &RectI, x: i32, y: i32) -> bool {
    x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom
}

fn ratio_of(rect: &RectI, x: i32) -> f64 {
    let span = (rect.right - rect.left).max(1) as f64;
    (((x - rect.left) as f64) / span).clamp(0.0, 1.0)
}

/* ---------------- 绘制 ---------------- */

fn fill(hdc: isize, rect: &RectI, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(hdc, rect, brush);
        DeleteObject(brush);
    }
}

fn draw_text(hdc: isize, text: &str, rect: &mut RectI, size: i32, color: u32, icon: bool) {
    unsafe {
        let face = wide(if icon { "Segoe MDL2 Assets" } else { "Microsoft YaHei UI" });
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        );
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        SetBkMode(hdc, 1);
        let text = wide(text);
        DrawTextW(
            hdc,
            text.as_ptr(),
            -1,
            rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        DeleteObject(font);
    }
}

fn draw_knob(hdc: isize, rect: &RectI, ratio: f64) {
    let ratio = ratio.clamp(0.0, 1.0);
    let width = rect.right - rect.left;
    let center_y = (rect.top + rect.bottom) / 2;
    let center_x = rect.left + (width as f64 * ratio) as i32;
    let radius = 5;
    unsafe {
        let brush = CreateSolidBrush(COL_KNOB);
        let old = SelectObject(hdc, brush);
        Ellipse(
            hdc,
            center_x - radius,
            center_y - radius,
            center_x + radius,
            center_y + radius,
        );
        SelectObject(hdc, old);
        DeleteObject(brush);
    }
}

fn draw_track(hdc: isize, rect: &RectI, ratio: f64, dim: bool) {
    let ratio = ratio.clamp(0.0, 1.0);
    fill(hdc, rect, COL_TRACK);
    let width = rect.right - rect.left;
    let mut done = *rect;
    done.right = rect.left + (width as f64 * ratio) as i32;
    fill(hdc, &done, if dim { COL_TRACK } else { COL_ACCENT });
    draw_knob(hdc, rect, ratio);
}

/// 音频模式进度区：绘制整首音频的波形总览，逐像素连续铺满整个进度区（不收窄、无缝隙）；
/// 上/下包络分别按正峰、负峰绘制，已播放部分用强调色、未播放部分用灰色
fn draw_wave_overview(hdc: isize, rect: &RectI, peaks: &[(f32, f32)], ratio: f64) {
    if peaks.is_empty() {
        return;
    }
    let ratio = ratio.clamp(0.0, 1.0);
    let width = (rect.right - rect.left).max(1) as usize;
    let half = ((rect.bottom - rect.top).max(1) as f64) / 2.0;
    let split = rect.left + (width as f64 * ratio).round() as i32;
    let center = (rect.top + rect.bottom) / 2;
    let count = peaks.len() as f64;
    for pixel in 0..width {
        let x = rect.left + pixel as i32;
        let start = ((pixel as f64 * count / width as f64) as usize).min(peaks.len() - 1);
        let end = ((((pixel + 1) as f64 * count / width as f64).ceil() as usize)
            .max(start + 1))
        .min(peaks.len());
        let mut up = 0f32;
        let mut down = 0f32;
        for (peak_up, peak_down) in &peaks[start..end] {
            up = up.max(*peak_up);
            down = down.max(*peak_down);
        }
        let up_px = (up as f64 * half).round() as i32;
        let down_px = (down as f64 * half).round() as i32;
        let top = center - up_px;
        let bottom = (center + down_px).max(top + 1);
        let column = RectI {
            left: x,
            top,
            right: x + 1,
            bottom,
        };
        fill(hdc, &column, if x <= split { COL_ACCENT } else { COL_WAVE });
    }
    draw_knob(hdc, rect, ratio);
}

fn fmt_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0:00".to_string();
    }
    let total = seconds as i64;
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// 倍速文案：1.00 → "1.0x"，1.50 → "1.5x"，1.25 → "1.25x"
fn fmt_speed(speed: f64) -> String {
    let text = format!("{:.2}", speed);
    let text = text.strip_suffix('0').unwrap_or(&text);
    format!("{text}x")
}

unsafe fn paint_bar(hwnd: isize) {
    let mut ps: PaintStruct = std::mem::zeroed();
    let screen = BeginPaint(hwnd, &mut ps);
    let mut client = RectI::default();
    GetClientRect(hwnd, &mut client);
    let width = client.right.max(1);
    let height = client.bottom.max(1);

    // 双缓冲：先画到内存位图，再一次性贴到屏幕，避免重绘时（尤其波形总览）闪烁
    let mem = CreateCompatibleDC(screen);
    let bitmap = CreateCompatibleBitmap(screen, width, height);
    let old = SelectObject(mem, bitmap);
    paint_bar_content(mem, width, height);
    BitBlt(screen, 0, 0, width, height, mem, 0, 0, 0x00CC_0020);
    SelectObject(mem, old);
    DeleteObject(bitmap);
    DeleteDC(mem);

    EndPaint(hwnd, &ps);
}

unsafe fn paint_bar_content(hdc: isize, width: i32, height: i32) {
    let client = RectI {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };

    fill(hdc, &client, COL_BAR);
    fill(
        hdc,
        &RectI {
            left: 0,
            top: 0,
            right: width,
            bottom: 1,
        },
        COL_LINE,
    );

    let layout = bar_layout(width, height);
    let center = height / 2;
    let mode = MEDIA_MODE.load(Ordering::SeqCst);

    if mode == MODE_IMAGE {
        // 图片模式：只保留提示文字、截图与全屏按钮
        let percent = 2f64.powf(zoom_value()) * 100.0;
        let mut hint = RectI {
            left: PAD,
            top: center - 10,
            right: layout.speed.left - 12,
            bottom: center + 10,
        };
        draw_text(
            hdc,
            &format!("图片 · 缩放 {percent:.0}%（滚轮缩放 · 0 还原 · PageUp/PageDown 切换）"),
            &mut hint,
            13,
            COL_TEXT,
            false,
        );
        let mut shot = layout.shot;
        draw_text(hdc, "\u{e722}", &mut shot, 18, COL_ICON, true);
        let mut fullscreen = layout.fullscreen;
        draw_text(hdc, "\u{e740}", &mut fullscreen, 18, COL_ICON, true);
        return;
    }

    let state = state_snapshot();

    let mut play = layout.play;
    let glyph = if state.paused || state.ended {
        "\u{e768}"
    } else {
        "\u{e769}"
    };
    draw_text(hdc, glyph, &mut play, 22, COL_ICON, true);

    let mut time = layout.time;
    let current = if state.ended {
        state.duration
    } else {
        state.pos
    };
    draw_text(
        hdc,
        &format!("{} / {}", fmt_time(current), fmt_time(state.duration)),
        &mut time,
        13,
        COL_TEXT,
        false,
    );

    let mut fullscreen = layout.fullscreen;
    draw_text(hdc, "\u{e740}", &mut fullscreen, 18, COL_ICON, true);

    let volume_ratio = if state.muted { 0.0 } else { state.volume / 100.0 };
    draw_track(hdc, &layout.volume, volume_ratio, state.muted);

    let mut mute = layout.mute;
    let mute_glyph = if state.muted { "\u{e74f}" } else { "\u{e767}" };
    draw_text(
        hdc,
        mute_glyph,
        &mut mute,
        18,
        if state.muted { COL_ACCENT } else { COL_ICON },
        true,
    );

    // 倍速：非 1 倍速时用强调色提示
    let mut speed = layout.speed;
    let normal = (state.speed - 1.0).abs() < 0.01;
    draw_text(
        hdc,
        &fmt_speed(state.speed),
        &mut speed,
        13,
        if normal { COL_TEXT } else { COL_ACCENT },
        false,
    );

    // 音频模式不显示截图按钮
    if mode != MODE_AUDIO {
        let mut shot = layout.shot;
        draw_text(hdc, "\u{e722}", &mut shot, 18, COL_ICON, true);
    }

    let ratio = if state.duration > 0.0 {
        current / state.duration
    } else {
        0.0
    };
    let peaks = if mode == MODE_AUDIO {
        PEAKS.lock().ok().and_then(|guard| {
            guard
                .as_ref()
                .filter(|(generation, _)| *generation == PEAK_GEN.load(Ordering::SeqCst))
                .map(|(_, peaks)| peaks.clone())
        })
    } else {
        None
    };
    if let Some(peaks) = peaks {
        let wave = RectI {
            left: layout.seek.left,
            right: layout.seek.right,
            top: center - 20,
            bottom: center + 20,
        };
        draw_wave_overview(hdc, &wave, &peaks, ratio);
    } else {
        draw_track(hdc, &layout.seek, ratio, false);
    }
}

unsafe extern "system" fn bar_proc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_bar(hwnd);
            0
        }
        WM_DROPFILES => {
            handle_drop(wparam as isize);
            0
        }
        WM_LBUTTONDOWN => {
            // 点过控制条后把焦点交还主窗口，键盘快捷键才继续有效
            let parent = PARENT.load(Ordering::SeqCst);
            if parent != 0 {
                SetFocus(parent);
            }
            let x = (lparam as usize & 0xFFFF) as i16 as i32;
            let y = ((lparam as usize >> 16) & 0xFFFF) as i16 as i32;
            let mut client = RectI::default();
            GetClientRect(hwnd, &mut client);
            let layout = bar_layout(client.right.max(1), client.bottom.max(1));
            if contains(&layout.fullscreen, x, y) {
                toggle_fullscreen();
                return 0;
            }
            if contains(&layout.shot, x, y) {
                take_screenshot();
                return 0;
            }
            if MEDIA_MODE.load(Ordering::SeqCst) == MODE_IMAGE {
                return 0;
            }
            let expand = |rect: &RectI| RectI {
                left: rect.left - 6,
                right: rect.right + 6,
                top: rect.top - 10,
                bottom: rect.bottom + 10,
            };
            if contains(&layout.play, x, y) {
                toggle_play();
            } else if contains(&layout.mute, x, y) {
                toggle_mute();
            } else if contains(&layout.speed, x, y) {
                cycle_speed();
            } else if contains(&expand(&layout.volume), x, y) {
                DRAG.store(2, Ordering::SeqCst);
                SetCapture(hwnd);
                set_volume(ratio_of(&layout.volume, x) * 100.0);
            } else if contains(&expand(&layout.seek), x, y)
                || (MEDIA_MODE.load(Ordering::SeqCst) == MODE_AUDIO
                    && x >= layout.seek.left - 6
                    && x <= layout.seek.right + 6)
            {
                DRAG.store(1, Ordering::SeqCst);
                SetCapture(hwnd);
                let state = state_snapshot();
                seek_to(ratio_of(&layout.seek, x) * state.duration);
            }
            0
        }
        WM_MOUSEMOVE => {
            let drag = DRAG.load(Ordering::SeqCst);
            if drag != 0 {
                let x = (lparam as usize & 0xFFFF) as i16 as i32;
                let mut client = RectI::default();
                GetClientRect(hwnd, &mut client);
                let layout = bar_layout(client.right.max(1), client.bottom.max(1));
                if drag == 1 {
                    let state = state_snapshot();
                    seek_to(ratio_of(&layout.seek, x) * state.duration);
                } else {
                    set_volume(ratio_of(&layout.volume, x) * 100.0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if DRAG.swap(0, Ordering::SeqCst) != 0 {
                ReleaseCapture();
                refresh_state();
                invalidate_bar();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/* ---------------- 主流程 ---------------- */

fn main() {
    unsafe {
        SetProcessDPIAware();
    }
    let arg = std::env::args_os().nth(1).map(PathBuf::from);
    let Some(dll) = mpv::find_library() else {
        fail("缺少内置播放组件 libmpv-2.dll，请重新安装完整版本。");
        std::process::exit(3);
    };
    if let Err(error) = run(&dll, arg) {
        fail(&format!("播放失败：{error}"));
        std::process::exit(1);
    }
}

fn fail(message: &str) {
    let text = wide(message);
    let caption = wide("极简视频播放器");
    unsafe {
        MessageBoxW(0, text.as_ptr(), caption.as_ptr(), MB_ICONERROR);
    }
}

fn register_class(
    name: &str,
    proc_ptr: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    icon: isize,
    instance: isize,
) -> Vec<u16> {
    let class_name = wide(name);
    let class = WndClassW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfn_wnd_proc: Some(proc_ptr),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: instance,
        h_icon: icon,
        h_cursor: unsafe { LoadCursorW(0, IDC_ARROW as *const u16) },
        hbr_background: unsafe { GetSysColorBrush(0) },
        lpsz_menu_name: std::ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
    };
    unsafe {
        RegisterClassW(&class);
    }
    class_name
}

fn shutdown(handle: *mut c_void, terminate: unsafe extern "C" fn(*mut c_void), hwnd: isize) {
    if let Ok(mut slot) = CTX.lock() {
        *slot = None;
    }
    unsafe {
        (terminate)(handle);
        CANVAS.store(0, Ordering::SeqCst);
        BAR.store(0, Ordering::SeqCst);
        PARENT.store(0, Ordering::SeqCst);
        DestroyWindow(hwnd);
    }
}

fn run(dll: &Path, initial: Option<PathBuf>) -> Result<(), String> {
    unsafe {
        let api = mpv::load_api(dll)?;
        let instance = GetModuleHandleW(std::ptr::null());
        let mut icon = LoadIconW(instance, 1 as *const u16);
        if icon == 0 {
            icon = LoadIconW(0, IDI_APPLICATION as *const u16);
        }
        let class_name = register_class(CLASS_MAIN, wnd_proc, icon, instance);
        let bar_name = register_class(CLASS_BAR, bar_proc, 0, instance);

        load_history();
        let menu = build_menu();

        // 默认 1280x720 的画面区 + 底部控制条，居中显示（含菜单栏）
        let mut frame = RectI {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720 + BAR_H,
        };
        AdjustWindowRect(&mut frame, WS_OVERLAPPEDWINDOW, 1);
        let width = frame.right - frame.left;
        let height = frame.bottom - frame.top;
        let x = ((GetSystemMetrics(SM_CXSCREEN) - width) / 2).max(0);
        let y = ((GetSystemMetrics(SM_CYSCREEN) - height) / 2).max(0);
        let title = wide("极简视频播放器");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            width,
            height,
            0,
            menu,
            instance,
            std::ptr::null_mut(),
        );
        if hwnd == 0 {
            return Err("无法创建播放窗口".to_string());
        }
        PARENT.store(hwnd, Ordering::SeqCst);
        if icon != 0 {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icon);
        }
        update_menu_checks();

        let mut client = RectI::default();
        GetClientRect(hwnd, &mut client);
        let client_width = (client.right - client.left).max(1);
        let client_height = (client.bottom - client.top).max(1);
        let canvas_height = (client_height - BAR_H).max(1);

        let empty = wide("");
        let canvas = CreateWindowExW(
            0,
            class_name.as_ptr(),
            empty.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            client_width,
            canvas_height,
            hwnd,
            0,
            instance,
            std::ptr::null_mut(),
        );
        let bar = CreateWindowExW(
            0,
            bar_name.as_ptr(),
            empty.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            0,
            canvas_height,
            client_width,
            BAR_H,
            hwnd,
            0,
            instance,
            std::ptr::null_mut(),
        );
        if canvas == 0 || bar == 0 {
            DestroyWindow(hwnd);
            return Err("无法创建播放器界面".to_string());
        }
        CANVAS.store(canvas, Ordering::SeqCst);
        BAR.store(bar, Ordering::SeqCst);

        ShowWindow(hwnd, SW_SHOW);
        ShowWindow(canvas, SW_SHOW);
        ShowWindow(bar, SW_SHOW);
        // 主窗口与画面、控制条都接受拖放
        DragAcceptFiles(hwnd, 1);
        DragAcceptFiles(canvas, 1);
        DragAcceptFiles(bar, 1);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);

        let handle = (api.create)();
        if handle.is_null() {
            DestroyWindow(hwnd);
            return Err("mpv 初始化失败".to_string());
        }
        let set_option = |name: &str, value: &str| {
            let n = cstring(name);
            let v = cstring(value);
            (api.set_option_string)(handle, n.as_ptr(), v.as_ptr());
        };
        set_option("wid", &canvas.to_string());
        set_option("config", "no"); // 不读用户自己的 mpv.conf，行为可预期
        set_option("vo", "gpu,gdi");
        set_option("hwdec", "auto-safe");
        set_option("keep-open", "yes"); // 播完停在最后一帧，不黑屏
        set_option("force-window", "yes"); // 音频也在画布上显示（可显示 OSD 标题）
        set_option("image-display-duration", "inf"); // 打开图片时一直显示
        set_option("osc", "no"); // 控制条自己画，不用 mpv 的 OSC
        set_option("osd-level", "1");
        set_option("terminal", "no");
        set_option("volume", "80");
        set_option("sub-auto", "exact"); // 自动加载同名字幕
        set_option("audio-client-name", "FreeMediaPlayer");
        set_option("input-default-bindings", "no");
        set_option("input-vo-keyboard", "no");

        let code = (api.initialize)(handle);
        if code < 0 {
            let message = (api.error_string)(code);
            let text = std::ffi::CStr::from_ptr(message)
                .to_string_lossy()
                .to_string();
            (api.terminate_destroy)(handle);
            DestroyWindow(hwnd);
            return Err(format!("mpv 初始化失败：{text}"));
        }

        // 提前取走销毁函数指针，因为 api 会被移动进全局 Ctx
        let terminate = api.terminate_destroy;
        if let Ok(mut slot) = CTX.lock() {
            *slot = Some(Ctx {
                api,
                handle: handle as usize,
            });
        }

        // 启动时不强制选择文件：没有命令行参数时直接显示空白窗口，
        // 之后可通过菜单 / Ctrl+O 或拖拽文件打开；仅当命令行传入的路径无效时报错
        let chosen = match initial {
            Some(path) if path.is_file() => Some(path),
            Some(path) => {
                shutdown(handle, terminate, hwnd);
                return Err(format!("文件不存在或无法读取：{}", path.display()));
            }
            None => None,
        };
        if let Some(chosen) = chosen {
            open_path(&chosen);
        }
        SetTimer(hwnd, 1, 200, std::ptr::null());
        refresh_state();
        update_menu_checks();

        let mut message: Msg = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result <= 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        shutdown(handle, terminate, hwnd);
        Ok(())
    }
}

fn window_title(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "极简视频播放器".to_string());
    format!("{name} — 极简视频播放器")
}
