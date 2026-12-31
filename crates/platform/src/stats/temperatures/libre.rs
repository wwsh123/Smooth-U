//! Optional local SmoothUSensors service. Opening the read-only pipe is the entire subscription.
//! Do not wait for hardware initialization, or let a pipe server impersonate the shell.
use super::Readings;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::SECURITY_ANONYMOUS;
use windows::Win32::System::Pipes::PeekNamedPipe;

const PIPE: &str = r"\\.\pipe\SmoothU.Local.Temperatures.v1";
const SIZE: usize = 16;
const MAX_AGE: u64 = 10;

#[derive(Default)]
pub(super) struct Client {
    pipe: Option<File>,
    last: Option<Instant>,
    frame: Option<[u8; SIZE]>,
}

impl Client {
    pub fn read(&mut self, now: Instant) -> Option<Readings> {
        if self.pipe.is_none() {
            if self.last.is_some_and(|t| now.duration_since(t) < Duration::from_secs(5)) {
                return None;
            }
            self.last = Some(now);
            self.pipe = OpenOptions::new().read(true).security_qos_flags(SECURITY_ANONYMOUS.0).open(PIPE).ok();
        }
        let pipe = self.pipe.as_mut()?;
        match drain(pipe) {
            Ok(Some(bytes)) => {
                self.frame = Some(bytes);
                self.last = Some(now);
            }
            Ok(None) if self.last.is_some_and(|t| now.duration_since(t) < Duration::from_secs(MAX_AGE)) => {}
            _ => {
                *self = Self::default();
                return None;
            }
        }
        decode(self.frame?, crate::util::now())
    }
}

// One reader per pipe. Only consume complete frames already in the buffer, with bounded work per tick.
fn drain(pipe: &mut File) -> std::io::Result<Option<[u8; SIZE]>> {
    let mut available = 0;
    unsafe { PeekNamedPipe(HANDLE(pipe.as_raw_handle()), None, 0, None, Some(&mut available), None)? };
    let mut frame = None;
    for _ in 0..(available as usize / SIZE).min(256) {
        let mut bytes = [0; SIZE];
        pipe.read_exact(&mut bytes)?;
        frame = Some(bytes);
    }
    Ok(frame)
}

fn decode(frame: [u8; SIZE], now: i64) -> Option<Readings> {
    let timestamp = i64::from_le_bytes(frame[4..12].try_into().ok()?);
    if &frame[..4] != b"SUT1" || timestamp > now || now.abs_diff(timestamp) > MAX_AGE {
        return None;
    }
    let field = |i| {
        let raw = u16::from_le_bytes([frame[i], frame[i + 1]]);
        (100..=15000).contains(&raw).then_some(raw as f32 / 100.)
    };
    Some(Readings { cpu: field(12), memory: field(14) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_version_and_freshness_and_validates_temperature_fields_independently() {
        let mut b = *b"SUT1\x01\0\0\0\0\0\0\0\x80\x16\0\0";
        assert_eq!(decode(b, 3), Some(Readings { cpu: Some(57.6), memory: None }));
        assert_eq!(decode(b, 0), None);
        assert_eq!(decode(b, 12), None);
        b[12..].copy_from_slice(&[0xff, 0xff, 0xa0, 0x0f]);
        assert_eq!(decode(b, 1), Some(Readings { cpu: None, memory: Some(40.) }));
        b[3] = b'2';
        assert_eq!(decode(b, 2), None);
    }
}
