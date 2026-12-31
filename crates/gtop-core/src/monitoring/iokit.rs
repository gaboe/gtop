//! Apple GPU, battery, and internal SSD readings from the IOKit registry
//!
//! Every GPU registers an `IOAccelerator` service. Its `PerformanceStatistics`
//! dictionary holds the utilization and memory figures Activity Monitor shows,
//! and each child user client records the GPU time its owning process used.
//! None of this needs elevated privileges.

use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_io_kit::{
    io_iterator_t, io_object_t, kIOReturnSuccess, kIOServicePlane, IOIteratorNext, IOObjectRelease,
    IORegistryEntryCreateCFProperty, IORegistryEntryGetChildIterator,
    IORegistryEntryGetParentEntry, IORegistryEntryGetRegistryEntryID, IOServiceGetMatchingServices,
    IOServiceMatching,
};
use std::{
    collections::HashMap,
    ptr::NonNull,
    sync::{Mutex, OnceLock},
    time::Instant,
};

use super::battery::{
    BatteryPowerState, PowerSourceTimeCache, PowerSourceTimeRead, PowerSourceTimes, RawBattery,
};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> *const CFType;
    fn IOPSCopyPowerSourcesList(blob: *const CFType) -> *const CFArray<CFType>;
    fn IOPSGetPowerSourceDescription(
        blob: *const CFType,
        power_source: *const CFType,
    ) -> *const CFDictionary;
}

/// An IOKit object handle, released on drop
#[derive(Debug)]
struct Object(io_object_t);

impl Drop for Object {
    fn drop(&mut self) {
        IOObjectRelease(self.0);
    }
}

impl Object {
    fn next(iterator: &Object) -> Option<Object> {
        let object = IOIteratorNext(iterator.0);
        (object != 0).then_some(Object(object))
    }

    fn property(&self, key: &'static str) -> Option<CFRetained<CFType>> {
        let key = CFString::from_static_str(key);
        unsafe { IORegistryEntryCreateCFProperty(self.0, Some(&key), None, 0) }
    }

    /// The ID of the entry, which no other entry gets until the next boot.
    fn registry_id(&self) -> Option<u64> {
        let mut id = 0;
        // SAFETY: `self.0` is a live registry entry and `id` a place for its ID.
        let read = unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) };
        (read == kIOReturnSuccess).then_some(id)
    }

    fn children(&self) -> Vec<Object> {
        let mut plane: [std::ffi::c_char; 128] = [0; 128];
        for (dst, src) in plane.iter_mut().zip(kIOServicePlane.to_bytes()) {
            *dst = *src as _;
        }
        let mut iterator: io_iterator_t = 0;
        if unsafe { IORegistryEntryGetChildIterator(self.0, &mut plane, &mut iterator) }
            != kIOReturnSuccess
        {
            return Vec::new();
        }
        let iterator = Object(iterator);
        std::iter::from_fn(|| Object::next(&iterator)).collect()
    }
}

// An IOKit handle is a Mach port name, valid from any thread
unsafe impl Send for Object {}

/// One GPU as registered with IOKit
#[derive(Debug)]
pub struct Accelerator(Object);

/// Live readings of one GPU
pub struct AcceleratorStats {
    /// Device utilization as percentage (0-100)
    pub utilization: Option<f32>,
    /// Memory the GPU currently uses, in bytes
    pub memory_used: Option<u64>,
}

impl Accelerator {
    /// Lists every GPU in the machine
    pub fn all() -> Vec<Accelerator> {
        let Some(matching) = (unsafe { IOServiceMatching(c"IOAccelerator".as_ptr()) }) else {
            return Vec::new();
        };
        let matching = CFRetained::<CFDictionary>::from(&matching);
        let mut iterator: io_iterator_t = 0;
        if unsafe { IOServiceGetMatchingServices(0, Some(matching), &mut iterator) }
            != kIOReturnSuccess
        {
            return Vec::new();
        }
        let iterator = Object(iterator);
        std::iter::from_fn(|| Object::next(&iterator))
            .map(Accelerator)
            .collect()
    }

