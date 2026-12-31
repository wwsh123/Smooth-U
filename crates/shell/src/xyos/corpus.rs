//! Single clipboard stream. Writes and reads share one FIFO, but never block the UI.
use super::{label, offline};
use crate::app::App;
use crate::jobs::{Link, Msg};
use crate::state::{Field, What};
use crate::views::topic;
use smooth_core::config::Config;
use smooth_core::stash::StashKind;
use smooth_platform::{corpus, util};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

type Rows = Vec<(String, i64)>;
enum Work {
    Read(u64, String, usize),
    Copy(String, i64, corpus::Source),
}

pub enum Reply {
    Page(u64, bool, Rows),
    Failed,
    Saved,
}

pub fn enabled(cfg: &Config) -> bool {
    cfg.home.xyos && cfg.feeds.clipboard && cfg.feeds.xy_corpus
}

fn eligible(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && !smooth_core::secrets::looks_secret(t) && (t.len() > 512 || smooth_core::codes::find(t).is_none())
}

#[derive(Default)]
pub struct Archive {
    writer: Option<(Sender<Work>, JoinHandle<()>)>,
    turn: Arc<AtomicU64>,
    failed: bool,
}
impl Archive {
    fn send(&mut self, work: Work, link: &Link) {
        let (tx, _) = self.writer.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let link = link.clone();
            let turn = self.turn.clone();
            let join = thread::spawn(move || {
                let dir = util::data_dir();
                while let Ok(item) = rx.recv() {
                    let result = match item {
                        Work::Read(ticket, query, limit) => {
                            if ticket != turn.load(SeqCst) {
                                continue;
                            }
                            let rows = offline::corpus_file(&dir).and_then(|path| corpus::recent(&path, &query, limit));
                            if ticket != turn.load(SeqCst) {
                                continue;
                            }
                            rows.map(|mut rows| {
                                rows.retain(|(text, _)| eligible(text));
                                Reply::Page(ticket, !query.is_empty(), rows)
                            })
                        }
                        Work::Copy(text, time, source) => {
                            let source = source.with_browser();
                            offline::corpus_file(&dir).and_then(|p| corpus::record(&p, &text, time, &source)).map(|_| Reply::Saved)
                        }
                    };
                    link.send(Msg::Corpus(result.unwrap_or(Reply::Failed)));
                }
            });
            (tx, join)
        });
        if tx.send(work).is_err() {
            link.send(Msg::Corpus(Reply::Failed));
        }
    }

    /// Close the queue and finish already accepted copies before shutdown.
    pub fn finish(&mut self) {
        self.turn.fetch_add(1, SeqCst);
        if let Some((tx, task)) = self.writer.take() {
            drop(tx);
            let _ = task.join();
        }
    }
}

impl App {
    pub fn corpus_read(&mut self, search: &str) {
        if !enabled(&self.st.cfg) {
            return;
        }
        let ticket = self.archive.turn.fetch_add(1, SeqCst) + 1;
        let query = search.split_whitespace().max_by_key(|s| s.len()).unwrap_or_default();
        self.archive.send(Work::Read(ticket, query.chars().take(256).collect(), self.st.cfg.feeds.remember), &self.link);
    }

    pub fn corpus_copy(&mut self, text: &str, time: i64) {
        if !enabled(&self.st.cfg) || !eligible(text) {
            return;
        }
        self.archive.send(Work::Copy(text.trim().to_owned(), time, corpus::Source::foreground()), &self.link);
    }

    pub fn corpus_hide(&mut self, id: Option<u64>) {
        if !enabled(&self.st.cfg) {
            return;
        }
        let stash = &mut self.st.stash;
        if let Some(id) = id {
            if let Some(StashKind::Text(text)) = stash.get(id).map(|i| &i.kind) {
                let key = util::sha256(text.trim().as_bytes());
                stash.corpus_hidden.insert(key, util::now());
            }
        } else {
            stash.corpus_cleared = util::now();
            stash.corpus_hidden.clear();
        }
    }

    pub fn corpus_reset(&mut self) {
        self.archive.turn.fetch_add(1, SeqCst);
        self.st.stash.overlay_texts(vec![], false);
        self.archive.failed = false;
        self.dirty |= topic::LISTS;
        self.corpus_read("");
    }

