//! XYOS clipboard archive. The caller supplies the paired, existing database.
//! No schema migration, Python process, or work on the window thread.
use crate::{sqlite::Db, util, wins};
use serde_json::Value;
use smooth_core::date::Date;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Source {
    pub app: String,
    pub title: String,
    pub url: String,
}

impl Source {
    pub fn foreground() -> Self {
        let h = wins::foreground();
        let path = util::process_path(wins::pid(util::hwnd(h))).unwrap_or_default();
        let app = Path::new(&path).file_name().and_then(|v| v.to_str()).unwrap_or("Unknown").to_owned();
        Self { app, title: wins::title(h), url: String::new() }
    }

    /// ActivityWatch is optional. Only request local metadata. Do not send the copied text or title.
    pub fn with_browser(mut self) -> Self {
        let browser = match self.app.to_ascii_lowercase().as_str() {
            "chrome.exe" => "chrome",
            "msedge.exe" => "edge",
            "firefox.exe" => "firefox",
            "opera.exe" => "opera",
            "brave.exe" => "brave",
            "arc.exe" => "arc",
            "vivaldi.exe" => "vivaldi",
            "zen.exe" => "zen",
            _ => return self,
        };
        let start = Instant::now();
        let Some(Value::Object(buckets)) = local("buckets", start) else { return self };
        let mut keys: Vec<_> = buckets.keys().filter(|k| k.starts_with("aw-watcher-web") && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))).collect();
        keys.sort_by_key(|k| !k.contains(browser));
        for key in keys.into_iter().take(6) {
            let Some(events) = local(&format!("buckets/{key}/events?limit=1"), start) else { break };
            let data = &events[0]["data"];
            let (Some(title), Some(url)) = (data["title"].as_str(), data["url"].as_str()) else { continue };
            if !title.is_empty() && self.title.contains(title) && url.len() < 8192 && (url.starts_with("https://") || url.starts_with("http://")) {
                self.url = url.to_owned();
                self.title = title.to_owned();
                break;
            }
        }
        self
    }
}

fn local(path: &str, start: Instant) -> Option<Value> {
    let remaining = || Duration::from_millis(350).checked_sub(start.elapsed()).filter(|d| !d.is_zero());
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], 5600)), remaining()?).ok()?;
    stream.set_write_timeout(remaining()).ok()?;
    write!(stream, "GET /api/0/{path} HTTP/1.0\r\nHost: 127.0.0.1:5600\r\nConnection: close\r\n\r\n").ok()?;
    let mut response = Vec::new();
    let mut buf = [0; 8192];
    loop {
        stream.set_read_timeout(remaining()).ok()?;
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        if response.len() + n > 256 * 1024 {
            return None;
        }
        response.extend_from_slice(&buf[..n]);
    }
    let (header, data) = std::str::from_utf8(&response).ok()?.split_once("\r\n\r\n")?;
    if header.split_whitespace().nth(1)? != "200" {
        return None;
    }
    serde_json::from_str(data).ok()
}

// Compatibility key for the existing corpus.content_hash column. Compare the content as well.
fn content_hash(text: &str) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_MD5_ALG_HANDLE};
    let mut digest = [0u8; 16];
    if !unsafe { BCryptHash(BCRYPT_MD5_ALG_HANDLE, None, text.as_bytes(), &mut digest) }.is_ok() {
        return None;
    }
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn connect(path: &Path, write: bool) -> Option<Db> {
    let db = if write { Db::update_corpus(path) } else { Db::open(path) }?;
    db.bound(c"PRAGMA busy_timeout=1500", &[], 256)?;
    db.bound(c"PRAGMA trusted_schema=OFF", &[], 256)?;
    let count = db.bound(c"SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('corpus','copy_logs')", &[], 256)?;
    (count.first()?.first()? == "2").then_some(db)
}

/// Each accepted copy produces exactly one log entry. Closing on any failure rolls back the transaction.
pub fn record(path: &Path, raw: &str, at: i64, source: &Source) -> Option<()> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let hash = content_hash(text)?;
    // Windows SQLite builds vary in local-time support. Match the vault's local civil timestamps.
    let local = util::to_local(at);
    let time = format!("{} {:02}:{:02}:{:02}", Date::of(local).key(), local / 3600 % 24, local / 60 % 60, local % 60);
    let db = connect(path, true)?;
    db.bound(c"BEGIN IMMEDIATE", &[], 1)?;
    let rows = db.bound(c"SELECT id, content=?2 FROM corpus WHERE content_hash=?1 LIMIT 2", &[&hash, text], 256)?;
    let id = match rows.as_slice() {
        [] => {
            let len = text.chars().count().to_string();
            db.bound(
                c"INSERT INTO corpus(content_hash,content,length,first_copied_at,last_copied_at,copy_count)
                 VALUES(?1,?2,?3,?4,?4,1)",
                &[&hash, text, &len, &time],
                1,
            )?;
            db.bound(c"SELECT last_insert_rowid()", &[], 256)?.first()?.first()?.clone()
        }
        [row] if row.get(1)? == "1" => {
            let id = row.first()?;
            db.bound(c"UPDATE corpus SET last_copied_at=?2,copy_count=copy_count+1 WHERE id=?1", &[id, &time], 1)?;
            id.clone()
        }
        _ => return None,
    };
    db.bound(
        c"INSERT INTO copy_logs(corpus_id,copied_at,app_name,window_title,url,is_retracted)
        VALUES(?1,?2,?3,?4,?5,0)",
        &[&id, &time, &source.app, &source.title, &source.url],
        1,
    )?;
    db.bound(c"COMMIT", &[], 1)?;
    Some(())
}