    /// Model name, such as "Apple M3 Max (30-core GPU)"
    pub fn name(&self) -> String {
        let model = self
            .0
            .property("model")
            .and_then(|value| value.downcast::<CFString>().ok())
            .map(|model| model.to_string())
            .unwrap_or_else(|| "GPU".to_string());
        match self.number("gpu-core-count") {
            Some(cores) => format!("{model} ({cores}-core GPU)"),
            None => model,
        }
    }

    /// Reads the current utilization and memory use
    pub fn stats(&self) -> AcceleratorStats {
        let statistics = self
            .0
            .property("PerformanceStatistics")
            .and_then(|value| value.downcast::<CFDictionary>().ok());
        let read = |key: &'static str| {
            statistics
                .as_ref()
                .and_then(|statistics| dictionary_number(statistics, key))
        };
        AcceleratorStats {
            utilization: read("Device Utilization %").map(|value| value as f32),
            memory_used: read("In use system memory").map(|value| value as u64),
        }
    }

    /// Sums the GPU time, in nanoseconds, each process has used so far
    ///
    /// The process that opened a client never changes, and reading it costs as much
    /// as reading the client's times, so `known` gives the ones of the sample before,
    /// by registry entry ID. Every client of this sample goes into `seen`.
    pub fn gpu_time_per_process(
        &self,
        totals: &mut HashMap<u32, u64>,
        known: &HashMap<u64, u32>,
        seen: &mut HashMap<u64, u32>,
    ) {
        let clients = self
            .0
            .children()
            .into_iter()
            .map(|client| (client.registry_id(), client));
        let creator = |client: &Object| {
            client
                .property("IOUserClientCreator")
                .and_then(|value| value.downcast::<CFString>().ok())
                .and_then(|creator| parse_creator_pid(&creator.to_string()))
        };
        for (pid, client) in client_processes(clients, known, seen, creator) {
            let Some(usage) = client
                .property("AppUsage")
                .and_then(|value| value.downcast::<CFArray>().ok())
            else {
                continue;
            };
            let used: i64 = (0..usage.count())
                .filter_map(|index| {
                    let entry = unsafe { usage.as_opaque().value_at_index(index) };
                    let entry = unsafe { &*(entry as *const CFDictionary) };
                    dictionary_number(entry, "accumulatedGPUTime")
                })
                .map(|value| value as i64)
                .sum();
            *totals.entry(pid).or_default() += used.max(0) as u64;
        }
    }

    fn number(&self, key: &'static str) -> Option<i64> {
        self.0
            .property(key)
            .and_then(|value| value.downcast::<CFNumber>().ok())
            .and_then(|number| number.as_i64())
    }
}

/// The process behind each client: the one `known` has for its ID, else what
/// `ask` reads. Every client with an ID goes into `seen`, so one that is gone
/// is forgotten.
fn client_processes<'a, C>(
    clients: impl IntoIterator<Item = (Option<u64>, C)> + 'a,
    known: &'a HashMap<u64, u32>,
    seen: &'a mut HashMap<u64, u32>,
    mut ask: impl FnMut(&C) -> Option<u32> + 'a,
) -> impl Iterator<Item = (u32, C)> + 'a {
    clients.into_iter().filter_map(move |(id, client)| {
        let pid = id
            .and_then(|id| known.get(&id).copied())
            .or_else(|| ask(&client))?;
        if let Some(id) = id {
            seen.insert(id, pid);
        }
        Some((pid, client))
    })
}

fn dictionary_number(dictionary: &CFDictionary, key: &'static str) -> Option<f64> {
    let key = CFString::from_static_str(key);
    let dictionary = unsafe { dictionary.cast_unchecked::<CFString, CFType>() };
    dictionary
        .get(&key)
        .and_then(|value| value.downcast::<CFNumber>().ok())
        .and_then(|number| number.as_f64())
}

