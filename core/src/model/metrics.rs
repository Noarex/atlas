//! The numbers: every metric kind (`counter`, `checklist`, `composite` …) and how it is read
//! from a note or the log.

use super::*;

/// Whole percent; 100 only when it is really all done.
fn whole(p: f64) -> f64 {
    let r = (p * 100.0).round();
    if p < 1.0 { r.min(99.0) } else { r }
}

pub fn fmt(v: Option<f64>) -> String {
    match v {
        None => "?".into(),
        Some(v) if v.fract() == 0.0 && v.abs() < 1e15 => format!("{}", v as i64),
        Some(v) => {
            let s = format!("{v:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

pub(super) fn pct(value: Option<f64>, target: Option<f64>, start: Option<f64>) -> Option<f64> {
    let (v, t) = (value?, target?);
    if t == 0.0 {
        return None;
    }
    let p = match start {
        Some(s0) if s0 != t => (s0 - v) / (s0 - t),
        _ => v / t,
    };
    Some(p.clamp(0.0, 1.0))
}

pub(super) type MetricOut = Result<Option<Value>, String>;

pub fn metric(ctx: &Ctx, spec: Option<&Value>) -> Value {
    let Some(spec) = spec.filter(|v| v.is_object()) else { return Value::Null };
    let kind = s(spec, "kind").unwrap_or("");
    // Read from one note and nothing else: kept until that note changes.
    let one_note = matches!(kind, "counter" | "range" | "table" | "countdown" | "activity" | "marks")
        || kind == "checklist" && s(spec, "glob").is_none();
    let out = if one_note {
        ctx.kept_for("metric", spec, "", || measure(ctx, spec, kind)).as_ref().clone()
    } else {
        measure(ctx, spec, kind)
    };
    match out {
        Ok(Some(mut v)) => {
            if spec.get("show_pct") == Some(&Value::Bool(false)) {
                v["pct"] = Value::Null;
            }
            // `[node.metric.context]`: a second metric shown as the small line under the value.
            if let Some(c) = spec.get("context").filter(|c| c.is_object()) {
                let lost = ctx.lost.get();
                let cm = metric(ctx, Some(c));
                ctx.lost.set(lost); // reported, but the number itself does not depend on it
                if let Some(t) = cm["text"].as_str().filter(|t| !t.is_empty()) {
                    let label = cm["label"].as_str().unwrap_or("");
                    v["context"] = json!(if label.is_empty() { t.to_string() } else { format!("{label} {t}") });
                }
            }
            v
        }
        Ok(None) => Value::Null,
        Err(e) => json!({ "error": e }),
    }
}

/// The number itself, without its `context` line.
fn measure(ctx: &Ctx, spec: &Value, kind: &str) -> MetricOut {
    match kind {
        "counter" => m_counter(ctx, spec),
        "checklist" => m_checklist(ctx, spec),
        "range" => m_range(ctx, spec),
        "table" => m_table(ctx, spec),
        "latest" => m_latest(ctx, spec),
        "countdown" => m_countdown(ctx, spec),
        "activity" => m_activity(ctx, spec),
        "marks" => m_marks(ctx, spec),
        "logged" => m_logged(ctx, spec),
        "composite" => m_composite(ctx, spec),
        _ => return Err(format!("unknown metric kind: {kind}")),
    }
    .map_err(|e| format!("{kind}: {e}"))
}

/// First hit with the largest key (ties keep the earliest, like Python's max).
pub(super) fn max_by<F: Fn(&Hit) -> Vec<f64>>(hits: &[Hit], key: F) -> &Hit {
    let mut best = &hits[0];
    let mut best_key = key(best);
    for h in &hits[1..] {
        let k = key(h);
        if k.partial_cmp(&best_key) == Some(std::cmp::Ordering::Greater) {
            best = h;
            best_key = k;
        }
    }
    best
}

pub(super) fn m_counter(ctx: &Ctx, spec: &Value) -> MetricOut {
    let (hits, rx) = matches(ctx, spec)?;
    if hits.is_empty() {
        return Ok(None);
    }
    let order: Vec<&str> = list(spec, "order").into_iter().filter_map(|v| v.as_str()).collect();
    let pick = s(spec, "pick").unwrap_or("last");
    if order.is_empty() && (pick == "count" || pick == "mean") {
        return Ok(Some(counter_summary(ctx, spec, &hits, pick)?));
    }
    let m = if !order.is_empty() {
        // Week numbers wrap at new year (W53 → W01): rank them by how many weeks ago they were.
        let cur = ctx.today.iso_week().week() as i64;
        let key = |k: &str, v: f64| if k == "week" { -((cur - v as i64).rem_euclid(53) as f64) } else { v };
        max_by(&hits, |h| order.iter().map(|k| key(k, h.num(k).unwrap_or(0.0))).collect())
    } else {
        match pick {
            "max" => max_by(&hits, |h| vec![h.num("value").unwrap_or(0.0)]),
            "first" => &hits[0],
            _ => hits.last().unwrap(),
        }
    };
    let value = m.num("value");
    let target = m.num("target").filter(|t| *t != 0.0).or(target_from(ctx, spec)?).or(n(spec, "target"));
    let unit = s(spec, "unit").unwrap_or("");
    let mut text = fmt(value);
    if let Some(t) = target.filter(|t| *t != 0.0) {
        text += &format!("/{}", fmt(Some(t)));
    }
    if !unit.is_empty() {
        text += &format!(" {unit}");
    }
    let mut out = json!({ "value": value, "target": target, "pct": pct(value, target, None),
                          "text": text.trim(), "label": s(spec, "label").unwrap_or("") });
    if !order.is_empty() && has_group(&rx, "week") {
        let mut series: Vec<(i64, f64)> = vec![];
        for h in &hits {
            if let (Some(w), Some(v)) = (h.num("week"), h.num("value")) {
                match series.iter_mut().find(|(k, _)| *k == w as i64) {
                    Some(e) => e.1 = e.1.max(v),
                    None => series.push((w as i64, v)),
                }
            }
        }
        let cur = ctx.today.iso_week().week() as i64;
        series.sort_by_key(|(w, _)| -(cur - w).rem_euclid(53));
        out["series"] = series.iter().map(|(w, v)| json!({ "x": format!("W{w}"), "y": v })).collect();
        out["context"] = json!(format!("week {}", m.num("week").unwrap_or(0.0) as i64));
    }
    Ok(Some(out))
}

/// `pick = "count"` (how many matches: topics started, sessions held) or `pick = "mean"`
/// (average of the `value` groups: review stage of all topics, say).
pub(super) fn counter_summary(ctx: &Ctx, spec: &Value, hits: &[Hit], pick: &str) -> Result<Value, String> {
    let vals: Vec<f64> = hits.iter().filter_map(|h| h.num("value")).collect();
    let value = if pick == "count" {
        Some(hits.len() as f64)
    } else {
        (!vals.is_empty()).then(|| (vals.iter().sum::<f64>() / vals.len() as f64 * 100.0).round() / 100.0)
    };
    let target = target_from(ctx, spec)?.or(n(spec, "target")).filter(|t| *t != 0.0);
    let unit = s(spec, "unit").unwrap_or("");
    let mut text = fmt(value.map(|v| (v * 10.0).round() / 10.0));
    if let Some(t) = target {
        text += &format!("/{}", fmt(Some(t)));
    }
    if !unit.is_empty() {
        text += &format!(" {unit}");
    }
    let context = if pick == "mean" { format!("average of {}", vals.len()) } else { String::new() };
    Ok(json!({ "value": value, "target": target, "pct": pct(value, target, None), "text": text.trim(),
               "label": s(spec, "label").unwrap_or(""), "context": context }))
}

/// `target_pattern`: the target is read from the same note (first `value` group), so a
/// total that the note keeps up to date ("chapters written: 10") moves with it.
pub(super) fn target_from(ctx: &Ctx, spec: &Value) -> Result<Option<f64>, String> {
    let Some(p) = s(spec, "target_pattern") else { return Ok(None) };
    let rx = ctx.re(&format!("(?m){p}"))?;
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    Ok(search(&rx, &body).and_then(|h| h.num("value")).filter(|t| *t != 0.0))
}

pub(super) fn m_checklist(ctx: &Ctx, spec: &Value) -> MetricOut {
    // `glob` counts the tasks of many notes at once; `file` (+ `section`) reads one.
    // Tasks that were given up count neither as done nor as open.
    let (done, total) = match s(spec, "glob") {
        Some(g) => ctx.glob(spec, g)?.iter().map(|rel| ctx.tasks(rel)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        None => {
            let Some(body) = ctx.body(spec) else { return Ok(None) };
            count_tasks(&body)
        }
    };
    if total == 0 {
        return Ok(None);
    }
    Ok(Some(json!({
        "value": done, "target": total, "pct": done as f64 / total as f64,
        "text": format!("{done}/{total} {}", s(spec, "unit").unwrap_or("done")).trim(),
        "label": s(spec, "label").unwrap_or(""),
    })))
}

pub(super) fn m_range(ctx: &Ctx, spec: &Value) -> MetricOut {
    let (hits, _) = matches(ctx, spec)?;
    if hits.is_empty() {
        return Ok(None);
    }
    let m = if s(spec, "pick").unwrap_or("last") == "last" { hits.last().unwrap() } else { &hits[0] };
    let value = m.num("value");
    let (start, target) = (n(spec, "start"), n(spec, "target"));
    let unit = s(spec, "unit").unwrap_or("");
    let when = ctx.locale.first(m.get("date").unwrap_or(""), ctx.today);
    let left = value.zip(target).map(|(v, t)| (v - t).abs());
    let series: Vec<Value> = hits.iter()
        .filter_map(|h| Some((ctx.locale.first(h.get("date")?, ctx.today)?, h.num("value")?)))
        .map(|(d, v)| json!({ "x": iso(d), "y": v }))
        .collect();
    let text = format!("{} {unit} → {} {unit}", fmt(value), fmt(target)).replace("  ", " ");
    let mut context = left.map(|l| format!("{} {unit} to go", fmt(Some(l)))).unwrap_or_default();
    if let Some(w) = when {
        context += &format!(" · measured {}", iso(w));
    }
    Ok(Some(json!({
        "value": value, "target": target, "start": start, "pct": pct(value, target, start),
        "text": text.trim(), "label": s(spec, "label").unwrap_or(""), "context": context,
        "series": if series.is_empty() { Value::Null } else { json!(series) },
    })))
}

pub(super) fn m_table(ctx: &Ctx, spec: &Value) -> MetricOut {
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    let Some(table) = ctx.table(spec, &body) else { return Ok(None) };
    let (col, dcol) = (u(spec, "value_col", 2), u(spec, "date_col", 0));
    // without a pattern: the first number in the cell
    let rx = ctx.re(s(spec, "pattern").unwrap_or(r"(?P<value>-?\d+(?:[.,]\d+)?)"))?;
    let mut series = vec![];
    if table.len() > 1 && table.iter().all(|r| r.len() <= col) {
        ctx.warn(format!("{}: the table has no column {col} (counted from 0)", place(spec)));
    }
    for row in table.iter().skip(1) {
        if row.len() <= col {
            continue;
        }
        let v = search(&rx, &row[col]).and_then(|h| h.num("value"));
        let Some(v) = v else { continue };
        let d = row.get(dcol).and_then(|c| ctx.cell_date(spec, c));
        series.push(json!({
            "x": d.map(iso).unwrap_or_default(),
            "y": v,
            "label": row.get(1).map(|c| md::plain(c)).unwrap_or_default(),
        }));
    }
    let Some(mut last) = series.last().and_then(|p| p["y"].as_f64()) else { return Ok(None) };
    let target = n(spec, "target");
    let unit = s(spec, "unit").unwrap_or("");
    let keep = u(spec, "keep", 30);
    // `aggregate = "mean"`: the average of the last `last` rows (one bad day doesn't decide),
    // and whether it is rising compared with the rows before them.
    let mut trend = String::new();
    let mut shown = last;
    if s(spec, "aggregate") == Some("mean") {
        let ys: Vec<f64> = series.iter().filter_map(|p| p["y"].as_f64()).collect();
        let k = u(spec, "last", 5).max(1);
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let cut = ys.len().saturating_sub(k);
        last = (mean(&ys[cut..]) * 10.0).round() / 10.0;
        shown = last.round();
        let prev = &ys[cut.saturating_sub(k)..cut];
        if !prev.is_empty() {
            let p = mean(prev);
            let arrow = if last > p + 2.0 { "↑" } else if last < p - 2.0 { "↓" } else { "→" };
            trend = format!("{arrow} {}{unit} vs {}{unit} before", fmt(Some(last.round())), fmt(Some(p.round())));
        }
    }
    let mut text = format!("{}{unit}", fmt(Some(shown)));
    if let Some(t) = target.filter(|t| *t != 0.0) {
        text += &format!(" (target {}{unit})", fmt(Some(t)));
    }
    let from = series.len().saturating_sub(keep);
    Ok(Some(json!({
        "value": last, "target": target, "pct": pct(Some(last), target, None), "text": text,
        "series": series[from..], "label": s(spec, "label").unwrap_or(""), "context": trend,
    })))
}

pub(super) fn m_latest(ctx: &Ctx, spec: &Value) -> MetricOut {
    let rx = ctx.re(s(spec, "pattern").ok_or("missing pattern")?)?;
    let strip = s(spec, "strip").map(|p| ctx.re(p)).transpose()?;
    let pattern = s(spec, "pattern").unwrap_or("");
    for day in ctx.days.iter().rev() {
        if let Some((at, h)) = day.log.find(pattern, &rx).last() {
            let mut value = h.get("value").map(String::from).unwrap_or(h.whole.clone());
            if let Some(st) = &strip {
                value = st.replace_all(&value, "").into_owned();
            }
            return Ok(Some(json!({
                "value": null, "pct": null,
                "text": value.trim_matches(|c| c == ' ' || c == '.' || c == '·'),
                "label": s(spec, "label").unwrap_or(""),
                "context": format!("{} {}", iso(day.date), day.log.lines[*at].time),
            })));
        }
    }
    Ok(None)
}

pub(super) fn iso(d: NaiveDate) -> String {
    d.to_string() // chrono writes a plain date like this; a format string takes ten times as long
}

/// On how many of the last `days` days something happened: a log entry matching `pattern`,
/// or (with `file`) a dated table row. It measures the habit, not a streak: a missed day
/// lowers it a little, it never resets to zero.
pub(super) fn m_activity(ctx: &Ctx, spec: &Value) -> MetricOut {
    let days = u(spec, "days", 14).clamp(1, MAX_DAYS) as i64;
    let from = ctx.today - Duration::days(days - 1);
    let rx = s(spec, "pattern").map(|p| ctx.re(p)).transpose()?;
    let mut seen: BTreeSet<NaiveDate> = BTreeSet::new();
    if s(spec, "file").is_some() {
        let Some(body) = ctx.body(spec) else { return Ok(None) };
        let Some(table) = ctx.table(spec, &body) else { return Ok(None) };
        let dcol = u(spec, "date_col", 0);
        for row in table.iter().skip(1) {
            if rx.as_ref().is_some_and(|r| !r.is_match(&row.join(" | ")).unwrap_or(false)) {
                continue;
            }
            if let Some(d) = row.get(dcol).and_then(|c| ctx.cell_date(spec, c)) {
                seen.insert(d);
            }
        }
    } else {
        let rx = rx.ok_or("missing pattern (or file)")?;
        let pattern = s(spec, "pattern").unwrap_or("");
        seen.extend(ctx.days.iter().filter(|d| !d.log.find(pattern, &rx).is_empty()).map(|d| d.date));
    }
    seen.retain(|d| *d <= ctx.today);
    let active: Vec<NaiveDate> = seen.iter().copied().filter(|d| *d >= from).collect();
    // A habit started a few days ago is measured over those days, not over the whole window.
    // Daily notes are only read `lookback_days` back: with a longer window the first entry
    // seen is not the start, so the days that were read are the window.
    let short = s(spec, "file").is_none() && lookback(ctx.cfg) < days;
    let since = seen.iter().next().copied().filter(|f| *f > from && !short);
    let whole = if short { lookback(ctx.cfg) + 1 } else { days };
    let span = since.map_or(whole, |f| (ctx.today - f).num_days() + 1);
    let target = n(spec, "target").filter(|t| *t > 0.0).unwrap_or(days as f64).min(span as f64);
    let count = active.len() as f64;
    let context = match seen.last() {
        Some(d) if *d == ctx.today => "today too".to_string(),
        Some(d) => format!("last {}", iso(*d)),
        None => "none yet".into(),
    } + &since.map(|f| format!(" · started {}", iso(f))).unwrap_or_default();
    let aim = if target < span as f64 { format!(" (aim {})", fmt(Some(target))) } else { String::new() };
    Ok(Some(json!({
        "value": count, "target": target, "pct": (count / target).min(1.0),
        "text": format!("{}/{span} days{aim}", fmt(Some(count))), "label": s(spec, "label").unwrap_or(""),
        "context": context, "series": active.iter().map(|d| json!({ "x": iso(*d), "y": 1 })).collect::<Vec<_>>(),
    })))
}

/// How well it went: ✓ against ✗ (or any `good` / `bad` patterns) in the lines matching
/// `pattern` (all lines without one).
pub(super) fn m_marks(ctx: &Ctx, spec: &Value) -> MetricOut {
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    let filt = s(spec, "pattern").map(|p| ctx.re(p)).transpose()?;
    let good = ctx.re(s(spec, "good").unwrap_or("✓|✅"))?;
    let bad = ctx.re(s(spec, "bad").unwrap_or("✗|❌"))?;
    let (mut g, mut b, mut lines) = (0usize, 0usize, 0usize);
    for line in body.lines() {
        if filt.as_ref().is_some_and(|f| !f.is_match(line).unwrap_or(false)) {
            continue;
        }
        lines += 1;
        g += good.find_iter(line).count();
        b += bad.find_iter(line).count();
    }
    if g + b == 0 {
        return Ok(None);
    }
    let ratio = g as f64 / (g + b) as f64;
    Ok(Some(json!({
        "value": (ratio * 100.0).round(), "target": 100, "pct": ratio,
        "text": format!("{g} right / {b} wrong"), "label": s(spec, "label").unwrap_or(""),
        "context": format!("{}% right over {lines} lines", whole(ratio)),
    })))
}

/// A number written in the daily log over time ("Kindle ✓ The Stranger p. 18 → 21"): the
/// latest value, a dated series, and with a `name` group one series per name plus the
/// total gained per day (`from` group: the value before, for "18 → 21").
pub(super) fn m_logged(ctx: &Ctx, spec: &Value) -> MetricOut {
    let pattern = s(spec, "pattern").ok_or("missing pattern")?;
    let rx = ctx.re(pattern)?;
    let named = has_group(&rx, "name");
    let found: Vec<_> = ctx.days.iter().map(|d| (d.date, d.log.find(pattern, &rx))).collect();
    let mut per: BTreeMap<String, BTreeMap<NaiveDate, (f64, Option<f64>)>> = BTreeMap::new();
    for (date, h) in found.iter().flat_map(|(date, hits)| hits.iter().map(move |(_, h)| (*date, h))) {
        let Some(v) = h.num("value") else { continue };
        let name = h.get("name").map(|x| x.trim().to_string()).unwrap_or_default();
        if named && name.is_empty() {
            continue; // "minimum (p. 16)" without the book: can't tell which series it belongs to
        }
        let slot = per.entry(name).or_default().entry(date).or_insert((v, h.num("from")));
        if v > slot.0 {
            slot.0 = v;
        }
        if let Some(f) = h.num("from") {
            slot.1 = Some(slot.1.map_or(f, |x: f64| x.min(f)));
        }
    }
    let Some((name, last)) = per.iter()
        .filter_map(|(k, m)| m.iter().next_back().map(|(d, v)| (k.clone(), (*d, v.0))))
        .max_by_key(|(_, (d, _))| *d) else { return Ok(None) };
    let mut series = vec![];
    let mut gained: BTreeMap<NaiveDate, f64> = BTreeMap::new();
    for (k, m) in &per {
        let mut prev: Option<f64> = None;
        for (d, (v, from)) in m {
            series.push(json!({ "x": iso(*d), "y": v, "label": k }));
            if let Some(base) = prev.or(*from) {
                *gained.entry(*d).or_default() += (v - base).max(0.0);
            }
            prev = Some(*v);
        }
    }
    series.sort_by(|a, b| a["x"].as_str().cmp(&b["x"].as_str()));
    let window = u(spec, "days", 14) as i64;
    let recent: f64 = gained.range(ctx.today - Duration::days(window - 1)..).map(|(_, g)| g).sum();
    let unit = s(spec, "unit").unwrap_or("");
    let text = format!("{name} {unit} {}", fmt(Some(last.1))).replace("  ", " ");
    Ok(Some(json!({
        "value": last.1, "pct": null, "text": text.trim(), "label": s(spec, "label").unwrap_or(""),
        "context": format!("+{} in {window} days · {}", fmt(Some(recent)), iso(last.0)),
        "series": series,
        "totals": gained.iter().map(|(d, g)| json!({ "x": iso(*d), "y": g })).collect::<Vec<_>>(),
        "names": per.keys().filter(|k| !k.is_empty()).collect::<Vec<_>>(),
    })))
}

/// Several measures of one goal weighted together: what is required and done (chapters,
/// topics), how well (scores), and how (practice days). A part with no data is left out
/// of the average instead of counting as 0.
pub(super) fn m_composite(ctx: &Ctx, spec: &Value) -> MetricOut {
    let mut parts = vec![];
    let (mut sum, mut wsum) = (0.0, 0.0);
    for p in list(spec, "part") {
        let mut m = metric(ctx, Some(p));
        let w = n(p, "weight").filter(|w| *w >= 0.0).unwrap_or(1.0);
        let name = s(p, "name").or(m["label"].as_str()).unwrap_or("").to_string();
        if let Some(v) = m["pct"].as_f64() {
            sum += w * v;
            wsum += w;
        }
        let mut part = json!({ "name": name, "weight": w });
        for k in ["pct", "text", "context", "series", "totals", "target", "error"] {
            part[k] = m.get_mut(k).map(Value::take).unwrap_or_default();
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err("no [[...part]] given".into());
    }
    // Measured parts must carry at least `min_coverage` (default half) of the weight, or
    // one lucky part would speak for the whole goal.
    let all: f64 = list(spec, "part").iter().map(|p| n(p, "weight").filter(|w| *w >= 0.0).unwrap_or(1.0)).sum();
    let enough = all > 0.0 && wsum / all >= n(spec, "min_coverage").unwrap_or(0.5) - 1e-9;
    let total = (wsum > 0.0 && enough).then_some(sum / wsum);
    let short = |p: &Value| match p["text"].as_str() {
        Some(t) => format!("{} {t}", p["name"].as_str().unwrap_or("")).trim().to_string(),
        None => format!("{} no data", p["name"].as_str().unwrap_or("")).trim().to_string(),
    };
    let head = parts.iter().find(|p| p["text"].is_string()).and_then(|p| p["text"].as_str()).unwrap_or("").to_string();
    let mut out = json!({
        "value": total.map(|t| (t * 1000.0).round() / 10.0), "target": 100, "pct": total,
        "text": if head.is_empty() { total.map(|t| format!("{}%", whole(t))).unwrap_or_default() } else { head },
        "label": s(spec, "label").unwrap_or(""),
        "context": parts.iter().skip(1).map(short).collect::<Vec<_>>().join(" · "),
    });
    out["parts"] = Value::Array(parts);
    Ok(Some(out))
}

/// Days until a date given in the config, or found in a note (`file` +
/// `pattern` with a `date` group).
pub(super) fn m_countdown(ctx: &Ctx, spec: &Value) -> MetricOut {
    let raw = if s(spec, "pattern").is_some() {
        let (hits, _) = matches(ctx, spec)?;
        hits.first().and_then(|h| h.get("date")).map(md::plain).unwrap_or_default()
    } else {
        match spec.get("date") {
            Some(Value::String(d)) => d.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        }
    };
    let Some(d) = ctx.locale.first(&raw, ctx.today) else { return Ok(None) };
    let days = (d - ctx.today).num_days();
    let text = match days {
        0 => "today".to_string(),
        d if d > 0 => format!("in {d} days"),
        d => format!("{} days ago", -d),
    };
    Ok(Some(json!({ "value": days, "pct": null, "label": s(spec, "label").unwrap_or(""),
                    "text": text, "context": iso(d) })))
}

