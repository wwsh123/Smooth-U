//! Standalone Windows path. No daemon, SQL writes, imported JS or cached task list.
use super::{date, label, title};
use serde_json::{json, Value};
use smooth_core::date::Date;
use smooth_platform::{sqlite::Db, util, vault};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;
use windows::core::HSTRING;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_YESNO};

const FILE: &str = "xyos-v1.local";
const LIMIT: u64 = 128 * 1024;

pub(super) fn forget(dir: &Path) {
    let _ = fs::remove_file(dir.join(FILE));
}

fn saved(dir: &Path) -> Option<Vec<u8>> {
    let file = dir.join(FILE);
    if file.metadata().ok()?.len() > LIMIT {
        return None;
    }
    vault::unseal_required(fs::read(file).ok()?)
}

pub(super) fn remember(dir: &Path, spec: &Value, cancel: &AtomicBool) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    if spec["v"] != 1 {
        forget(dir);
        return;
    }
    let plain = spec.to_string().into_bytes();
    if saved(dir).as_ref() == Some(&plain) {
        return;
    }
    let sealed = vault::seal(plain.clone());
    if sealed == plain || sealed.len() as u64 > LIMIT || smooth_core::store::write_atomic(&dir.join(FILE), &sealed).is_err() || cancel.load(Ordering::Acquire) {
        forget(dir);
    }
}

// Only regular vault-relative paths under a local drive. Reject junctions, ADS and aliases.
fn inside(root: &Path, name: &str) -> Option<PathBuf> {
    let mut path = root.to_owned();
    for part in name.split('/') {
        if part.is_empty() || part.contains(['\\', ':', '\0']) || part.ends_with([' ', '.']) {
            return None;
        }
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(m) => {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return None,
        }
    }
    Some(path)
}