fn dictionary_integer(dictionary: &CFDictionary, key: &'static str) -> Option<i64> {
    let key = CFString::from_static_str(key);
    let dictionary = unsafe { dictionary.cast_unchecked::<CFString, CFType>() };
    dictionary
        .get(&key)
        .and_then(|value| value.downcast::<CFNumber>().ok())
        .and_then(|number| number.as_i64())
}

static POWER_SOURCE_TIMES: OnceLock<Mutex<PowerSourceTimeCache>> = OnceLock::new();

fn read_power_source_times(
    state: BatteryPowerState,
    read: PowerSourceTimeRead,
) -> PowerSourceTimes {
    let cache = POWER_SOURCE_TIMES.get_or_init(|| Mutex::new(PowerSourceTimeCache::default()));
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.read(state, Instant::now(), read, read_power_source_times_now)
}

fn read_power_source_times_now() -> PowerSourceTimes {
    let Some(blob) = NonNull::new(unsafe { IOPSCopyPowerSourcesInfo() }.cast_mut())
        .map(|blob| unsafe { CFRetained::<CFType>::from_raw(blob) })
    else {
        return (None, None);
    };
    let Some(sources) =
        NonNull::new(unsafe { IOPSCopyPowerSourcesList(&*blob as *const CFType) }.cast_mut())
            .map(|sources| unsafe { CFRetained::<CFArray<CFType>>::from_raw(sources) })
    else {
        return (None, None);
    };

    for index in 0..sources.len() {
        let Some(source) = sources.get(index) else {
            continue;
        };
        let description = unsafe {
            IOPSGetPowerSourceDescription(&*blob as *const CFType, &*source as *const CFType)
        };
        let Some(description) = NonNull::new(description.cast_mut()) else {
            continue;
        };
        let description = unsafe { &*description.as_ptr() };
        let key = CFString::from_static_str("Type");
        let dictionary = unsafe { description.cast_unchecked::<CFString, CFType>() };
        let is_internal_battery = dictionary
            .get(&key)
            .and_then(|value| value.downcast::<CFString>().ok())
            .is_some_and(|value| value.to_string() == "InternalBattery");
        if !is_internal_battery {
            continue;
        }
        return (
            dictionary_integer(description, "Time to Full Charge"),
            dictionary_integer(description, "Time to Empty"),
        );
    }
    (None, None)
}

pub(super) fn read_battery(read: PowerSourceTimeRead) -> Option<RawBattery> {
    let matching = unsafe { IOServiceMatching(c"AppleSmartBattery".as_ptr()) }?;
    let matching = CFRetained::<CFDictionary>::from(&matching);
    let mut iterator = 0;
    if unsafe { IOServiceGetMatchingServices(0, Some(matching), &mut iterator) } != kIOReturnSuccess
    {
        return None;
    }
    let iterator = Object(iterator);
    let service = Object::next(&iterator)?;
    let number = |key| {
        service
            .property(key)
            .and_then(|value| value.downcast::<CFNumber>().ok())
            .and_then(|value| value.as_i64())
    };
    let boolean = |key| {
        service
            .property(key)
            .and_then(|value| value.downcast::<CFBoolean>().ok())
            .map(|value| value.as_bool())
    };
    let dictionary = |key| {
        service
            .property(key)
            .and_then(|value| value.downcast::<CFDictionary>().ok())
    };
    let nested_number = |dictionary: Option<CFRetained<CFDictionary>>, key| {
        dictionary
            .as_deref()
            .and_then(|dictionary| dictionary_number(dictionary, key))
            .map(|value| value as i64)
    };
    let is_charging = boolean("IsCharging");
    let external_connected = boolean("ExternalConnected");
    let (time_to_full, time_to_empty) = read_power_source_times(
        BatteryPowerState {
            is_charging,
            external_connected,
        },
        read,
    );
    Some(RawBattery {
        current_capacity: number("CurrentCapacity"),
        max_capacity: number("MaxCapacity"),
        battery_installed: boolean("BatteryInstalled"),
        is_charging,
        external_connected,
        fully_charged: boolean("FullyCharged"),
        time_to_full,
        time_to_empty,
        voltage_mv: number("Voltage"),
        amperage_ma: number("Amperage"),
        adapter_watts: nested_number(dictionary("AdapterDetails"), "Watts"),
        system_load_mw: nested_number(dictionary("PowerTelemetryData"), "SystemLoad"),
    })
}

