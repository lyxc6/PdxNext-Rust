//! Hardware-wide sampling for the diagnostics performance panel.
//!
//! Everything here is read-only and runs on the caller's background worker.
//! Missing counters stay missing together with a reason code; they are never
//! replaced by a zero. Process-scoped readings live in the page and use the
//! process handle API instead of these machine counters.

use std::collections::BTreeMap;

/// Why one metric has no reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricGap {
    /// A rate counter needs two collections before its first value exists.
    AwaitingSample,
    /// The Windows counter could not be opened or read.
    CounterUnavailable,
    /// The wildcard counter answered, but no GPU engine or interface existed.
    NoInstances,
    /// The followed process has not appeared yet.
    TargetNotRunning,
    /// Windows cannot attribute this counter to a single process.
    ProcessScopeUnsupported,
}

/// One hardware-wide sample. Every field is optional because each source can
/// fail independently (for example a disabled performance counter).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SystemSample {
    pub cpu_percent: Option<f64>,
    pub cpu_gap: Option<MetricGap>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub memory_gap: Option<MetricGap>,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
    pub disk_gap: Option<MetricGap>,
    pub net_recv_bps: Option<f64>,
    pub net_send_bps: Option<f64>,
    pub net_gap: Option<MetricGap>,
    pub gpu_percent: Option<f64>,
    pub gpu_gap: Option<MetricGap>,
    pub gpu_dedicated_bytes: Option<u64>,
    pub gpu_memory_gap: Option<MetricGap>,
}

/// GPU use attributed to one PID by the Windows GPU Engine counter. The
/// process-wide number is the busiest engine of that process; summing engines
/// would count parallel queues twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuProcessUsage {
    pub percent: f64,
    pub dedicated_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
struct GpuDetails {
    machine_percent: Option<f64>,
    machine_gap: Option<MetricGap>,
    machine_dedicated: Option<u64>,
    memory_gap: Option<MetricGap>,
    processes: Vec<(u32, GpuProcessUsage)>,
    process_gap: Option<MetricGap>,
}

impl Default for GpuDetails {
    fn default() -> Self {
        Self {
            machine_percent: None,
            machine_gap: Some(MetricGap::CounterUnavailable),
            machine_dedicated: None,
            memory_gap: Some(MetricGap::CounterUnavailable),
            processes: Vec::new(),
            process_gap: Some(MetricGap::CounterUnavailable),
        }
    }
}

/// One sampler per followed target. The PDH query is primed in `new`, then
/// every `sample` advances the rate windows. CPU time needs its own previous
/// observation, which is kept here rather than in global state.
pub struct SystemMonitor {
    #[cfg(windows)]
    previous_cpu: Option<(u64, u64, u64)>,
    #[cfg(windows)]
    pdh: Option<PdhQuery>,
    latest_gpu: Vec<(u32, GpuProcessUsage)>,
    latest_process_gap: Option<MetricGap>,
}

impl SystemMonitor {
    pub fn new() -> Self {
        #[cfg(windows)]
        let pdh = PdhQuery::open();
        Self {
            #[cfg(windows)]
            previous_cpu: None,
            #[cfg(windows)]
            pdh,
            latest_gpu: Vec::new(),
            latest_process_gap: Some(MetricGap::CounterUnavailable),
        }
    }

    /// Reads one machine-wide observation. The first CPU sample establishes
    /// the baseline and returns `AwaitingSample`; this is a state, not an
    /// error and not a made-up zero.
    pub fn sample(&mut self) -> SystemSample {
        #[cfg(windows)]
        {
            self.sample_windows()
        }
        #[cfg(not(windows))]
        {
            self.latest_gpu.clear();
            self.latest_process_gap = Some(MetricGap::CounterUnavailable);
            SystemSample {
                cpu_gap: Some(MetricGap::CounterUnavailable),
                memory_gap: Some(MetricGap::CounterUnavailable),
                disk_gap: Some(MetricGap::CounterUnavailable),
                net_gap: Some(MetricGap::CounterUnavailable),
                gpu_gap: Some(MetricGap::CounterUnavailable),
                gpu_memory_gap: Some(MetricGap::CounterUnavailable),
                ..SystemSample::default()
            }
        }
    }

