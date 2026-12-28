use super::providers::*;
use super::*;
use crate::util::{parse_iso, strftime};

fn pairs(w: &[Window]) -> Vec<(&str, i64)> { w.iter().map(|w| (w.label.as_str(), w.left.round() as i64)).collect() }

#[test]
fn claude_usage_text() {
    let now = parse_iso("2026-12-28T06:00:00Z").unwrap();
    let t = "You are currently using your subscription to power your Claude Code usage\n\n\
        Current session: 7% used · 21m of 5h · resets Dec 28 at 4:10pm (Asia/Calcutta)\n\
        Current week (Opus): 90% used\n\
        Current week (all models): 44% used · day 4 of 7 · resets Jan 1, 2027 at 12:30am (Asia/Calcutta)\n";
    let w = parse_claude(t, now);
    assert_eq!(pairs(&w), [("5h", 93), ("week", 56)]);
    assert_eq!(strftime(w[0].resets_at.unwrap(), "%Y-%m-%d %H:%M"), "2026-12-28 16:10");
    assert_eq!(strftime(w[1].resets_at.unwrap(), "%Y-%m-%d %H:%M"), "2027-01-01 00:30");
    let odd = parse_claude("Current session: 100% used · resets 4pm (X/Y)\n", now);
    assert_eq!(pairs(&odd), [("5h", 0)]);
    assert_eq!(strftime(odd[0].resets_at.unwrap(), "%H:%M"), "16:00");
    assert!(parse_claude("Not logged in", now).is_empty());
}

