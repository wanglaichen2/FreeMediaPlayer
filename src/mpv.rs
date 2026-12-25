//! libmpv 动态加载与 FFI（只保留独立播放器需要的部分）。
//!
//! 解码与渲染全部交给 libmpv（自带 FFmpeg 软解），本文件只负责按需加载
//! 程序目录下的 libmpv-2.dll 并取出几个用到的 C 函数指针。

use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};

pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

pub struct MpvApi {
    pub create: unsafe extern "C" fn() -> *mut c_void,
    pub set_option_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub command: unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int,
    pub get_property: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(*mut c_void),
    pub error_string: unsafe extern "C" fn(c_int) -> *const c_char,
}

/// 把 Rust 字符串转成以 0 结尾的 UTF-16 宽字符串
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn cstring(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// 找到 libmpv-2.dll：环境变量 → 程序目录 → 程序目录 resources → 开发目录。
pub fn find_library() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("FREEMEDIAPLAYER_LIBMPV") {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("libmpv-2.dll"));
            candidates.push(dir.join("resources").join("libmpv-2.dll"));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("libmpv-2.dll"),
    );
    candidates.into_iter().find(|path| path.is_file())
}

pub unsafe fn load_api(dll: &Path) -> Result<MpvApi, String> {
    let name = wide(&dll.to_string_lossy());
    let module = LoadLibraryW(name.as_ptr());
    if module == 0 {
        return Err(format!("无法加载 {}", dll.display()));
    }
    let sym = |name: &str| -> Result<*const c_void, String> {
        let mut raw = name.as_bytes().to_vec();
        raw.push(0);
        let ptr = GetProcAddress(module, raw.as_ptr());
        if ptr.is_null() {
            Err(format!("libmpv 缺少符号 {name}"))
        } else {
            Ok(ptr)
        }
    };
    Ok(MpvApi {
        create: std::mem::transmute::<*const c_void, unsafe extern "C" fn() -> *mut c_void>(
            sym("mpv_create")?,
        ),
        set_option_string: std::mem::transmute(sym("mpv_set_option_string")?),
        initialize: std::mem::transmute(sym("mpv_initialize")?),
        command: std::mem::transmute(sym("mpv_command")?),
        get_property: std::mem::transmute(sym("mpv_get_property")?),
        terminate_destroy: std::mem::transmute(sym("mpv_terminate_destroy")?),
        error_string: std::mem::transmute(sym("mpv_error_string")?),
    })
}