    /// GPU counters for one process. `None` means the counter itself was not
    /// available; a live counter with no instance for this PID is a real zero.
    pub fn gpu_for_process(&self, pid: u32) -> (Option<GpuProcessUsage>, Option<MetricGap>) {
        if let Some(gap) = self.latest_process_gap {
            return (None, Some(gap));
        }
        let usage = self
            .latest_gpu
            .iter()
            .find(|(candidate, _)| *candidate == pid)
            .map(|(_, usage)| *usage)
            .unwrap_or(GpuProcessUsage {
                percent: 0.0,
                dedicated_bytes: Some(0),
            });
        (Some(usage), None)
    }

    #[cfg(windows)]
    fn sample_windows(&mut self) -> SystemSample {
        let mut sample = SystemSample::default();

        match system_times() {
            None => sample.cpu_gap = Some(MetricGap::CounterUnavailable),
            Some(current) => match self.previous_cpu.replace(current) {
                None => sample.cpu_gap = Some(MetricGap::AwaitingSample),
                Some(previous) => match cpu_usage(previous, current) {
                    Some(value) => sample.cpu_percent = Some(value),
                    None => sample.cpu_gap = Some(MetricGap::CounterUnavailable),
                },
            },
        }

        match memory_status() {
            Some((used, total)) => {
                sample.memory_used_bytes = Some(used);
                sample.memory_total_bytes = Some(total);
            }
            None => sample.memory_gap = Some(MetricGap::CounterUnavailable),
        }

        let Some(pdh) = self.pdh.as_mut() else {
            sample.disk_gap = Some(MetricGap::CounterUnavailable);
            sample.net_gap = Some(MetricGap::CounterUnavailable);
            sample.gpu_gap = Some(MetricGap::CounterUnavailable);
            sample.gpu_memory_gap = Some(MetricGap::CounterUnavailable);
            self.latest_gpu.clear();
            self.latest_process_gap = Some(MetricGap::CounterUnavailable);
            return sample;
        };
        if !pdh.collect() {
            sample.disk_gap = Some(MetricGap::CounterUnavailable);
            sample.net_gap = Some(MetricGap::CounterUnavailable);
            sample.gpu_gap = Some(MetricGap::CounterUnavailable);
            sample.gpu_memory_gap = Some(MetricGap::CounterUnavailable);
            self.latest_gpu.clear();
            self.latest_process_gap = Some(MetricGap::CounterUnavailable);
            return sample;
        }

        let (read, write, disk_gap) = pdh.io_rates();
        sample.disk_read_bps = read;
        sample.disk_write_bps = write;
        sample.disk_gap = disk_gap;

        let (recv, sent, net_gap) = pdh.network_rates();
        sample.net_recv_bps = recv;
        sample.net_send_bps = sent;
        sample.net_gap = net_gap;

        let details = pdh.gpu_details();
        sample.gpu_percent = details.machine_percent;
        sample.gpu_gap = details.machine_gap;
        sample.gpu_dedicated_bytes = details.machine_dedicated;
        sample.gpu_memory_gap = details.memory_gap;
        self.latest_gpu = details.processes;
        self.latest_process_gap = details.process_gap;
        sample
    }
}

