//! Phonon runs in Fermion's local server (`fermion serve phonon-2`). Instead of
//! asking you to keep a terminal open, Utter starts that server itself when
//! Phonon is picked and it isn't already running.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The server Utter started, so it isn't started twice.
static SERVER: Mutex<Option<Child>> = Mutex::new(None);

/// How long a fresh server may take to come up (the first run downloads the
/// ~160 MB model).
const START_TIMEOUT: Duration = Duration::from_secs(120);

/// When the server last answered a request. While it keeps answering, the
/// "is it up?" check before each phrase is skipped.
static LAST_OK: Mutex<Option<Instant>> = Mutex::new(None);

/// Notes that the server just answered (`true`) or failed (`false`).
pub fn answered(ok: bool) {
    if let Ok(mut last) = LAST_OK.lock() {
        *last = ok.then(Instant::now);
    }
}

fn recently_ok() -> bool {
    LAST_OK
        .lock()
        .ok()
        .and_then(|l| *l)
        .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
}

/// Makes sure a Phonon server answers at `base_url`, starting one if needed.
pub fn ensure_running(base_url: &str, model: &str) -> Result<(), String> {
    if recently_ok() || is_up(base_url) {
        return Ok(());
    }
    let Some((host, port)) = local_host_port(base_url) else {
        // Not on this computer: nothing we can start.
        return Err(format!("The Phonon server at {base_url} isn't answering."));
    };
    let mut slot = SERVER.lock().map_err(|_| "Phonon is busy.".to_string())?;
    let running = match slot.as_mut() {
        Some(child) => matches!(child.try_wait(), Ok(None)),
        None => false,
    };
    if !running {
        let Some(fermion) = find_fermion() else {
            return Err(
                "Phonon needs Fermion. Install it once with: pip install fermion-research torch safetensors soundfile scipy zstandard"
                    .into(),
            );
        };
        let model = if model.trim().is_empty() {
            "phonon-2"
        } else {
            model.trim()
        };
        let mut cmd = Command::new(&fermion);
        cmd.args(["serve", model, "--host", &host, "--port", &port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("Couldn't start Fermion ({}): {e}", fermion.display()))?;
        // `fermion` starts Python, which starts the server: keep the whole
        // tree in one group that ends when Utter does.
        #[cfg(target_os = "windows")]
        job::adopt(&child);
        *slot = Some(child);
    }
    drop(slot);

    let started = Instant::now();
    while started.elapsed() < START_TIMEOUT {
        if is_up(base_url) {
            return Ok(());
        }
        if let Ok(mut slot) = SERVER.lock()
            && let Some(child) = slot.as_mut()
            && let Ok(Some(status)) = child.try_wait()
        {
            *slot = None;
            return Err(format!(
                "The Phonon server stopped right away ({status}). Try running “fermion serve {model}” in a terminal to see why."
            ));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    Err("The Phonon server is taking too long to start. It may still be downloading the model; try again in a minute.".into())
}

/// Stops the server Utter started (when Utter quits or you pick another engine).
pub fn stop() {
    answered(false);
    if let Ok(mut slot) = SERVER.lock()
        && let Some(mut child) = slot.take()
    {
        #[cfg(target_os = "windows")]
        job::kill_all();
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A Windows job object holding the server and everything it starts. Closing
/// it (when Utter exits, even after a crash) ends them all.
#[cfg(target_os = "windows")]
mod job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    type Handle = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters([u64; 6]);

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(job: Handle, class: i32, info: *mut c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> i32;
    }

    /// The job, created once. Stored as usize because raw handles aren't Sync.
    fn job() -> Option<Handle> {
        static JOB: OnceLock<usize> = OnceLock::new();
        let h = *JOB.get_or_init(|| unsafe {
            let h = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if h.is_null() {
                return 0;
            }
            let mut info = ExtendedLimits::default();
            // Normal priority on purpose: above normal, its threads on every
            // core starved the microphone and audio was dropped.
            info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                h,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&mut info as *mut ExtendedLimits).cast(),
                std::mem::size_of::<ExtendedLimits>() as u32,
            );
            h as usize
        });
        (h != 0).then_some(h as Handle)
    }

    pub fn adopt(child: &std::process::Child) {
        if let Some(job) = job() {
            unsafe {
                AssignProcessToJobObject(job, child.as_raw_handle() as Handle);
            }
        }
    }

    pub fn kill_all() {
        if let Some(job) = job() {
            unsafe {
                TerminateJobObject(job, 0);
            }
        }
    }
}

fn is_up(base_url: &str) -> bool {
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
    else {
        return false;
    };
    client
        .get(crate::net::join_url(base_url, "models"))
        .send()
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

/// ("127.0.0.1", 8000) for a URL on this computer, None for anything else.
fn local_host_port(base_url: &str) -> Option<(String, u16)> {
    let url = reqwest::Url::parse(base_url).ok()?;
    let host = url.host_str()?.to_string();
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]") {
        return None;
    }
    Some((host, url.port_or_known_default()?))
}

/// `fermion` from Utter's own `phonon` folder, then from PATH.
fn find_fermion() -> Option<PathBuf> {
    let exe = if cfg!(target_os = "windows") {
        "fermion.exe"
    } else {
        "fermion"
    };
    let bin = if cfg!(target_os = "windows") {
        "Scripts"
    } else {
        "bin"
    };
    let own = crate::config::data_dir().join("phonon").join(bin).join(exe);
    if own.is_file() {
        return Some(own);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(exe))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::local_host_port;

    #[test]
    fn only_local_servers_are_started() {
        assert_eq!(
            local_host_port("http://127.0.0.1:8000/v1"),
            Some(("127.0.0.1".into(), 8000))
        );
        assert_eq!(
            local_host_port("http://localhost/v1"),
            Some(("localhost".into(), 80))
        );
        assert_eq!(local_host_port("https://api.example.com/v1"), None);
    }
}
