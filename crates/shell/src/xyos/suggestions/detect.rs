//! Conservative Chinese notification hints. Never pass through bodies, links or commands.
use smooth_core::date::Date;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hint {
    pub kind: &'static str,
    pub subject: String,
    pub when: Option<i64>,
    pub tentative: bool,
}

fn any(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.contains(w))
}

fn number(s: &str) -> Option<(i32, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    Some((s[..n].parse().ok()?, &s[n..]))
}
fn calendar(s: &str, received: Date) -> Option<Date> {
    let (a, tail) = number(s)?;
    if tail.starts_with('年') && !(2000..=9999).contains(&a) {
        return None;
    }
    let (year, m, tail, explicit) = if a >= 2000 {
        let (month, tail) = number(tail.strip_prefix(['年', '-', '/'])?)?;
        (a, month, tail, true)
    } else {
        (received.y, a, tail, false)
    };
    let chinese = tail.starts_with('月');
    let (day, end) = number(tail.strip_prefix(['月', '-', '/'])?)?;
    if chinese && !end.starts_with(['日', '号']) || !chinese && !explicit || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let mut d = Date::new(year, m as u8, day as u8);
    if !explicit && d < received {
        if received.m == 12 && d.m <= 2 {
            d.y += 1;
        } else {
            return None;
        }
    }
    (d.d <= d.month_len() && d.y <= 9999).then_some(d)
}

fn clock(s: &str, before: &str) -> Option<i64> {
    let (mut h, tail) = number(s)?;
    let m = if let Some(t) = tail.strip_prefix(':') {
        let (m, rest) = number(t)?;
        if t.len() - rest.len() != 2 {
            return None;
        }
        m
    } else {
        let t = tail.strip_prefix(['点', '时'])?;
        if t.starts_with('半') {
            30
        } else {
            number(t).map_or(0, |n| n.0)
        }
    };
    let pm = ["下午", "晚上", "傍晚", "中午"].iter().any(|w| before.ends_with(w));
    let am = ["上午", "早上", "凌晨"].iter().any(|w| before.ends_with(w));
    if pm && (1..12).contains(&h) {
        h += 12;
    }
    if (am && h > 12) || (h < 7 && !pm && !am && !s.starts_with('0')) {
        return None;
    }
    (h < 24 && m < 60).then_some(i64::from(h * 60 + m))
}

// A graduation year, time of arrival, bare hour or RSVP deadline is not the appointment.
fn appointment(text: &str, received: Date) -> Option<i64> {
    if any(
        text,
        &[
            "大后天",
            "待定",
            "另行",
            "拟定",
            "暂定",
            "之前",
            "截止",
            "截至",
            "反馈",
            "最晚",
            "改期",
            "延期",
            "变更",
            "调整",
            "可选",
            "任选",
            "回复",
            "确认参加",
            "提交",
            "北京时间以外",
            "UTC",
            "GMT",
            "美东",
            "当地时间",
        ],
    ) {
        return None;
    }
    let s = text.replace('：', ":");
    let mut days = Vec::new();
    let mut times = Vec::new();
    for (key, n) in [("今天", 0), ("今日", 0), ("明天", 1), ("明日", 1), ("后天", 2)] {
        if s.contains(key) {
            days.push(received.add(n));
        }
    }
    for (pos, c) in s.char_indices() {
        if !c.is_ascii_digit() || pos > 0 && s.as_bytes()[pos - 1].is_ascii_digit() {
            continue;
        }
        let (before, tail) = s.split_at(pos);
        // Do not parse the month twice in 2027年1月5日, or rescue an invalid explicit year.
        let part_of_year = before.strip_suffix('年').is_some_and(|y| y.as_bytes().iter().rev().take_while(|c| c.is_ascii_digit()).count() == 4);
        if !part_of_year {
            if let Some(day) = calendar(tail, received) {
                days.push(day);
            }
        }
        if let Some(v) = clock(tail, before.trim_end()) {
            times.push(v);
        }
    }
    days.dedup();
    if days.len() != 1 || times.len() != 1 {
        return None;
    }
    Some(days[0].at(times[0]))
}

