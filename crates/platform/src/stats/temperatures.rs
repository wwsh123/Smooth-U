//! Optional sensor readings. Never treat an ACPI zone or a drive threshold as a current temperature.
mod hwinfo;
mod libre;
use super::{drive, fixed, query};
use std::mem::offset_of;
use std::time::{Duration, Instant};
use windows::Win32::System::Ioctl::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Temperatures {
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
    pub drives: Vec<DriveTemperature>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DriveTemperature {
    pub letters: Vec<char>,
    pub celsius: Option<i16>,
}

impl Temperatures {
    pub fn disk(&self, letter: char) -> Option<f32> {
        self.drives.iter().find(|d| d.letters.contains(&letter))?.celsius.map(f32::from)
    }
}

#[derive(Default, Debug, PartialEq)]
struct Readings {
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
}

#[derive(Default)]
pub(super) struct Thermometer {
    libre: libre::Client,
    disks: Option<(Instant, Vec<DriveTemperature>)>,
}

impl Thermometer {
    pub fn sample(&mut self, now: Instant) -> Temperatures {
        // Disk temperatures change slowly. Unsupported devices get the same backoff.
        if self.disks.as_ref().is_none_or(|(last, _)| now.duration_since(*last) >= Duration::from_secs(15)) {
            self.disks = Some((now, by_device(fixed().into_iter().filter_map(|l| Some((l, drive(l)?))), read_drive)));
        }
        let mut values = self.libre.read(now).unwrap_or_default();
        if values.cpu.is_none() || values.memory.is_none() {
            let other = hwinfo::read().unwrap_or_default();
            values.cpu = values.cpu.or(other.cpu);
            values.memory = values.memory.or(other.memory);
        }
        Temperatures { memory: values.memory, cpu: values.cpu, drives: self.disks.as_ref().unwrap().1.clone() }
    }
}

fn by_device(volumes: impl Iterator<Item = (char, u32)>, read: impl Fn(u32) -> Option<i16>) -> Vec<DriveTemperature> {
    let mut groups = std::collections::BTreeMap::<u32, Vec<char>>::new();
    for (letter, id) in volumes {
        groups.entry(id).or_default().push(letter);
    }
    groups.into_iter().map(|(id, letters)| DriveTemperature { letters, celsius: read(id) }).collect()
}

// The driver returns a variable length array. Keep bytes until the descriptor and sensor count have been checked.
#[repr(align(8))]
struct Response([u8; 4096]);
impl Default for Response {
    fn default() -> Self {
        Self([0; 4096])
    }
}
fn read_drive(id: u32) -> Option<i16> {
    let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceTemperatureProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    let (b, n) = query::<_, Response>(&format!(r"\\.\PhysicalDrive{id}"), IOCTL_STORAGE_QUERY_PROPERTY, Some(&q))?;
    decode(b.0.get(..n)?)
}

fn decode(data: &[u8]) -> Option<i16> {
    type Header = STORAGE_TEMPERATURE_DATA_DESCRIPTOR;
    type Sensor = STORAGE_TEMPERATURE_INFO;
    const START: usize = offset_of!(Header, TemperatureInfo);
    let at = offset_of!(Header, Size);
    let len = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
    let data = data.get(..len)?;
    let at = offset_of!(Header, InfoCount);
    let count = u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize;
    let sensors = data.get(START..START + count * size_of::<Sensor>())?;
    for s in sensors.as_chunks::<{ size_of::<Sensor>() }>().0 {
        // Only index zero describes the device as a whole. Other sensors can be internal hot spots.
        let at = offset_of!(Sensor, Index);
        if u16::from_le_bytes([s[at], s[at + 1]]) == 0 {
            let at = offset_of!(Sensor, Temperature);
            let t = i16::from_le_bytes([s[at], s[at + 1]]);
            return (1..=150).contains(&t).then_some(t);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_device_temperature_not_a_threshold_or_secondary_sensor() {
        let mut b = [0u8; 56];
        b[0] = 40;
        b[4] = 56;
        b[8] = 85;
        b[10] = 82;
        b[12] = 2;
        b[24] = 1;
        b[26] = 68;
        b[42] = 46;
        assert_eq!(decode(&b), Some(46));
        for n in 0..b.len() {
            assert_eq!(decode(&b[..n]), None);
        }
        b[12] = 3;
        assert_eq!(decode(&b), None);
        b[12] = 1;
        assert_eq!(decode(&b), None);
        b[12] = 2;
        for t in [i16::MIN, 0, -1, 200, i16::MAX] {
            b[42..44].copy_from_slice(&t.to_le_bytes());
            assert_eq!(decode(&b), None);
        }
    }

    #[test]
    fn shared_volumes_are_read_once_and_missing_sensors_keep_their_slot() {
        let calls = std::cell::Cell::new(0);
        let drives = by_device([('C', 0), ('D', 0), ('E', 1), ('F', 2)].into_iter(), |id| {
            calls.set(calls.get() + 1);
            [Some(46), Some(59), None][id as usize]
        });
        assert_eq!(calls.get(), 3);
        let t = Temperatures { drives, ..Default::default() };
        assert_eq!(t.drives.len(), 3);
        assert_eq!(t.disk('D'), Some(46.));
        assert_eq!(t.disk('E'), Some(59.));
        assert_eq!(t.disk('F'), None);
        assert_eq!(Temperatures::default().disk('C'), None);
    }
}