/// Reads the pid out of a creator string such as "pid 620, WindowServer"
fn parse_creator_pid(creator: &str) -> Option<u32> {
    creator
        .strip_prefix("pid ")?
        .split(',')
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gpu_client_is_asked_for_its_process_only_while_it_is_unknown() {
        let known = HashMap::from([(1, 10), (9, 90)]);
        let clients = [(Some(1), 11), (Some(2), 20), (None, 30)];
        let look = |known: &HashMap<u64, u32>| {
            let (mut seen, mut asked) = (HashMap::new(), Vec::new());
            let pids: Vec<u32> = client_processes(clients, known, &mut seen, |&pid| {
                asked.push(pid);
                Some(pid)
            })
            .map(|(pid, _)| pid)
            .collect();
            (pids, asked, seen)
        };
        let (pids, asked, seen) = look(&known);
        assert_eq!(pids, [10, 20, 30]);
        assert_eq!(asked, [20, 30], "a known client is not asked");
        assert_eq!(seen, HashMap::from([(1, 10), (2, 20)]), "9 is gone");
        let (_, asked, _) = look(&seen);
        assert_eq!(asked, [30], "a client without an ID is asked each time");
    }

    #[test]
    #[ignore = "measures one AppleSmartBattery registry read"]
    fn battery_read_cost() {
        let start = std::time::Instant::now();
        let reading = std::hint::black_box(read_battery(PowerSourceTimeRead::Cached));
        println!(
            "one AppleSmartBattery read: elapsed_us={}, found={}",
            start.elapsed().as_micros(),
            reading.is_some()
        );
    }

    #[test]
    #[ignore = "headless SSD counter CPU-cost probe"]
    fn storage_counter_read_cost() {
        let drivers = StorageDrivers::new();
        let cpu = || {
            let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
            assert_eq!(
                unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
                0
            );
            let usage = unsafe { usage.assume_init() };
            (usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) as f64 * 1e6
                + (usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) as f64
        };
        let start = cpu();
        let wall = std::time::Instant::now();
        for _ in 0..1000 {
            assert!(std::hint::black_box(drivers.totals()).is_some());
        }
        println!(
            "1000 SSD reads: cpu_us={}, wall_us={}",
            cpu() - start,
            wall.elapsed().as_micros()
        );
        for index in 0..10 {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let start = cpu();
            let wall = std::time::Instant::now();
            assert!(std::hint::black_box(drivers.totals()).is_some());
            println!(
                "cold SSD read {index}: cpu_us={}, wall_us={}",
                cpu() - start,
                wall.elapsed().as_micros()
            );
        }
    }

    #[test]
    fn reads_only_numbers_from_a_dictionary() {
        let keys = [
            CFString::from_static_str("accumulatedGPUTime"),
            CFString::from_static_str("name"),
        ];
        let number = CFNumber::new_f64(1234.5);
        let text = CFString::from_static_str("GPU");
        let values: [&CFType; 2] = [&number, &text];
        let dictionary =
            CFDictionary::<CFString, CFType>::from_slices(&[&*keys[0], &*keys[1]], &values);
        let dictionary = dictionary.as_opaque();
        assert_eq!(
            dictionary_number(dictionary, "accumulatedGPUTime"),
            Some(1234.5)
        );
        assert_eq!(dictionary_number(dictionary, "name"), None);
        assert_eq!(dictionary_number(dictionary, "missing"), None);
    }

    #[test]
    fn reads_literal_integers_from_a_dictionary() {
        let keys = [
            CFString::from_static_str("minutes"),
            CFString::from_static_str("text"),
        ];
        let number = CFNumber::new_f64(85.0);
        let text = CFString::from_static_str("unknown");
        let values: [&CFType; 2] = [&number, &text];
        let dictionary =
            CFDictionary::<CFString, CFType>::from_slices(&[&*keys[0], &*keys[1]], &values);
        let dictionary = dictionary.as_opaque();

        assert_eq!(dictionary_integer(dictionary, "minutes"), Some(85));
        assert_eq!(dictionary_integer(dictionary, "missing"), None);
        assert_eq!(dictionary_integer(dictionary, "text"), None);
    }

    #[test]
    fn parses_creator_pid() {
        assert_eq!(parse_creator_pid("pid 620, WindowServer"), Some(620));
        assert_eq!(parse_creator_pid("WindowServer"), None);
    }
}