/// Kernel idle and total ticks as a utilisation percentage. The kernel time
/// includes idle time, so busy is `kernel + user - idle` over `kernel + user`.
pub fn cpu_usage(previous: (u64, u64, u64), current: (u64, u64, u64)) -> Option<f64> {
    let (idle, kernel, user) = (
        current.0.saturating_sub(previous.0),
        current.1.saturating_sub(previous.1),
        current.2.saturating_sub(previous.2),
    );
    let total = kernel.checked_add(user)?;
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(idle);
    Some(((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
}

/// Four-part interface instances are either all real rates or all missing.
pub fn combined_rate(
    first: Option<f64>,
    second: Option<f64>,
    gap: Option<MetricGap>,
) -> (Option<f64>, Option<MetricGap>) {
    match (first, second) {
        (Some(a), Some(b)) if a.is_finite() && b.is_finite() && a >= 0.0 && b >= 0.0 => {
            (Some(a + b), None)
        }
        (Some(_), Some(_)) => (None, Some(MetricGap::CounterUnavailable)),
        _ => (None, gap.or(Some(MetricGap::CounterUnavailable))),
    }
}

#[cfg(windows)]
use windows_sys::Win32::Foundation::FILETIME;

#[cfg(windows)]
fn filetime(value: &FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}

#[cfg(windows)]
fn system_times() -> Option<(u64, u64, u64)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemTimes(
            idle: *mut FILETIME,
            kernel: *mut FILETIME,
            user: *mut FILETIME,
        ) -> i32;
    }
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
    ok.then(|| (filetime(&idle), filetime(&kernel), filetime(&user)))
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page: u64,
    avail_page: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[cfg(windows)]
fn memory_status() -> Option<(u64, u64)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut status = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        ..MemoryStatusEx::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    if !ok || status.total_phys == 0 || status.avail_phys > status.total_phys {
        return None;
    }
    Some((status.total_phys - status.avail_phys, status.total_phys))
}

#[cfg(windows)]
mod pdh {
    use super::{GpuDetails, GpuProcessUsage, MetricGap, PdhQuery};

    pub(super) type PdhHandle = *mut core::ffi::c_void;

    #[repr(C)]
    pub(super) struct PdhCounterValue {
        pub(super) status: u32,
        pub(super) value: PdhValue,
    }

    #[repr(C)]
    pub(super) union PdhValue {
        long: i32,
        double: f64,
        large: i64,
    }

    impl PdhValue {
        pub(super) fn as_double(&self) -> f64 {
            // SAFETY: the counter was queried with PDH_FMT_DOUBLE.
            unsafe { self.double }
        }
    }

    #[repr(C)]
    pub(super) struct PdhItem {
        pub(super) name: *mut u16,
        pub(super) value: PdhCounterValue,
    }

    pub(super) const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    pub(super) const PDH_MORE_DATA: u32 = 0x8000_07D2;

    #[link(name = "pdh")]
    extern "system" {
        pub(super) fn PdhOpenQueryW(
            source: *const u16,
            user_data: usize,
            query: *mut PdhHandle,
        ) -> u32;
        pub(super) fn PdhAddEnglishCounterW(
            query: PdhHandle,
            path: *const u16,
            user_data: usize,
            counter: *mut PdhHandle,
        ) -> u32;
        pub(super) fn PdhCollectQueryData(query: PdhHandle) -> u32;
        pub(super) fn PdhGetFormattedCounterArrayW(
            counter: PdhHandle,
            format: u32,
            size: *mut u32,
            count: *mut u32,
            items: *mut PdhItem,
        ) -> u32;
        pub(super) fn PdhCloseQuery(query: PdhHandle);
    }
}

#[cfg(windows)]
struct PdhQuery {
    // PDH handles are opaque, thread-affine pointers. Keeping them as usize
    // lets the whole sampler move to the background executor while the mutex
    // guarantees every open, collect, read and close stays serialized.
    query: usize,
    disk_read: Option<usize>,
    disk_write: Option<usize>,
    net_recv: Option<usize>,
    net_send: Option<usize>,
    gpu_engine: Option<usize>,
    gpu_memory: Option<usize>,
}

#[cfg(windows)]
impl PdhQuery {
    fn open() -> Option<Self> {
        let mut query = std::ptr::null_mut();
        let status = unsafe { pdh::PdhOpenQueryW(std::ptr::null(), 0, &mut query) };
        if status != 0 || query.is_null() {
            return None;
        }
        let mut result = Self {
            query: query as usize,
            disk_read: None,
            disk_write: None,
            net_recv: None,
            net_send: None,
            gpu_engine: None,
            gpu_memory: None,
        };
        result.disk_read = Self::add(result.query, r"\PhysicalDisk(*)\Disk Read Bytes/sec");
        result.disk_write = Self::add(result.query, r"\PhysicalDisk(*)\Disk Write Bytes/sec");
        result.net_recv = Self::add(result.query, r"\Network Interface(*)\Bytes Received/sec");
        result.net_send = Self::add(result.query, r"\Network Interface(*)\Bytes Sent/sec");
        result.gpu_engine = Self::add(result.query, r"\GPU Engine(*)\Utilization Percentage");
        result.gpu_memory = Self::add(result.query, r"\GPU Process Memory(*)\Dedicated Usage");
        // Prime the rate counters. The first formatted read is ignored because
        // a rate needs a previous sample interval.
        result.collect();
        Some(result)
    }

    fn add(query: usize, path: &str) -> Option<usize> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut counter = std::ptr::null_mut();
        let status = unsafe {
            pdh::PdhAddEnglishCounterW(query as pdh::PdhHandle, wide.as_ptr(), 0, &mut counter)
        };
        (status == 0 && !counter.is_null()).then_some(counter as usize)
    }

    fn collect(&self) -> bool {
        unsafe { pdh::PdhCollectQueryData(self.query as pdh::PdhHandle) == 0 }
    }

    fn read(counter: Option<usize>) -> Option<Vec<(String, f64)>> {
        let counter = counter? as pdh::PdhHandle;
        for _ in 0..2 {
            let mut bytes = 0u32;
            let mut count = 0u32;
            let status = unsafe {
                pdh::PdhGetFormattedCounterArrayW(
                    counter,
                    pdh::PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    std::ptr::null_mut(),
                )
            };
            if status == 0 && count == 0 {
                return Some(Vec::new());
            }
            if status != pdh::PDH_MORE_DATA || bytes == 0 {
                return None;
            }
            let words = (bytes as usize).div_ceil(std::mem::size_of::<u64>());
            let mut buffer = vec![0u64; words.max(1)];
            let status = unsafe {
                pdh::PdhGetFormattedCounterArrayW(
                    counter,
                    pdh::PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    buffer.as_mut_ptr().cast::<pdh::PdhItem>(),
                )
            };
            if status != 0 {
                continue;
            }
            let capacity = (buffer.len() * std::mem::size_of::<u64>())
                / std::mem::size_of::<pdh::PdhItem>();
            let count = (count as usize).min(capacity);
            let items = buffer.as_ptr().cast::<pdh::PdhItem>();
            let mut values = Vec::with_capacity(count);
            for index in 0..count {
                let item = unsafe { &*items.add(index) };
                if item.value.status & 0xC000_0000 != 0 || item.name.is_null() {
                    continue;
                }
                let mut length = 0usize;
                unsafe {
                    while *item.name.add(length) != 0 && length < 2048 {
                        length += 1;
                    }
                }
                if length >= 2048 {
                    continue;
                }
                let name = String::from_utf16_lossy(unsafe {
                    std::slice::from_raw_parts(item.name, length)
                });
                let value = item.value.value.as_double();
                if value.is_finite() && value >= 0.0 {
                    values.push((name, value));
                }
            }
            return Some(values);
        }
        None
    }

    fn io_rates(&self) -> (Option<f64>, Option<f64>, Option<MetricGap>) {
        let read = Self::read(self.disk_read);
        let write = Self::read(self.disk_write);
        let rate = |rows: &Option<Vec<(String, f64)>>| {
            let rows = rows.as_ref()?;
            let mut total = 0.0f64;
            for (name, value) in rows {
                if name.eq_ignore_ascii_case("_Total") {
                    continue;
                }
                total += *value;
            }
            Some(total)
        };
        let read_rate = rate(&read);
        let write_rate = rate(&write);
        let gap = if read_rate.is_some() && write_rate.is_some() {
            None
        } else {
            Some(MetricGap::CounterUnavailable)
        };
        (
            if gap.is_none() { read_rate } else { None },
            if gap.is_none() { write_rate } else { None },
            gap,
        )
    }

    fn network_rates(&self) -> (Option<f64>, Option<f64>, Option<MetricGap>) {
        let recv = Self::read(self.net_recv).map(|rows| {
            rows.into_iter()
                .filter(|(name, _)| !name.contains("isatap") && !name.contains("Loopback"))
                .map(|(_, value)| value)
                .sum::<f64>()
        });
        let send = Self::read(self.net_send).map(|rows| {
            rows.into_iter()
                .filter(|(name, _)| !name.contains("isatap") && !name.contains("Loopback"))
                .map(|(_, value)| value)
                .sum::<f64>()
        });
        let gap = if recv.is_some() && send.is_some() {
            None
        } else {
            Some(MetricGap::CounterUnavailable)
        };
        (
            if gap.is_none() { recv } else { None },
            if gap.is_none() { send } else { None },
            gap,
        )
    }

    fn gpu_details(&self) -> GpuDetails {
        let engines = Self::read(self.gpu_engine);
        let memory = Self::read(self.gpu_memory);
        let (
            machine_percent,
            machine_gap,
            machine_dedicated,
            memory_gap,
            processes,
            process_gap,
        ) = aggregate_gpu(engines.as_deref(), memory.as_deref());
        GpuDetails {
            machine_percent,
            machine_gap,
            machine_dedicated,
            memory_gap,
            processes,
            process_gap,
        }
    }
}

