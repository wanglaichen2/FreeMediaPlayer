//! libmpv 动态加载与 FFI（只保留独立播放器需要的部分）。
//!
//! 解码与渲染全部交给 libmpv（自带 FFmpeg 软解），本文件只负责按需加载
//! 程序目录下的 libmpv-2.dll 并取出几个用到的 C 函数指针。

use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};

pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_DOUBLE: c_int = 5;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_END_FILE: c_int = 7;

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

#[derive(Clone, Copy)]
pub struct MpvApi {
    pub create: unsafe extern "C" fn() -> *mut c_void,
    pub set_option_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub command: unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int,
    pub get_property: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub wait_event: unsafe extern "C" fn(*mut c_void, f64) -> *mut MpvEvent,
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
        wait_event: std::mem::transmute(sym("mpv_wait_event")?),
        terminate_destroy: std::mem::transmute(sym("mpv_terminate_destroy")?),
        error_string: std::mem::transmute(sym("mpv_error_string")?),
    })
}

/// 用独立的无界面 mpv 实例把音频最快速度解码成 32kHz 单声道 float PCM
/// （ao=pcm + untimed），再按桶统计整首音频的正/负峰值包络（返回 (正峰, 负峰)），
/// 用于控制条里的精细波形总览（类似 GoldWave 的原始波形外观）。
/// 被取消（cancelled 返回 true）或失败时返回 None；临时 PCM 文件会自动清理。
pub fn dump_peaks(
    api: &MpvApi,
    input: &Path,
    buckets: usize,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<(f32, f32)>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if buckets == 0 || cancelled() {
        return None;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pcm_path = std::env::temp_dir().join(format!(
        "free-media-player-peaks-{}-{}.pcm",
        std::process::id(),
        seq
    ));
    let result = unsafe { dump_pcm(api, input, &pcm_path, cancelled) }
        .and_then(|()| compute_peaks(&pcm_path, buckets));
    let _ = std::fs::remove_file(&pcm_path);
    if cancelled() {
        None
    } else {
        result
    }
}

unsafe fn dump_pcm(
    api: &MpvApi,
    input: &Path,
    pcm_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Option<()> {
    let mpv = (api.create)();
    if mpv.is_null() {
        return None;
    }
    let set = |key: &str, value: &str| {
        let key = cstring(key);
        let value = cstring(value);
        (api.set_option_string)(mpv, key.as_ptr(), value.as_ptr());
    };
    set("config", "no");
    set("terminal", "no");
    set("vo", "null");
    set("ao", "pcm");
    set("ao-pcm-file", &pcm_path.to_string_lossy());
    set("ao-pcm-waveheader", "no");
    set("audio-samplerate", "32000");
    set("audio-channels", "mono");
    // 统一强制 float 输出：既避免按整数格式误读，也避免转 s16 时削波丢失峰值动态
    set("audio-format", "float");
    set("untimed", "yes");
    set("audio-display", "no");
    set("keep-open", "no");
    set("pause", "no");
    set("volume", "100");
    set("mute", "no");
    if (api.initialize)(mpv) < 0 {
        (api.terminate_destroy)(mpv);
        return None;
    }
    let command = cstring("loadfile");
    let path = cstring(&input.to_string_lossy());
    let args = [command.as_ptr(), path.as_ptr(), std::ptr::null()];
    if (api.command)(mpv, args.as_ptr()) < 0 {
        (api.terminate_destroy)(mpv);
        return None;
    }
    let mut finished = false;
    loop {
        if cancelled() {
            break;
        }
        let event = (api.wait_event)(mpv, 0.08);
        if event.is_null() {
            continue;
        }
        let id = (*event).event_id;
        if id == MPV_EVENT_END_FILE {
            finished = (*event).error >= 0;
            break;
        }
        if id == MPV_EVENT_SHUTDOWN {
            break;
        }
    }
    (api.terminate_destroy)(mpv);
    if finished && !cancelled() {
        Some(())
    } else {
        None
    }
}

fn compute_peaks(pcm_path: &Path, buckets: usize) -> Option<Vec<(f32, f32)>> {
    let bytes = std::fs::read(pcm_path).ok()?;
    // ao=pcm 输出已被强制为 float32 单声道 32000Hz
    let frames = bytes.len() / 4;
    if frames == 0 {
        return None;
    }
    // 内部按 4 倍桶统计峰值，再每 4 桶取 1 输出（采样点降为 1/4，保持细度不拉长单个波）
    let raw_buckets = buckets * 4;
    let mut peaks = vec![(0f32, 0f32); raw_buckets];
    for frame in 0..frames {
        let base = frame * 4;
        let sample = f32::from_le_bytes([
            bytes[base],
            bytes[base + 1],
            bytes[base + 2],
            bytes[base + 3],
        ]);
        let bucket = frame * raw_buckets / frames;
        let peak = &mut peaks[bucket];
        if sample > peak.0 {
            peak.0 = sample;
        } else if sample < 0.0 && -sample > peak.1 {
            peak.1 = -sample;
        }
    }
    let maximum = peaks
        .iter()
        .map(|(up, down)| up.max(*down))
        .fold(0.0f32, f32::max)
        .max(0.001);
    Some(
        peaks
            .into_iter()
            .step_by(4)
            .map(|(up, down)| {
                (
                    (up / maximum).max(0.012),
                    (down / maximum).max(0.012),
                )
            })
            .collect(),
    )
}