// Extract only a short organization name. Do not copy the sender address or the rest of a message.
fn organization(prefix: &str) -> &str {
    let end = ["交易所", "交易中心", "有限公司", "集团", "银行", "研究院", "研究所", "大学", "学院", "中心", "公司", "实验室", "事务所"]
        .into_iter()
        .filter_map(|word| prefix.rfind(word).map(|p| p + word.len()))
        .max();
    let Some(end) = end else { return "" };
    let name = prefix[..end].rsplit(|c: char| !('\u{4e00}'..='\u{9fff}').contains(&c)).next().unwrap_or("");
    let name = name.trim_start_matches("来自").trim_start_matches("关于");
    if !(3..=26).contains(&name.chars().count()) || any(name, &["您好", "同学", "收到", "尊敬", "点击", "请", "密码", "回复", "支付", "下载", "打开", "访问"]) {
        ""
    } else {
        name
    }
}

pub(super) fn detect(title: &str, body: &str, received: Date, now: i64) -> Option<Hint> {
    if title.len() + body.len() > 8192 {
        return None;
    }
    let text = format!("{title}\n{body}");
    if !any(&text, &["笔试", "面试", "测评", "复审", "答辩", "面谈", "会议", "开会", "预约", "报名", "材料"]) {
        return None;
    }
    if any(
        &text,
        &[
            "验证码",
            "动态码",
            "校验码",
            "密码",
            "口令",
            "银行卡",
            "身份证",
            "登录码",
            "取消",
            "未获邀",
            "不再安排",
            "面试经验",
            "笔试经验",
            "面试攻略",
            "笔试攻略",
            "面试培训",
            "真题",
            "面试辅导",
            "无需参加",
            "未通过",
            "未入围",
            "面试结果",
            "笔试结果",
            "笔试成绩",
            "面试技巧",
            "面试题",
            "笔试题",
            "课程推荐",
            "求职攻略",
            "模拟面试",
            "备考",
            "训练营",
            "广告",
            "代考",
            "已结束",
            "免笔试",
            "已过期",
            "很遗憾",
            "已完成",
            "转账",
            "收款码",
            "用药",
            "病历",
            "体检报告",
        ],
    ) || smooth_core::codes::find(&text).is_some()
    {
        return None;
    }
    let (word, kind) = [
        ("线下笔试", "线下笔试"),
        ("线上笔试", "线上笔试"),
        ("线下面试", "线下面试"),
        ("线上面试", "线上面试"),
        ("笔试", "笔试"),
        ("面试", "面试"),
        ("在线测评", "在线测评"),
        ("资格复审", "资格复审"),
        ("答辩通知", "答辩"),
        ("面谈邀请", "面谈"),
        ("会议邀请", "会议"),
        ("会议通知", "会议"),
        ("邀请您参加会议", "会议"),
        ("开会通知", "会议"),
        ("预约成功", "预约"),
        ("预约提醒", "预约"),
        ("报名截止", "报名"),
        ("材料提交", "提交材料"),
        ("提交材料", "提交材料"),
    ]
    .into_iter()
    .find(|(w, _)| text.contains(w))?;
    let (prefix, suffix) = text.split_once(word)?;
    if any(kind, &["笔试", "面试"])
        && !any(&text, &["邀请", "通知", "线下", "线上", "安排", "参加", "应聘", "时间", "地点", "招聘", "入围", "提醒", "签到", "确认", "考试", "预告", "进入", "复试", "初试"])
    {
        return None;
    }
    let tentative = suffix.starts_with('预') || any(&text, &["预通知", "预告", "预安排", "初步安排", "待定", "另行", "拟定", "暂定"]);
    let when = if tentative || matches!(kind, "提交材料" | "报名") { None } else { appointment(&text, received) };
    if when.is_some_and(|at| at <= now) {
        return None;
    }
    let subject = format!("{}{kind}", organization(prefix));
    Some(Hint { kind, subject, when, tentative })
}

impl Hint {
    pub fn todo(&self) -> String {
        if matches!(self.kind, "报名" | "提交材料") {
            return format!("核对{}截止时间及要求", self.subject);
        }
        if self.when.is_some() {
            format!("准备{}", self.subject)
        } else {
            format!("核对{}时间、地点及确认要求", self.subject)
        }
    }
    pub fn stamp(&self) -> String {
        self.when.map(|at| format!("{} {:02}:{:02}", Date::of(at).key(), at / 3600 % 24, at / 60 % 60)).unwrap_or_default()
    }
    pub fn summary(&self) -> String {
        if self.when.is_some() {
            format!("{} {}", self.stamp(), self.subject)
        } else {
            self.todo()
        }
    }
}