#[test]
fn codex_rate_limits() {
    let r = r#"{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":2,"windowDurationMins":300,"resetsAt":1798447080},"secondary":{"usedPercent":100,"windowDurationMins":10080,"resetsAt":1799033880}}}}"#;
    let w = parse_codex(r).unwrap();
    assert_eq!(pairs(&w), [("5h", 98), ("week", 0)]);
    assert_eq!(w[0].resets_at, Some(1798447080));
    assert!(parse_codex(r#"{"id":1,"error":{"message":"nope"}}"#).unwrap_err().contains("nope"));
    assert!(parse_codex("junk").is_err());
}

#[test]
fn antigravity_takes_the_group_with_most_left() {
    let j = r#"{"status":"SUCCESS","command":{"data":{"groups":[
      {"name":"A","buckets":[{"window":"weekly","remaining_fraction":0.5,"reset_time":"2027-01-04T06:02:33Z"},{"window":"5h","remaining_fraction":0}]},
      {"name":"B","buckets":[{"window":"weekly","remaining_fraction":0.9},{"window":"5h","remaining_fraction":0.4}]}]}}}"#;
    let (w, note) = parse_antigravity(j).unwrap();
    assert_eq!(pairs(&w), [("5h", 40), ("week", 90)]);
    assert_eq!(note.as_deref(), Some("B"));
    assert!(parse_antigravity(r#"{"status":"ERROR"}"#).is_err());
}

#[test]
fn grok_kimi_opencode() {
    let g = parse_grok(r#"{"status":"ok","usedPercent":25,"period":"weekly","resetsAt":"2027-01-04T00:00:00Z","partialFailure":null}"#).unwrap();
    assert_eq!(pairs(&g), [("week", 75)]);
    assert!(parse_grok(r#"{"status":"modelEndpoint"}"#).is_err());
    let k = parse_kimi(r#"{"usage":{"limit":"2000","used":"500","resetTime":"2027-01-09T15:23:13.7Z"},
      "limits":[{"window":{"duration":300,"timeUnit":"TIME_UNIT_MINUTE"},"detail":{"limit":"200","remaining":"50"}}]}"#).unwrap();
    assert_eq!(pairs(&k), [("5h", 25), ("week", 75)]);
    assert!(parse_kimi(r#"{"usages":{}}"#).is_err());
    let o = parse_opencode(r#"{"usage":{"rolling":{"status":"ok","percent":30,"resetsAt":"2027-11-21T15:00:00.000Z"},
      "weekly":{"status":"rate-limited","percent":99},"monthly":{"status":"ok","percent":50}}}"#).unwrap();
    assert_eq!(pairs(&o), [("5h", 70), ("week", 0), ("month", 50)]);
}

#[test]
fn sleep_rule() {
    let t = 1_800_000_000;
    let agent = |left: f64, resets: Option<i64>| Agent { id: "codex".into(), name: "Codex".into(), windows: vec![Window { label: "5h".into(), left, resets_at: resets }], ..Default::default() };
    let used = |_: &str| true;
    let why = exhausted(&[agent(0.0, Some(t + 60))], &[], &used, t).unwrap();
    assert!(why.starts_with("Codex is out of its 5h limit, back at "), "{why}");
    assert!(exhausted(&[agent(0.0, None)], &[], &used, t).is_some());
    assert!(exhausted(&[agent(1.0, None)], &[], &used, t).is_none(), "something left");
    assert!(exhausted(&[agent(0.0, Some(t - 1))], &[], &used, t).is_none(), "already reset");
    assert!(exhausted(&[agent(0.0, None)], &[], &|_| false, t).is_none(), "not used in this session");
    assert!(exhausted(&[Agent { error: Some("x".into()), ..agent(0.0, None) }], &[], &used, t).is_none(), "a failed reading never sleeps");
}

#[test]
fn custom_agent_reply() {
    let w = parse_custom(r#"{"windows":[{"label":"5h","left":140,"resetsAt":1800000000000},{"label":"week","left":0}]}"#).unwrap();
    assert_eq!(pairs(&w), [("5h", 100), ("week", 0)]);
    assert_eq!(w[0].resets_at, Some(1_800_000_000));
    assert!(parse_custom("oops").is_err() && parse_custom("{}").is_err());
}

#[test]
fn when_to_ask_again() {
    let t = 1_800_000_000;
    let a = |age: i64, left: f64| Agent { checked_at: t - age, windows: vec![Window { label: "5h".into(), left, resets_at: None }], ..Default::default() };
    let working = t - 10;
    assert!(!due(&a(100, 50.0), working, t) && due(&a(180, 50.0), working, t), "working: every 3 minutes");
    assert!(!due(&a(50, 10.0), working, t) && due(&a(60, 10.0), working, t), "working and nearly out: every minute");
    assert!(due(&a(400, 50.0), t - 350, t), "stopped since the last look: take the final figure");
    assert!(!due(&a(800, 50.0), t - 5000, t) && due(&a(900, 50.0), t - 5000, t), "idle: every 15 minutes");
    let reset = |at: i64| Agent { windows: vec![Window { resets_at: Some(at), ..Default::default() }], ..a(30, 0.0) };
    assert!(due(&reset(t - 5), 0, t), "its limit reset since the last look");
    assert!(!due(&reset(t - 60), 0, t), "that reset was already seen");
    let failed = |age| Agent { error: Some("x".into()), ..a(age, 0.0) };
    assert!(!due(&failed(100), working, t) && due(&failed(300), working, t), "a failure is retried after 5 minutes");
}

#[test]
fn sleep_rule_with_picked_agents() {
    let t = 1_800_000_000;
    let a = |id: &str, left: f64| Agent { id: id.into(), name: id.to_uppercase(), windows: vec![Window { label: "5h".into(), left, resets_at: None }], ..Default::default() };
    let pick = |p: &[&str]| p.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let nobody = |_: &str| false;
    let both = [a("claude", 0.0), a("codex", 50.0)];
    assert!(exhausted(&both, &pick(&["claude"]), &nobody, t).is_some(), "a picked agent needs no detected activity");
    assert!(exhausted(&both, &pick(&["codex"]), &|_| true, t).is_none(), "an unpicked agent running out doesn't count");
    assert!(exhausted(&both, &pick(&["claude", "codex"]), &nobody, t).is_none(), "one picked agent can still carry on");
    let why = exhausted(&[a("claude", 0.0), a("codex", 0.0)], &pick(&["claude", "codex"]), &nobody, t).unwrap();
    assert!(why.contains("CLAUDE is out") && why.contains("CODEX is out"), "{why}");
    assert!(exhausted(&both, &pick(&["claude", "gone"]), &nobody, t).is_none(), "a picked agent we can't read never sleeps the Mac");
}

#[test]
fn live_feeds() {
    let line = r#"{"timestamp":"2026-12-28T06:36:13.748Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":82.0,"window_minutes":300,"resets_at":1798447080},"secondary":{"used_percent":13.0,"window_minutes":10080,"resets_at":1799033880}}}}"#;
    let at = parse_iso("2026-12-28T06:36:13Z").unwrap();
    let w = parse_codex_log(&format!("junk\n{line}\n{{\"cut"), at + 100).unwrap();
    assert_eq!(pairs(&w), [("5h", 18), ("week", 87)]);
    assert!(parse_codex_log(line, at + 181).is_none(), "too old to stand in for asking");
    assert!(parse_codex_log(&line.replace("\"limit_id\":\"codex\"", "\"limit_id\":\"other\""), at).is_none(), "another model's own limit");

    let s = parse_statusline(r#"{"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":1800000000},"seven_day":{"used_percentage":41.2,"resets_at":1800500000}}}"#);
    assert_eq!(pairs(&s), [("5h", 77), ("week", 59)]);
    assert!(parse_statusline("{}").is_empty() && parse_statusline("x").is_empty());
    let older = |left, reset| vec![Window { label: "5h".into(), left, resets_at: Some(reset) }];
    assert_eq!(merge(&older(20.0, 100), older(60.0, 100))[0].left, 20.0, "an idle session's old figure can't give usage back");
    assert_eq!(merge(&older(20.0, 100), older(95.0, 200))[0].left, 95.0, "a new window starts over");
    assert_eq!(merge(&older(95.0, 200), older(20.0, 100))[0].left, 95.0, "a past window is ignored");
}