fn config(root: &Path, file: &str) -> Option<Value> {
    let path = inside(root, file)?;
    if path.metadata().ok()?.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

struct Binding {
    spec: Value,
    root: PathBuf,
    database: PathBuf,
}
impl Binding {
    fn load(dir: &Path) -> Option<Self> {
        let spec: Value = serde_json::from_slice(&saved(dir)?).ok()?;
        let root = PathBuf::from(spec["root"].as_str()?);
        if spec["v"] != 1 || !root.is_absolute() || !matches!(root.components().next()?, Component::Prefix(p) if matches!(p.kind(), Prefix::Disk(_))) {
            return None;
        }
        let database = inside(&root, spec["db"].as_str()?)?;
        let settings = inside(&root, spec["config"].as_str()?)?;
        let enabled = config(&settings, "community-plugins.json")?;
        let plugins = enabled.as_array()?;
        let app = config(&settings, "app.json")?;
        if !plugins.iter().any(|p| p == "xy-os")
            || !plugins.iter().any(|p| p == "smooth-u-xyos")
            || !app.is_object()
            || app.get("userIgnoreFilters").unwrap_or(&json!([])) != &spec["ignored"]
            || !database.is_file()
            || database.extension()? != "sqlite"
        {
            return None;
        }
        Some(Self { spec, root, database })
    }

    fn unchanged(&self, item: &Value) -> Option<bool> {
        let file = inside(&self.root, item[0].as_str()?)?;
        match file.metadata() {
            Ok(m) => Some(m.is_file() && m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() == item[1].as_u64()? as u128),
            Err(e) => Some(e.kind() == std::io::ErrorKind::NotFound && item[1].is_null()),
        }
    }

    fn read(&self, today: Date, on: Option<Date>) -> Option<Value> {
        let deps: Vec<_> = self.spec["files"].as_array()?.iter().map(|p| self.unchanged(p) == Some(true)).collect();
        let allowed = self.spec["allowed"].as_object()?;
        let same_day = date(&self.spec["day"])? == today;
        let db = Db::open(&self.database)?;
        db.rows(c"PRAGMA trusted_schema=OFF", 0)?;
        let rows = db.rows(
            c"SELECT task_id,summary,revision,scheduled_date,due_date,data_json FROM tasks
            WHERE status IN ('todo','doing') AND archived_at IS NULL AND length(summary)<=4096 AND length(data_json)<=65536
            ORDER BY CASE priority WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END, task_id LIMIT 4097",
            0,
        )?;
        drop(db);
        if rows.len() > 4096 {
            return None;
        }
        let mut tasks = vec![];
        let mut blocks = vec![];
        for row in rows {
            let [id, summary, revision, when, due, raw] = row.as_slice() else { return None };
            let digest = util::sha256(format!("{id}\0{summary}").as_bytes());
            let Some(grant) = allowed.get(&digest) else { continue };
            if grant[0].as_u64()? != revision.parse::<u64>().ok()? || !grant[2].as_array()?.iter().all(|i| i.as_u64().and_then(|v| deps.get(v as usize)) == Some(&true)) {
                continue;
            }
            let Ok(meta) = serde_json::from_str::<Value>(raw) else { continue };
            let name = json!(summary.trim());
            if !meta.is_object() || title(&name).is_none() || meta["locked"] == true || meta["retired"] == true || meta["meta_waiting_for"].as_str().is_some_and(|s| !s.is_empty()) {
                continue;
            }
            let scheduled = date(&json!(when));
            let running = meta["meta_execution"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).is_some_and(|v| v["runningSince"].is_number());
            let rank = if same_day { grant[1].as_i64()? } else { -1 };
            let on_day = scheduled == Some(today);
            let other = on.is_some_and(|d| d != today);
            let show = if other { scheduled == on && minute(&meta["meta_day_start"]).is_none() } else { running || on_day || rank >= 0 || due.get(..10) == Some(today.key().as_str()) };
            if show {
                let kind = if other {
                    "planned"
                } else if running {
                    "running"
                } else if on_day {
                    "today"
                } else {
                    "suggestion"
                };
                let task = json!({"title":name,"key":digest.get(..32)?,"kind":kind,"finish":false,"timer":""});
                tasks.push(((!running, if rank >= 0 { rank } else { 3 }, !on_day), task));
            }
            if scheduled.is_some_and(|d| (today..=today.add(44)).contains(&d) || on == Some(d)) && blocks.len() < 256 {
                if let (Some(a), Some(b)) = (minute(&meta["meta_day_start"]), minute(&meta["meta_day_end"])) {
                    if a < b {
                        blocks.push(json!({"day":when,"start":a,"end":b,"title":name,"linked":meta["meta_smooth_parent_task"].is_string()}));
                    }
                }
            }
        }
        tasks.sort_by_key(|t| t.0);
        let tasks: Vec<_> = tasks.into_iter().take(if on.is_some() { 96 } else { 3 }).map(|(_, t)| t).collect();
        Some(json!({"v":1,"ok":true,"offline":true,"day":today.key(),"on":on.map(|d|d.key()),"tasks":tasks,"blocks":blocks}))
    }
}

fn minute(v: &Value) -> Option<i64> {
    let s = v.as_str()?;
    let (h, m) = s.split_once(':')?;
    if s.len() != 5 || h.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

// Interoperable with the XYOS pending capture protocol. Never promote or mutate a task.
// Publish a completely written file under a fresh, non-overwriting name.
fn save(binding: &Binding, day: Date, text: &str) -> Option<()> {
    super::draft(text)?;
    let folder = inside(&binding.root, binding.spec["capture"].as_str()?)?;
    fs::create_dir_all(&folder).ok()?;
    let id = format!("CAP-{:?}", windows::core::GUID::new().ok()?);
    let utc = util::now();
    let created = format!("{}T{:02}:{:02}:{:02}.000Z", Date::of(utc).key(), utc / 3600 % 24, utc / 60 % 60, utc % 60);
    let meta = json!({"draft":true,"capture_id":id,"capture_date":day.key(),"capture_source":"Smooth U",
        "capture_status":"pending","capture_created":created,"capture_original":text,"capture_attempt":null,
        "capture_result":null,"capture_error":null,"capture_round":0});
    let mut doc = String::from("---\n");
    for (key, value) in meta.as_object()? {
        doc.push_str(&format!("{key}: {value}\n"));
    }
    let tick = char::from(96);
    let width = text.split(|c| c != tick).map(str::len).max().unwrap_or(0);
    let fence = tick.to_string().repeat(3.max(width + 1));
    doc.push_str(&format!("---\n\n{fence}text\n{text}\n{fence}\n"));
    let temp = folder.join(format!(".{id}.tmp"));
    let mut file = fs::File::create_new(&temp).ok()?;
    let written = file.write_all(doc.as_bytes()).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::hard_link(&temp, folder.join(format!("{id}.md"))));
    let _ = fs::remove_file(temp);
    result.ok()
}

/// Only the trusted paired vault supplies a diary integration, never notification or clipboard input.
pub(crate) fn diary_paths(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let root = Binding::load(dir)?.root;
    let file = inside(&root, "脚本/xy/integrations/diary_store.cjs")?;
    file.is_file().then_some((root, file))
}

/// The optional clipboard writer is limited to this one existing vault file, independent of the task DB.
pub(super) fn corpus_file(dir: &Path) -> Option<PathBuf> {
    let path = inside(&Binding::load(dir)?.root, "corpus.db")?;
    path.is_file().then_some(path)
}

// Wake the paired vault only after an explicit AI click. No user text in the URI.
pub(super) fn wake_editor(dir: &Path) -> Option<()> {
    let binding = Binding::load(dir)?;
    let name = smooth_core::search::encode(binding.root.file_name()?.to_str()?);
    util::open(&format!("obsidian://smooth-xyos?vault={name}&intent=compose")).then_some(())
}

pub(super) fn request(dir: &Path, q: &Value, cancel: &AtomicBool) -> Option<Value> {
    let binding = Binding::load(dir)?;
    let day = Date::of(util::local_now());
    let live = || !cancel.load(Ordering::Acquire) && Date::of(util::local_now()) == day;
    if !live() {
        return None;
    }
    let heading = HSTRING::from(label("逍遥 OS · 本机数据库", "XYOS · Local database"));
    match q["op"].as_str()? {
        "read" => return binding.read(day, q.get("on").and_then(date)),
        "draft" => {
            let text = q["text"].as_str()?;
            super::draft(text)?;
            let question = label("将以下内容保存到逍遥 OS 随手记？仅保存草稿，不创建任务。", "Save this pending XYOS draft? No task will be created.");
            let preview: String = text.chars().take(550).collect();
            let more = if preview.len() < text.len() { label("…（预览已截断，将保存全文）", "… (preview truncated, full text will be saved)") } else { "" };
            let msg = HSTRING::from(format!("{question}\n\n{preview}{more}"));
            let answer = unsafe { MessageBoxW(None, &msg, &heading, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND) };
            if answer != IDYES {
                return Some(json!({"ok":true,"offline":true,"cancelled":true}));
            }
            if !live() || Binding::load(dir)?.spec != binding.spec {
                return None;
            }
            save(&binding, day, text)?;
        }
        "detail" => {
            let view = binding.read(day, q.get("on").and_then(date))?;
            let task = view["tasks"].as_array()?.iter().find(|t| t["key"] == q["key"])?;
            let msg = HSTRING::from(format!("{}\n\n{}", title(&task["title"])?, label("只读查看。点「打开逍遥」可进入执行工作台。", "Read only. Use Open XYOS for the workbench.")));
            unsafe { MessageBoxW(None, &msg, &heading, MB_OK | MB_SETFOREGROUND) };
        }
        "desk" => {
            let name = smooth_core::search::encode(binding.root.file_name()?.to_str()?);
            if !util::open(&format!("obsidian://smooth-xyos?vault={name}")) {
                return None;
            }
        }
        _ => return None,
    }
    Some(json!({"v":1,"ok":true,"offline":true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards() {
        assert!(vault::unseal_required(br#"{"v":1}"#.to_vec()).is_none());
        for bad in ["../outside", "/abs", r"\\server\file", "C:relative", "ok/.. /other", "a:b", "notes//file"] {
            assert!(inside(Path::new("."), bad).is_none());
        }
        for bad in ["00-00", "24:00", "09:60", "08:1", "-1:15"] {
            assert_eq!(minute(&json!(bad)), None);
        }
        assert_eq!(minute(&json!("12:31")), Some(751));
    }

    #[test]
    #[ignore = "Run via node xyos/tests/offline.cjs <path to smooth test binary>"]
    fn standalone() {
        let dir = PathBuf::from(std::env::var_os("XYOS_FIXTURE_DIR").unwrap());
        let stage = std::env::var("XYOS_FIXTURE_STEP").unwrap();
        let cancel = AtomicBool::new(false);
        let day = Date::new(2026, 12, 31);
        let query = json!({"op":"read","v":1,"local":true});
        let call = |op| super::super::exchange(&dir, json!({"op":op,"v":1}), &cancel);
        if stage == "bind" {
            let spec = config(&dir, "grant.json").unwrap();
            remember(&dir, &spec, &cancel);
            assert_ne!(fs::read(dir.join(FILE)).unwrap(), spec.to_string().as_bytes());
            assert!(call("start").is_none() && call("finish").is_none() && call("pause").is_none());
            let binding = Binding::load(&dir).unwrap();
            let data = binding.read(day, None).unwrap();
            let view = super::super::Snapshot::parse(&data, day).unwrap();
            assert!(view.offline && view.tasks.len() == 1 && view.tasks[0].timer.is_empty() && !view.tasks[0].finish);
            assert_eq!(view.tasks[0].title, "Example");
            let tasks = binding.read(day, Some(day.add(7))).unwrap();
            assert_eq!(tasks["tasks"][0]["kind"], "planned");
            assert_eq!(tasks["tasks"][0]["title"], "Book room");
            let far = binding.read(day, Some(Date::new(2027, 3, 4))).unwrap();
            let distant = super::super::Snapshot::parse(&far, day).unwrap();
            assert!(distant.blocks.iter().any(|b| b.title.ends_with("↳ Meeting")));
            assert_eq!(view.blocks.len(), 2);
            assert_eq!(view.blocks[0].start, day.at(540));
            assert_eq!(binding.read(day.add(1), None).unwrap()["tasks"][0]["title"], "Tomorrow");
            save(&binding, day, "测试\n---\n- [ ] sample\n\x60\x60\x60\x60\nquote: \"ok\"").unwrap();
        } else if stage == "changed" {
            let view = Binding::load(&dir).unwrap().read(day, None).unwrap();
            assert_eq!(view["tasks"], json!([]));
            assert_eq!(view["blocks"].as_array().unwrap().len(), 1);
            assert!(call("read").unwrap()["offline"] == true);
        } else if stage == "revoked" {
            let view = Binding::load(&dir).unwrap().read(day, None).unwrap();
            assert_eq!(view["tasks"], json!([]));
            assert_eq!(view["blocks"], json!([]));
        } else {
            assert_eq!(stage, "disabled");
            assert!(super::super::exchange(&dir, query, &cancel).is_none());
            forget(&dir);
            assert!(!dir.join(FILE).exists());
        }
    }
}
