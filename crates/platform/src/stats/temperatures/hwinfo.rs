//! Read published temperatures from HWiNFO's local SM2 interface. Nothing is started or configured here.
use windows::core::{w, Owned};
use windows::Win32::Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Memory::{MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ};
use windows::Win32::System::Threading::{OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE};

const HEADER: usize = 44;
const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Default, Debug, PartialEq)]
pub(super) struct Readings {
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
}

fn copy(map: HANDLE, bytes: &mut [u8]) -> Option<()> {
    // Ask Windows to check the requested extent, including when a publisher changes the layout.
    unsafe {
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, bytes.len());
        if view.Value.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(view.Value.cast::<u8>(), bytes.as_mut_ptr(), bytes.len());
        let _ = UnmapViewOfFile(view);
    }
    Some(())
}

pub(super) fn read() -> Option<Readings> {
    let map = unsafe { Owned::new(OpenFileMappingW(FILE_MAP_READ.0, false, w!("Global\\HWiNFO_SENS_SM2")).ok()?) };
    let lock = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE, false, w!("Global\\HWiNFO_SM2_MUTEX")).ok().map(|h| Owned::new(h)) };
    if let Some(h) = &lock {
        if !matches!(unsafe { WaitForSingleObject(**h, 15) }, WAIT_OBJECT_0 | WAIT_ABANDONED) {
            return None;
        }
    }
    let snapshot = || {
        let mut head = [0; HEADER];
        copy(*map, &mut head)?;
        let mut buf = vec![0; Layout::parse(&head, crate::util::now())?.len];
        copy(*map, &mut buf)?;
        (buf[..HEADER] == head).then_some(buf)
    };
    let buf = snapshot();
    if let Some(h) = lock {
        unsafe {
            let _ = ReleaseMutex(*h);
        }
    }
    decode(&buf?, crate::util::now())
}

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize)
}

struct Table {
    start: usize,
    step: usize,
    end: usize,
}
impl Table {
    fn parse(header: &[u8], at: usize, minimum: usize) -> Option<Self> {
        let (start, step, count) = (number(header, at)?, number(header, at + 4)?, number(header, at + 8)?);
        let end = start.checked_add(step.checked_mul(count)?)?;
        (start >= HEADER && step >= minimum && end <= LIMIT).then_some(Self { start, step, end })
    }
}

struct Layout {
    sensors: Table,
    readings: Table,
    len: usize,
}
impl Layout {
    fn parse(header: &[u8], now: i64) -> Option<Self> {
        // The active four-character code can appear in either byte order. Reject DEAD, missing or stale data.
        if !matches!(header.get(..4)?, b"SiWH" | b"HWiS") || !matches!(number(header, 4)?, 1 | 2) {
            return None;
        }
        let poll = i64::from_le_bytes(header.get(12..20)?.try_into().ok()?);
        if poll.abs_diff(now) > 30 {
            return None;
        }
        let sensors = Table::parse(header, 20, 264)?;
        let readings = Table::parse(header, 32, 316)?;
        if readings.start < sensors.end {
            return None;
        }
        Some(Self { len: readings.end, sensors, readings })
    }
}

fn label(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|v| *v == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_ascii_lowercase()
}