    pub fn corpus_reply(&mut self, reply: Reply) {
        if !enabled(&self.st.cfg) {
            return;
        }
        match reply {
            Reply::Saved => self.archive.failed = false,
            Reply::Failed => {
                if !self.archive.failed {
                    self.say("XYOS", label("剪贴板库暂不可用，暂存区仍可使用", "Clipboard database unavailable. The local stash still works."));
                }
                self.archive.failed = true;
            }
            Reply::Page(ticket, searching, mut rows) => {
                if ticket != self.archive.turn.load(SeqCst) || searching && self.panel() != Some(&What::Clips) {
                    return;
                }
                let days = self.st.cfg.feeds.forget_days;
                let before = util::now() - i64::from(days) * 86400;
                let stash = &mut self.st.stash;
                rows.retain(|(t, at)| (days == 0 || *at >= before) && (stash.corpus_hidden.is_empty() || stash.corpus_hidden.get(&util::sha256(t.as_bytes())).is_none_or(|hidden| *at > *hidden)));
                stash.overlay_texts(rows, searching);
                if self.panel() == Some(&What::Clips) {
                    self.list_clips();
                }
                self.dirty |= topic::LISTS;
                self.archive.failed = false;
            }
        }
    }

    pub fn corpus_search(&mut self) {
        if enabled(&self.st.cfg) {
            let search = self.st.draft(Field::Clips).to_owned();
            self.corpus_read(&search);
        }
    }
}

/// Read-only deployment check, never print text, paths or source metadata.
pub fn check() -> i32 {
    let dir = util::data_dir();
    let cfg = Config::load(&dir.join("config.toml"));
    if !enabled(&cfg) {
        return 2;
    }
    match offline::corpus_file(&dir).and_then(|db| corpus::recent(&db, "", cfg.feeds.remember)) {
        Some(rows) => {
            println!("corpus readable, {} eligible recent texts", rows.iter().filter(|(s, _)| eligible(s)).count());
            0
        }
        None => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::stash::{Sort, Stash};

    #[test]
    fn separate_opt_in_and_filtering() {
        let mut cfg = Config::default();
        cfg.home.xyos = true;
        assert!(!enabled(&cfg));
        cfg.feeds.xy_corpus = true;
        assert!(enabled(&cfg));
        cfg.home.xyos = false;
        assert!(!enabled(&cfg));
        cfg.home.xyos = true;
        cfg.feeds.clipboard = false;
        assert!(!enabled(&cfg));
        assert!(eligible("明天下午的安排"));
        assert!(!eligible("  "));
        assert!(!eligible("验证码 123456"));
        assert!(!eligible(&format!("ghp_{}", "test123xyz".repeat(4))));
    }

    #[test]
    fn borrowed_history_is_searchable_but_local_text_pins_and_clear_are_preserved() {
        let mut cache = Stash::default();
        cache.push(StashKind::Text(" exact ".into()), 40, None);
        cache.push(StashKind::Files(vec!["picture.png".into()]), 50, None);
        let rows = vec![("exact".into(), 40), ("旧的笔记".into(), 30), ("review".into(), 20)];
        cache.overlay_texts(rows.clone(), false);
        assert_eq!(cache.items.len(), 4);
        let ids = cache.find("旧的", Sort::Texts);
        assert_eq!(ids.len(), 1);
        cache.overlay_texts(rows.clone(), false);
        assert_eq!(cache.find("旧的", Sort::Texts), ids);
        assert!(matches!(&cache.items[1].kind,StashKind::Text(t) if t==" exact "));
        let saved: Stash = serde_json::from_slice(&serde_json::to_vec(&cache).unwrap()).unwrap();
        assert_eq!(saved.items.len(), 2);
        cache.items[2].pinned = true;
        cache.corpus_cleared = 60;
        cache.clear();
        cache.overlay_texts(rows, false);
        assert_eq!(cache.items.len(), 1);
        assert!(cache.items[0].pinned);
        cache.overlay_texts(vec![("new".into(), 70)], false);
        cache.push(StashKind::Text("new".into()), 80, None);
        assert_eq!(cache.items.len(), 2);
        assert!(!cache.items[0].borrowed);
    }
}