/// Cached internal SSD drivers. Each driver counts physical I/O once, below APFS.
#[derive(Debug)]
pub struct StorageDrivers(Vec<Object>);
impl StorageDrivers {
    pub fn new() -> Self {
        let Some(matching) = (unsafe { IOServiceMatching(c"IOBlockStorageDriver".as_ptr()) })
        else {
            return Self(Vec::new());
        };
        let matching = CFRetained::<CFDictionary>::from(&matching);
        let mut iterator = 0;
        if unsafe { IOServiceGetMatchingServices(0, Some(matching), &mut iterator) }
            != kIOReturnSuccess
        {
            return Self(Vec::new());
        }
        let iterator = Object(iterator);
        let drivers = std::iter::from_fn(|| Object::next(&iterator))
            .filter(|driver| {
                let mut parent = 0;
                let mut plane = [0; 128];
                for (dst, src) in plane.iter_mut().zip(kIOServicePlane.to_bytes()) {
                    *dst = *src as _;
                }
                if unsafe { IORegistryEntryGetParentEntry(driver.0, &mut plane, &mut parent) }
                    != kIOReturnSuccess
                {
                    return false;
                }
                let parent = Object(parent);
                let matches = |property, key, expected| {
                    parent
                        .property(property)
                        .and_then(|v| v.downcast::<CFDictionary>().ok())
                        .is_some_and(|d| {
                            let d = unsafe { d.cast_unchecked::<CFString, CFType>() };
                            d.get(&CFString::from_static_str(key))
                                .and_then(|v| v.downcast::<CFString>().ok())
                                .is_some_and(|v| v.to_string() == expected)
                        })
                };
                matches("Device Characteristics", "Medium Type", "Solid State")
                    && matches(
                        "Protocol Characteristics",
                        "Physical Interconnect Location",
                        "Internal",
                    )
            })
            .collect();
        Self(drivers)
    }

    pub fn totals(&self) -> Option<(u64, u64)> {
        if self.0.is_empty() {
            return None;
        }
        self.0
            .iter()
            .try_fold((0u64, 0u64), |(read, written), driver| {
                let statistics = driver
                    .property("Statistics")?
                    .downcast::<CFDictionary>()
                    .ok()?;
                let number = |key| {
                    let d = unsafe { statistics.cast_unchecked::<CFString, CFType>() };
                    let n = d
                        .get(&CFString::from_static_str(key))?
                        .downcast::<CFNumber>()
                        .ok()?
                        .as_i64()?;
                    u64::try_from(n).ok()
                };
                Some((
                    read.checked_add(number("Bytes (Read)")?)?,
                    written.checked_add(number("Bytes (Write)")?)?,
                ))
            })
    }
}