fn decode(data: &[u8], now: i64) -> Option<Readings> {
    let Layout { sensors, readings, .. } = Layout::parse(data, now)?;
    let names = data.get(sensors.start..sensors.end)?;
    let mut result = Readings::default();
    let mut cpu_rank = 0;
    for r in data.get(readings.start..readings.end)?.chunks_exact(readings.step) {
        if number(r, 0)? != 1 {
            continue;
        }
        let index = number(r, 4)?;
        if index >= names.len() / sensors.step {
            continue;
        }
        let offset = index * sensors.step;
        // Match original names, never a user's custom label. A GPU memory junction is not system RAM.
        let source = label(&names[offset + 8..offset + 136]);
        let name = label(&r[12..140]);
        let value = f64::from_le_bytes(r[284..292].try_into().ok()?) as f32;
        // SM2 v2 publishes a UTF-8 unit after the legacy, locale-dependent strings.
        let unit = r.get(444..460).filter(|u| u[0] != 0).unwrap_or(&r[268..284]);
        let c = match label(unit).as_str() {
            "℃" | "°c" | "c" | "\u{fffd}c" => value,
            "℉" | "°f" | "f" | "\u{fffd}f" => (value - 32.) / 1.8,
            _ => continue,
        };
        if !(1.0..=150.).contains(&c) {
            continue;
        }
        if source.starts_with("cpu ") || source.starts_with("cpu:") || source == "cpu" {
            let rank = match name.as_str() {
                "cpu package" if source.ends_with(": dts") => 4,
                "cpu package" | "cpu (tctl/tdie)" => 3,
                "cpu die (average)" | "cpu (tdie)" => 2,
                "core temperatures" | "core max" => 1,
                _ => 0,
            };
            if rank > 0 && rank >= cpu_rank {
                result.cpu = Some(if rank > cpu_rank { c } else { c.max(result.cpu.unwrap_or_default()) });
                cpu_rank = rank;
            }
        }
        if ["gpu", "vram", "video memory", "drive", "nvme", "smart:", "vrm"].iter().any(|k| source.contains(k)) {
            continue;
        }
        let module = ["dimm", "ddr4", "ddr5", "lpddr", "memory module"].iter().any(|k| source.contains(k));
        if matches!(name.as_str(), "dimm temperature" | "dram temperature" | "memory module temperature" | "lpddr temperature")
            || (module && matches!(name.as_str(), "temperature" | "module temperature" | "memory temperature"))
        {
            result.memory = Some(c.max(result.memory.unwrap_or_default()));
        }
    }
    Some(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1700000000;
    fn sample(records: &[(&str, &str, f64, &str)]) -> Vec<u8> {
        let start = 48;
        let s = 392;
        let r = 460;
        let n = records.len();
        let data = start + n * s;
        let mut b = vec![0; data + n * r];
        b[..4].copy_from_slice(b"SiWH");
        b[4] = 1;
        b[12..20].copy_from_slice(&NOW.to_le_bytes());
        for (i, v) in [start, s, n, data, r, n].into_iter().enumerate() {
            b[20 + i * 4..24 + i * 4].copy_from_slice(&(v as u32).to_le_bytes());
        }
        for (i, (sensor, name, value, unit)) in records.iter().enumerate() {
            let from = start + i * s + 8;
            b[from..from + sensor.len()].copy_from_slice(sensor.as_bytes());
            let p = data + r * i;
            b[p] = 1;
            b[p + 4] = i as u8;
            b[p + 12..p + 12 + name.len()].copy_from_slice(name.as_bytes());
            b[p + 268..p + 268 + unit.len()].copy_from_slice(unit.as_bytes());
            b[p + 284..p + 292].copy_from_slice(&value.to_le_bytes());
        }
        b
    }

    #[test]
    fn original_package_and_warmest_dimm_only() {
        let b = sample(&[
            ("CPU [#0]: Example", "Core Max", 82., "°C"),
            ("CPU [#0]: Example", "CPU Package", 56., "°C"),
            ("CPU [#0]: Example", "Core Distance to TjMAX", 35., "°C"),
            ("DIMM [#0]", "DIMM Temperature", 41., "°C"),
            ("DIMM [#1]", "DIMM Temperature", 113., "°F"),
            ("GPU [#0]", "GPU Memory Junction Temperature", 89., "°C"),
            ("Drive: SSD", "DRAM Temperature", 80., "°C"),
        ]);
        assert_eq!(decode(&b, NOW), Some(Readings { cpu: Some(56.), memory: Some(45.) }));
        let missing = sample(&[("ACPI", "TZ00", 28., "°C"), ("CPU [#0]", "CPU Package", f64::NAN, "°C"), ("GPU", "Memory Temperature", 55., "°C"), ("DIMM", "PMIC Temperature", 60., "°C")]);
        assert_eq!(decode(&missing, NOW), Some(Readings::default()));
    }

    #[test]
    fn v2_uses_the_utf8_unit_and_prefers_the_digital_thermal_sensor() {
        let mut b = sample(&[("CPU [#0]: Example: DTS", "CPU Package", 56., ""), ("CPU [#0]: Example: Enhanced", "CPU Package", 59., "")]);
        b[..4].copy_from_slice(b"HWiS");
        b[4] = 2;
        for r in b[48 + 2 * 392..].as_chunks_mut::<460>().0 {
            r[268..270].copy_from_slice(&[0xa1, 0xe6]);
            r[444..447].copy_from_slice("℃".as_bytes());
        }
        assert_eq!(decode(&b, NOW).unwrap().cpu, Some(56.));
    }

    #[test]
    fn reject_incomplete_inactive_and_stale_mappings() {
        let mut b = sample(&[("CPU [#0]", "CPU Package", 50., "°C")]);
        for n in 0..b.len() {
            assert!(decode(&b[..n], NOW).is_none());
        }
        assert!(decode(&b, NOW + 31).is_none());
        b[..4].copy_from_slice(b"DEAD");
        assert!(decode(&b, NOW).is_none());
        b[..4].copy_from_slice(b"SiWH");
        for i in [20, 24, 28, 32, 36, 40] {
            let mut corrupt = b.clone();
            corrupt[i..i + 4].fill(255);
            assert!(decode(&corrupt, NOW).is_none());
        }
    }
}
