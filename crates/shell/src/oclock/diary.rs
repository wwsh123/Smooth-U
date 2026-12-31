//! Only explicit submissions leave the DPAPI draft. A lost acknowledgement must
//! not create a second entry, even after restarting or crossing midnight.
use crate::xyos::label;
use serde_json::{json, Value};
use smooth_core::date::{minutes, Date};
use smooth_platform::{util, vault};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::core::GUID;

#[derive(Default)]
pub struct Diary {
    pub text: String,
    pub sending: bool,
    pub blocked: bool,
    request: Option<Value>,
    dirty: bool,
    saved: bool,
    failed: bool,
}

fn path() -> PathBuf {
    util::data_dir().join("oclock-draft.local")
}
fn protect(file: &Path, v: &Value) -> Option<()> {
    let raw = serde_json::to_vec(v).ok()?;
    let sealed = vault::seal(raw.clone());
    if sealed == raw {
        return None;
    }
    smooth_core::store::write_atomic(file, &sealed).ok()
}
fn load(file: &Path) -> Option<Value> {
    let data = std::fs::read(file).ok()?;
    serde_json::from_slice(&vault::unseal_required(data)?).ok()
}
impl Diary {
    pub fn open() -> Self {
        if matches!(path().try_exists(), Ok(false)) {
            return Self::default();
        }
        let v = load(&path()).unwrap_or_default();
        let Some(text) = v["text"].as_str() else { return Self { blocked: true, ..Default::default() } };
        let request = v["request"].is_object().then(|| v["request"].clone());
        Self { text: text.into(), failed: request.is_some(), request, ..Default::default() }
    }
    pub fn edit(&mut self, text: String) {
        if self.blocked || self.sending || self.text == text {
            return;
        }
        self.text = text;
        self.dirty = true;
        self.saved = false;
        self.failed = false;
        self.request = None;
    }
    pub fn persist(&mut self) {
        if self.dirty {
            self.dirty = protect(&path(), &json!({"text":self.text,"request":self.request})).is_none();
        }
    }
    pub fn prepare(&mut self, enabled: bool) -> Option<Value> {
        if self.sending || self.blocked || self.text.trim().is_empty() || !enabled {
            return None;
        }
        if self.request.is_none() {
            self.request = Some(request(&self.text, util::local_now())?);
            self.dirty = true;
        }
        self.persist();
        if self.dirty {
            return None;
        }
        self.sending = true;
        self.request.clone()
    }
    pub fn complete(&mut self, ok: bool) {
        self.sending = false;
        self.failed = !ok;
        if ok {
            self.edit(String::new());
            self.persist();
            self.saved = true;
        }
    }
    pub fn message(&self, enabled: bool) -> &'static str {
        if self.blocked {
            label("原草稿无法解密，已保护", "Old draft protected")
        } else if self.dirty {
            label("草稿未保存，请保留窗口", "Draft not saved · keep open")
        } else if self.sending {
            label("正在写入逍遥日记…", "Saving…")
        } else if self.failed {
            label("未确认写入，保留原文可重试", "Unconfirmed · retry unchanged")
        } else if self.saved {
            label("已写入逍遥日记", "Saved to XYOS")
        } else if !enabled {
            label("仅本机草稿 · 逍遥联动已关", "Local draft · XYOS off")
        } else if self.text.is_empty() {
            label("确认后才写入日记", "Submit to save to diary")
        } else {
            label("草稿已在本机加密保存", "Draft encrypted locally")
        }
    }
}
fn request(text: &str, now: i64) -> Option<Value> {
    let id = format!("{:?}", GUID::new().ok()?).replace('-', "").to_ascii_lowercase();
    let m = minutes(now);
    Some(json!({"requestId":id,"day":Date::of(now).key(),"time":format!("{:02}:{:02}",m/60,m%60),"text":text.trim()}))
}
fn receipt(v: &Value, r: &Value) -> bool {
    v["ok"] == true && v["day"] == r["day"] && v["requestId"] == r["requestId"] && v["revision"].as_u64().is_some_and(|n| n > 0)
}
pub fn append(r: &Value) -> Option<()> {
    let (root, file) = crate::xyos::diary_paths(&util::data_dir())?;
    write(&root, &file, r)
}
fn write(root: &Path, file: &Path, r: &Value) -> Option<()> {
    let node = PathBuf::from(std::env::var_os("ProgramFiles")?).join("nodejs/node.exe");
    let payload = serde_json::to_vec(r).ok()?;
    let mut child = Command::new(node)
        .arg(file)
        .arg("append-break-note")
        .arg(root)
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + Duration::from_secs(25);
    let mut input = child.stdin.take()?;
    let writer = std::thread::spawn(move || input.write_all(&payload));
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(80)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    writer.join().ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    receipt(&serde_json::from_slice(&out.stdout).ok()?, r).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_receipts_and_protected_draft() {
        let r = request(" 换行\n保留 ", Date::new(2026, 1, 1).at(1439)).unwrap();
        assert_eq!(r["time"], "23:59");
        assert_eq!(r["requestId"].as_str().unwrap().len(), 32);
        let mut v = json!({"ok":true,"requestId":r["requestId"],"day":"2026-01-01","revision":2});
        assert!(receipt(&v, &r));
        v["day"] = json!("2026-01-02");
        assert!(!receipt(&v, &r));
        if std::env::var_os("SMOOTH_HOME").is_none() {
            let file = std::env::temp_dir().join(r["requestId"].as_str().unwrap());
            protect(&file, &r).unwrap();
            assert_ne!(std::fs::read(&file).unwrap(), serde_json::to_vec(&r).unwrap());
            assert_eq!(load(&file), Some(r));
            std::fs::remove_file(file).unwrap();
        }
    }
    #[test]
    fn isolated_diary_retries() {
        let Some(script) = std::env::var_os("XYOS_TEST_DIARY") else { return };
        let r = request("oclock test\nsecond line", Date::new(2026, 1, 1).at(1439)).unwrap();
        let dir = std::env::temp_dir().join(r["requestId"].as_str().unwrap());
        std::fs::create_dir(&dir).unwrap();
        write(&dir, Path::new(&script), &r).unwrap();
        write(&dir, Path::new(&script), &r).unwrap();
        let db = smooth_platform::sqlite::Db::open(&dir.join("天机/日记.sqlite")).unwrap();
        assert_eq!(db.rows(c"SELECT count(*),max(revision) FROM diary_break_receipts", 0).unwrap()[0], ["1", "1"]);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
