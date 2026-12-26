//! Host-embedding callbacks for linking truekeys into a native-renderer host
//! (instead of loading it as a standalone/stand-in DLL beside the game).
//!
//! When a host calls [`set`] before starting truekeys:
//! - config, status, and log files live in [`HostConfig::config_dir`] rather than next to the game exe;
//! - mouse, wheel, cursor confinement, and keys pause while [`HostConfig::held_out`] returns `true`
//!   (e.g. while the host's overlay or settings menu is open);
//! - log lines are forwarded to [`HostConfig::log`];
//! - optional [`CameraHooks`] receive camera look/delta telemetry (e.g. for frame prediction);
//! - optional [`HostConfig::icon_library`] supplies `input_icons_truekeys.gfx` from memory;
//! - [`HostConfig::dev_hotkeys`] controls whether F8/F11 dump keys are active.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

use crate::lock::Lock;

/// Optional camera telemetry callbacks for a host that predicts or tracks camera turns.
pub struct CameraHooks {
    /// The game's look function ran on `block` at engine time `engine_ms`.
    pub looked: fn(usize, u32),
    /// Raw mouse counts `(dx, dy)` consumed by the camera (right, down).
    pub counts: fn(i32, i32),
    /// Radians per count currently applied by the camera (`[heading_right, pitch_up]`).
    pub taken: fn([f32; 2]),
    /// Pending mouse counts were dropped (e.g. pause, cutscene, menu, or host overlay).
    pub dropped: fn(),
}

/// Configuration supplied by a native-renderer host before calling `truekeys_runtime::start_embedded`.
pub struct HostConfig {
    /// Directory for `truekeys.ini`, status, and log files (UTF-16, ending with `\` or `/`).
    pub config_dir: Vec<u16>,
    /// Returns `true` while a host overlay/panel owns keyboard, mouse, wheel, and cursor.
    pub held_out: fn() -> bool,
    /// Receives formatted log lines (without a trailing newline).
    pub log: fn(&str),
    /// Optional camera telemetry callbacks.
    pub camera: Option<&'static CameraHooks>,
    /// Optional embedded `input_icons_truekeys.gfx` bytes.
    pub icon_library: Option<&'static [u8]>,
    /// Whether F8/F11 development dump hotkeys are enabled.
    pub dev_hotkeys: bool,
}

static CONFIGURED: AtomicBool = AtomicBool::new(false);
static CONFIG_DIR: Lock<Option<Vec<u16>>> = Lock::new(None);
static HELD_OUT: AtomicUsize = AtomicUsize::new(0);
static LOG: AtomicUsize = AtomicUsize::new(0);
static CAMERA: AtomicPtr<CameraHooks> = AtomicPtr::new(core::ptr::null_mut());
static ICON_LIB: Lock<Option<&'static [u8]>> = Lock::new(None);
static DEV_HOTKEYS: AtomicBool = AtomicBool::new(true);

/// Installs the host callbacks. Call once before starting truekeys.
pub fn set(config: HostConfig) {
    *CONFIG_DIR.lock() = Some(config.config_dir);
    HELD_OUT.store(config.held_out as usize, Ordering::Release);
    LOG.store(config.log as usize, Ordering::Release);
    let cam = config.camera.map_or(core::ptr::null_mut(), |c| core::ptr::from_ref(c).cast_mut());
    CAMERA.store(cam, Ordering::Release);
    *ICON_LIB.lock() = config.icon_library;
    DEV_HOTKEYS.store(config.dev_hotkeys, Ordering::Release);
    CONFIGURED.store(true, Ordering::Release);
}

/// Returns `true` when truekeys is running embedded in a host.
pub fn is_embedded() -> bool {
    cfg!(feature = "embedded") || CONFIGURED.load(Ordering::Acquire)
}

/// The host-provided config/log directory, if set (trailing separator included).
pub fn config_dir() -> Option<Vec<u16>> {
    CONFIG_DIR.lock().clone()
}

/// Returns `true` while a host overlay/panel owns input and the cursor.
pub fn held_out() -> bool {
    let f = HELD_OUT.load(Ordering::Acquire);
    if f == 0 {
        return false;
    }
    // SAFETY: `HELD_OUT` is only ever written with a `fn() -> bool` in [`set`].
    let held: fn() -> bool = unsafe { core::mem::transmute(f) };
    held()
}

/// Forwards a log line to the host callback, if one was registered.
pub fn log_line(line: &str) {
    let f = LOG.load(Ordering::Acquire);
    if f == 0 {
        return;
    }
    // SAFETY: `LOG` is only ever written with a `fn(&str)` in [`set`].
    let log: fn(&str) = unsafe { core::mem::transmute(f) };
    log(line.trim_end_matches(['\r', '\n']));
}

/// Returns the host's camera telemetry callbacks, if registered.
pub fn camera() -> Option<&'static CameraHooks> {
    // SAFETY: null, or a `&'static CameraHooks` passed to [`set`].
    unsafe { CAMERA.load(Ordering::Acquire).as_ref() }
}

/// Returns the host-embedded `input_icons_truekeys.gfx` bytes, if provided.
pub fn icon_library() -> Option<&'static [u8]> {
    *ICON_LIB.lock()
}

/// Returns whether F8/F11 development dump hotkeys are enabled (default `true` standalone).
pub fn dev_hotkeys() -> bool {
    DEV_HOTKEYS.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_then_set_installs_host_callbacks() {
        // Standalone defaults apply before `set`.
        assert!(!held_out());
        assert!(camera().is_none());
        assert!(dev_hotkeys());
        assert!(icon_library().is_none());

        static OPEN: AtomicBool = AtomicBool::new(false);
        static LINES: AtomicUsize = AtomicUsize::new(0);
        static LOOKED: AtomicUsize = AtomicUsize::new(0);
        static ICON: [u8; 3] = *b"GFX";
        static CAM: CameraHooks = CameraHooks {
            looked: |_, _| {
                LOOKED.fetch_add(1, Ordering::Relaxed);
            },
            counts: |_, _| {},
            taken: |_| {},
            dropped: || {},
        };

        fn is_open() -> bool {
            OPEN.load(Ordering::Relaxed)
        }
        fn on_log(line: &str) {
            assert_eq!(line, "hello");
            LINES.fetch_add(1, Ordering::Relaxed);
        }

        let dir: Vec<u16> = "C:\\host\\".encode_utf16().collect();
        set(HostConfig {
            config_dir: dir.clone(),
            held_out: is_open,
            log: on_log,
            camera: Some(&CAM),
            icon_library: Some(&ICON),
            dev_hotkeys: false,
        });

        assert!(is_embedded());
        assert_eq!(config_dir().as_deref(), Some(dir.as_slice()));
        assert!(!held_out());
        OPEN.store(true, Ordering::Relaxed);
        assert!(held_out());
        log_line("hello\n");
        assert_eq!(LINES.load(Ordering::Relaxed), 1);
        (camera().unwrap().looked)(0x1234, 42);
        assert_eq!(LOOKED.load(Ordering::Relaxed), 1);
        assert_eq!(icon_library(), Some(&ICON[..]));
        assert!(!dev_hotkeys());
    }
}