#[cfg(windows)]
impl Drop for PdhQuery {
    fn drop(&mut self) {
        unsafe { pdh::PdhCloseQuery(self.query as pdh::PdhHandle) };
    }
}

/// Aggregates English PDH GPU instance names. Kept outside the FFI wrapper so
/// the string contract and PID isolation can be tested with fixed rows.
pub fn aggregate_gpu(
    engines: Option<&[(String, f64)]>,
    memory: Option<&[(String, f64)]>,
) -> (Option<f64>, Option<MetricGap>, Option<u64>, Option<MetricGap>, Vec<(u32, GpuProcessUsage)>, Option<MetricGap>) {
    let engine_rows = match engines {
        Some(rows) if !rows.is_empty() => Some(rows),
        Some(_) => None,
        None => None,
    };
    let memory_rows = match memory {
        Some(rows) if !rows.is_empty() => Some(rows),
        Some(_) => None,
        None => None,
    };
    let mut machine_by_engine: BTreeMap<&str, f64> = BTreeMap::new();
    let mut process_by_engine: BTreeMap<(u32, &str), f64> = BTreeMap::new();
    if let Some(rows) = engine_rows {
        for (name, value) in rows {
            if !value.is_finite() || *value < 0.0 {
                continue;
            }
            let engine = engine_key(name);
            *machine_by_engine.entry(engine).or_default() += *value;
            if let Some(pid) = parse_pid(name) {
                *process_by_engine.entry((pid, engine)).or_default() += *value;
            }
        }
    }
    let machine = (!machine_by_engine.is_empty()).then(|| {
        machine_by_engine
            .values()
            .copied()
            .fold(0.0f64, f64::max)
            .clamp(0.0, 100.0)
    });
    let machine_gap = match (engines.is_some(), machine) {
        (true, None) => Some(MetricGap::NoInstances),
        (false, _) => Some(MetricGap::CounterUnavailable),
        (true, Some(_)) => None,
    };

    let mut memory_by_process: BTreeMap<u32, f64> = BTreeMap::new();
    let mut memory_total = 0.0f64;
    if let Some(rows) = memory_rows {
        for (name, value) in rows {
            if !value.is_finite() || *value < 0.0 {
                continue;
            }
            memory_total += *value;
            if let Some(pid) = parse_pid(name) {
                *memory_by_process.entry(pid).or_default() += *value;
            }
        }
    }
    let memory_available = memory_rows.is_some();
    let machine_memory = memory_available.then_some(memory_total as u64);
    let memory_gap = if memory_available {
        None
    } else if memory.is_some() {
        Some(MetricGap::NoInstances)
    } else {
        Some(MetricGap::CounterUnavailable)
    };

    let mut by_pid: BTreeMap<u32, f64> = BTreeMap::new();
    for ((pid, _), value) in &process_by_engine {
        let entry = by_pid.entry(*pid).or_default();
        *entry = entry.max(*value);
    }
    let process_gap = machine_gap;
    let mut processes: Vec<(u32, GpuProcessUsage)> = if process_gap.is_none() {
        let mut all: Vec<u32> = by_pid.keys().copied().collect();
        for pid in memory_by_process.keys() {
            if !by_pid.contains_key(pid) {
                all.push(*pid);
            }
        }
        all.sort_unstable();
        all.into_iter()
            .map(|pid| {
                (
                    pid,
                    GpuProcessUsage {
                        percent: by_pid.get(&pid).copied().unwrap_or(0.0).clamp(0.0, 100.0),
                        dedicated_bytes: memory_available
                            .then(|| memory_by_process.get(&pid).copied().unwrap_or(0.0) as u64),
                    },
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    processes.shrink_to_fit();
    (
        machine,
        machine_gap,
        machine_memory,
        memory_gap,
        processes,
        process_gap,
    )
}

fn parse_pid(instance: &str) -> Option<u32> {
    let rest = instance.strip_prefix("pid_")?;
    let digits: String = rest.chars().take_while(|character| character.is_ascii_digit()).collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn engine_key(instance: &str) -> &str {
    instance.find("luid_").map_or(instance, |index| &instance[index..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_usage_is_busy_over_total_with_idle_subtracted() {
        // 100 idle, 300 kernel, 100 user ticks: kernel already includes idle,
        // so 400 total minus 100 idle is 75% busy.
        assert_eq!(cpu_usage((0, 0, 0), (100, 300, 100)), Some(75.0));
        assert_eq!(cpu_usage((0, 0, 0), (0, 0, 0)), None);
        assert_eq!(cpu_usage((5, 5, 5), (4, 4, 4)), None, "rewound counters have no measurable interval");
    }

    #[test]
    fn a_rate_needs_both_sides_and_never_invents_zero() {
        assert_eq!(
            combined_rate(Some(10.0), Some(5.0), None),
            (Some(15.0), None)
        );
        assert_eq!(
            combined_rate(None, Some(5.0), Some(MetricGap::AwaitingSample)),
            (None, Some(MetricGap::AwaitingSample))
        );
        assert_eq!(
            combined_rate(Some(f64::NAN), Some(5.0), None),
            (None, Some(MetricGap::CounterUnavailable))
        );
    }

    #[test]
    fn gpu_engines_are_isolated_per_pid_and_totalled_per_engine() {
        let engines = vec![
            ("pid_100_luid_0x1_phys_0_eng_0_engtype_3D".to_string(), 20.0),
            ("pid_100_luid_0x1_phys_0_eng_0_engtype_3D".to_string(), 5.0),
            ("pid_200_luid_0x1_phys_0_eng_1_engtype_Copy".to_string(), 50.0),
        ];
        let memory = vec![
            ("pid_100_luid_0x1_phys_0".to_string(), 1024.0),
            ("pid_200_luid_0x1_phys_0".to_string(), 2048.0),
        ];
        let (machine, gap, dedicated, memory_gap, processes, process_gap) =
            aggregate_gpu(Some(&engines), Some(&memory));
        // The machine figure is the busiest engine, not a sum of engines.
        assert_eq!(machine, Some(50.0));
        assert_eq!(gap, None);
        assert_eq!(dedicated, Some(3072));
        assert_eq!(memory_gap, None);
        assert_eq!(process_gap, None);
        let pid_100 = processes.iter().find(|(pid, _)| *pid == 100).unwrap().1;
        assert_eq!(pid_100.percent, 25.0, "engines of one PID are summed");
        assert_eq!(pid_100.dedicated_bytes, Some(1024));
        let pid_200 = processes.iter().find(|(pid, _)| *pid == 200).unwrap().1;
        assert_eq!(pid_200.percent, 50.0);
        assert_eq!(pid_200.dedicated_bytes, Some(2048));
        // Another PID never leaks into the followed one.
        assert!(!processes.iter().any(|(pid, _)| *pid == 300));
    }

    #[test]
    fn an_empty_gpu_counter_reports_the_reason_not_zero() {
        let empty: Vec<(String, f64)> = Vec::new();
        let (machine, gap, dedicated, memory_gap, processes, process_gap) =
            aggregate_gpu(Some(&empty), Some(&empty));
        assert_eq!(machine, None);
        assert_eq!(gap, Some(MetricGap::NoInstances));
        assert_eq!(dedicated, None);
        assert_eq!(memory_gap, Some(MetricGap::NoInstances));
        assert!(processes.is_empty());
        assert_eq!(process_gap, Some(MetricGap::NoInstances));

        let (machine, gap, _, _, _, _) = aggregate_gpu(None, None);
        assert_eq!(machine, None);
        assert_eq!(gap, Some(MetricGap::CounterUnavailable));
    }

    #[test]
    fn a_process_without_gpu_instances_is_a_real_zero() {
        let engines = vec![("pid_100_luid_0x1_phys_0_eng_0_engtype_3D".to_string(), 20.0)];
        let memory = vec![("pid_100_luid_0x1_phys_0".to_string(), 1024.0)];
        let (_, _, _, _, processes, process_gap) =
            aggregate_gpu(Some(&engines), Some(&memory));
        assert_eq!(process_gap, None);
        // Only PIDs the counter reported are listed; the page reads a missing
        // PID as 0% because process_gap is None.
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].0, 100);
    }
}