fn copied_at(time: &str) -> Option<i64> {
    let (day, hms) = time.split_once(' ')?;
    let day = Date::parse(day)?;
    if !(1970..=9999).contains(&day.y) {
        return None;
    }
    let mut parts = hms.split(':');
    let mut number = |max| parts.next()?.parse::<u8>().ok().filter(|n| *n < max).map(i64::from);
    let local = day.days() * 86400 + number(24)? * 3600 + number(60)? * 60 + number(60)?;
    let approximate = local - (util::to_local(local) - local);
    Some(local - (util::to_local(approximate) - approximate))
}

/// One row per distinct text, newest non-retracted event first. Do not transfer a whole archive to the UI.
pub fn recent(path: &Path, search: &str, limit: usize) -> Option<Vec<(String, i64)>> {
    let db = connect(path, false)?;
    let limit = limit.clamp(1, 500).to_string();
    let rows = db.bound(
        c"WITH latest AS (
        SELECT corpus_id, max(id) AS seq FROM copy_logs WHERE coalesce(is_retracted,0)=0 GROUP BY corpus_id
    ), selection AS (
        SELECT seq,corpus_id FROM latest JOIN corpus c ON c.id=latest.corpus_id
        WHERE (?1='' OR instr(lower(c.content),lower(?1))>0) AND length(CAST(c.content AS blob)) <= 1500000
        ORDER BY seq DESC LIMIT CAST(?2 AS INTEGER)
    )
    SELECT c.content,l.copied_at FROM selection s JOIN corpus c ON c.id=s.corpus_id
    JOIN copy_logs l ON l.id=s.seq ORDER BY s.seq DESC",
        &[search, &limit],
        1_500_000,
    )?;
    Some(
        rows.into_iter()
            .filter_map(|mut row| {
                let at = copied_at(&row.pop()?)?;
                Some((row.pop()?, at))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn text_reuse_retraction_and_failed_log_write() {
        let dir = std::env::temp_dir().join(format!("smooth-corpus-{:?}", windows::core::GUID::new().unwrap()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("corpus.db");
        assert!(record(&path, "abc", 100, &Source::default()).is_none());
        assert!(!path.exists());
        fs::write(&path, []).unwrap();
        let db = Db::update_corpus(&path).unwrap();
        assert!(record(&path, "abc", 100, &Source::default()).is_none());
        db.rows(c"CREATE TABLE corpus(id INTEGER PRIMARY KEY,content_hash TEXT UNIQUE,content TEXT,length INTEGER,first_copied_at DATETIME,last_copied_at DATETIME,copy_count INTEGER)", 0).unwrap();
        db.rows(c"CREATE TABLE copy_logs(id INTEGER PRIMARY KEY,corpus_id INTEGER,copied_at DATETIME,app_name TEXT,window_title TEXT,url TEXT,is_retracted INTEGER)", 0).unwrap();
        let ctx = Source { app: "fixture.exe".into(), title: "title ' ?1".into(), url: "https://example.invalid/".into() };
        let start = 1_800_000_000;
        assert!(record(&path, "   ", start, &ctx).is_none());
        record(&path, " abc\r\n", start, &ctx).unwrap();
        record(&path, "雨 ' ?1 🙂", start + 1, &ctx).unwrap();
        record(&path, "abc", start + 2, &ctx).unwrap();
        assert_eq!(db.rows(c"SELECT content_hash,copy_count FROM corpus WHERE id=1", 0).unwrap(), [["900150983cd24fb0d6963f7d28e17f72", "2"]]);
        assert_eq!(db.rows(c"SELECT length FROM corpus WHERE id=2", 0).unwrap(), [["8"]]);
        assert_eq!(db.rows(c"SELECT count(*),app_name,window_title,url FROM copy_logs", 0).unwrap(), [["3", "fixture.exe", "title ' ?1", "https://example.invalid/"]]);
        assert_eq!(recent(&path, "", 1).unwrap(), vec![("abc".into(), start + 2)]);
        assert_eq!(recent(&path, "' ?1", 10).unwrap(), vec![("雨 ' ?1 🙂".into(), start + 1)]);
        db.rows(c"UPDATE copy_logs SET is_retracted=1 WHERE id>1", 0).unwrap();
        assert_eq!(recent(&path, "", 10).unwrap(), vec![("abc".into(), start)]);
        db.rows(c"CREATE TRIGGER broken BEFORE INSERT ON copy_logs BEGIN SELECT RAISE(ABORT,'test'); END", 0).unwrap();
        assert!(record(&path, "abc", start + 3, &ctx).is_none());
        assert!(record(&path, "new", start + 4, &ctx).is_none());
        assert_eq!(db.rows(c"SELECT count(*),sum(copy_count) FROM corpus", 0).unwrap(), [["2", "3"]]);
        drop(db);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
