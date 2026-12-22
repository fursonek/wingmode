use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    DPI_AWARENESS_PER_MONITOR_AWARE, DPI_AWARENESS_SYSTEM_AWARE, DPI_AWARENESS_UNAWARE,
    GetAwarenessFromDpiAwarenessContext, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext,
};
use windows::core::{HSTRING, PCWSTR};

/// The DPI awareness the process actually runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpiAwareness {
    Unaware,
    System,
    PerMonitor,
    PerMonitorV2,
    Unknown,
}

impl std::fmt::Display for DpiAwareness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DpiAwareness::Unaware => "Unaware",
            DpiAwareness::System => "System",
            DpiAwareness::PerMonitor => "PerMonitor",
            DpiAwareness::PerMonitorV2 => "PerMonitorV2",
            DpiAwareness::Unknown => "Unknown",
        })
    }
}

pub fn dpi_awareness() -> DpiAwareness {
    // SAFETY: plain queries on the calling thread's DPI context; no pointers involved.
    unsafe {
        let ctx = GetThreadDpiAwarenessContext();
        if AreDpiAwarenessContextsEqual(ctx, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool() {
            return DpiAwareness::PerMonitorV2;
        }
        match GetAwarenessFromDpiAwarenessContext(ctx) {
            DPI_AWARENESS_UNAWARE => DpiAwareness::Unaware,
            DPI_AWARENESS_SYSTEM_AWARE => DpiAwareness::System,
            DPI_AWARENESS_PER_MONITOR_AWARE => DpiAwareness::PerMonitor,
            _ => DpiAwareness::Unknown,
        }
    }
}

/// The application manifest sets Per-Monitor V2. This is the fallback for builds without
/// it (for example `cargo test` binaries): every coordinate must be a physical pixel.
pub fn ensure_dpi_awareness() -> DpiAwareness {
    if dpi_awareness() != DpiAwareness::PerMonitorV2 {
        // SAFETY: called before any window exists; failure leaves the old awareness in place.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }
    dpi_awareness()
}

const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const PROCESSOR: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";

fn reg_string(key: &str, value: &str) -> Option<String> {
    let key = HSTRING::from(key);
    let name = HSTRING::from(value);
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: `buf` outlives the call and `size` holds its length in bytes.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if err.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// For example "Windows 11 Pro 25H2 (build 26300)".
pub fn os_description() -> String {
    let build: u32 = reg_string(WINDOWS, "CurrentBuild")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let mut product = reg_string(WINDOWS, "ProductName").unwrap_or_else(|| "Windows".into());
    // ProductName still says "Windows 10" on Windows 11.
    if build >= 22000 {
        product = product.replace("Windows 10", "Windows 11");
    }
    let display = reg_string(WINDOWS, "DisplayVersion").unwrap_or_default();
    format!("{product} {display} (build {build})").replace("  ", " ")
}

/// For example "AMD Ryzen 7 7800X3D 8-Core Processor".
pub fn cpu_name() -> Option<String> {
    reg_string(PROCESSOR, "ProcessorNameString").map(|s| s.trim().into())
}

/// How much memory the computer has.
pub fn memory_bytes() -> u64 {
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is a local whose `dwLength` says how large it is.
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => m.ullTotalPhys,
        Err(_) => 0,
    }
}

/// What a program has used so far.
#[derive(Debug, Clone, Copy)]
pub struct ProcessCost {
    /// Processor time over all cores.
    pub cpu: std::time::Duration,
    /// Memory that belongs to it alone.
    pub private_bytes: u64,
}

pub fn process_cost(pid: u32) -> Option<ProcessCost> {
    let ticks =
        |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) * 100;
    // SAFETY: queries on a handle opened here and closed below; every out value is a local of
    // the size the call is told.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut made, mut ended) = (FILETIME::default(), FILETIME::default());
        let (mut kernel, mut user) = (FILETIME::default(), FILETIME::default());
        let mut mem = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let r = GetProcessTimes(h, &mut made, &mut ended, &mut kernel, &mut user).and_then(|()| {
            GetProcessMemoryInfo(
                h,
                std::ptr::from_mut(&mut mem).cast::<PROCESS_MEMORY_COUNTERS>(),
                size,
            )
        });
        let _ = CloseHandle(h);
        r.ok()?;
        Some(ProcessCost {
            cpu: std::time::Duration::from_nanos(ticks(kernel) + ticks(user)),
            private_bytes: mem.PrivateUsage as u64,
        })
    }
}
