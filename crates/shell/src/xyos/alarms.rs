//! Account-local XYOS reminders independent of the legacy calendar's lead time.
use super::{label, offline, send, Snapshot};
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::state::To;
use serde_json::json;
use smooth_core::date::Date;
use smooth_core::ics::Event;
use smooth_platform::util;
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const FILE: &str = "xyos-reminders.json";
#[derive(Default)]
pub struct Alarms {
    pending: Option<Arc<AtomicBool>>,
    sent: Option<BTreeMap<String, i64>>,
}
pub struct Reply {
    ticket: Arc<AtomicBool>,
    retry: bool,
    blocks: Option<Vec<Event>>,
}

// Keep just a short-lived fingerprint, including the scheduled instant and phase.
// A retry, clock tick or restart within the same minute must not repeat a toast.
fn due<'a>(events: &'a [Event], now: i64, sent: &mut BTreeMap<String, i64>) -> Vec<(bool, &'a str)> {
    sent.retain(|_, at| *at >= now - 86400 && *at <= now + 86400);
    events
        .iter()
        .filter_map(|e| {
            let elapsed = now - e.start;
            let early = match elapsed {
                -600..=-541 => true,
                0..=59 => false,
                _ => return None,
            };
            let id = util::sha256(format!("{}:{}:{}", e.start, early, e.title).as_bytes());
            if sent.contains_key(&id) {
                return None;
            }
            sent.insert(id, e.start);
            Some((early, e.title.as_str()))
        })
        .collect()
}
impl App {
    pub fn xy_alarm_reset(&mut self) {
        self.cancel(Tick::XyosAlarm);
        if let Some(t) = self.xy_alarms.pending.take() {
            t.store(true, Ordering::Release);
        }
        if self.st.cfg.home.xyos {
            self.xy_alarm_poll(true);
        } else {
            self.xy_alarms.sent = None;
            let _ = std::fs::remove_file(util::data_dir().join(FILE));
        }
    }
    pub fn xy_alarm_poll(&mut self, retry: bool) {
        if !self.st.cfg.home.xyos {
            return;
        }
        if self.xy_alarms.pending.is_some() {
            self.after(Tick::XyosAlarm, 1000);
            return;
        }
        let link = self.link.clone();
        let ticket = Arc::new(AtomicBool::new(false));
        self.xy_alarms.pending = Some(ticket.clone());
        util::thread("xyos-reminders", move || {
            let dir = util::data_dir();
            let blocks = send(&dir, json!({"v":1,"op":"read","local":true}), &ticket, false).filter(|v| v["ok"] == true).and_then(|v| {
                let data = Snapshot::parse(&v, Date::of(util::local_now()))?;
                if !data.offline {
                    offline::remember(&dir, &v["local"], &ticket);
                }
                Some(data.blocks)
            });
            if !ticket.load(Ordering::Acquire) {
                link.send(Msg::XyosAlarm(Reply { ticket, retry, blocks }));
            }
        });
    }
    pub fn xy_alarm_reply(&mut self, reply: Reply) {
        if !self.st.cfg.home.xyos || !self.xy_alarms.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, &reply.ticket)) {
            return;
        }
        self.xy_alarms.pending = None;
        let Some(blocks) = reply.blocks else {
            if reply.retry {
                self.after(Tick::XyosAlarm, 5000);
            }
            return;
        };
        if self.shared() {
            return;
        }
        let path = util::data_dir().join(FILE);
        let sent = self.xy_alarms.sent.get_or_insert_with(|| std::fs::read(&path).ok().filter(|v| v.len() <= 131072).and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default());
        let alerts = due(&blocks, util::local_now(), sent);
        if alerts.is_empty() {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec(sent) {
            let _ = smooth_core::store::write_atomic(&path, &bytes);
        }
        let body = alerts
            .iter()
            .map(|(early, name)| {
                let when = if *early { label("10 分钟后开始", "In 10 minutes") } else { label("现在开始", "Starting now") };
                format!("{when} · {name}")
            })
            .collect::<Vec<_>>()
            .join("  /  ");
        self.say_long(label("逍遥日程", "XYOS calendar"), &body, To::Event(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reminders_cross_midnight_coalesce_and_survive_restart() {
        let start = Date::new(2031, 1, 1).at(5);
        let event = |s: &str| Event { title: s.into(), place: String::new(), start, end: start + 900, all_day: false, link: None };
        let items = [event("Briefing"), event("Review")];
        let mut sent = BTreeMap::new();
        assert!(due(&items, start - 601, &mut sent).is_empty());
        assert_eq!(due(&items, start - 600, &mut sent), [(true, "Briefing"), (true, "Review")]);
        let encoded = serde_json::to_string(&sent).unwrap();
        assert!(!encoded.contains("Briefing"));
        sent = serde_json::from_str(&encoded).unwrap();
        assert!(due(&items, start - 580, &mut sent).is_empty());
        assert!(due(&items, start - 1, &mut sent).is_empty());
        assert_eq!(due(&items, start + 3, &mut sent), [(false, "Briefing"), (false, "Review")]);
        assert!(due(&items, start + 30, &mut sent).is_empty());
        assert!(due(&items, start + 60, &mut BTreeMap::new()).is_empty());
    }
}
