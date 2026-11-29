//! The benchmark's results: per transition and per rest, as a short text table and as JSON.

use std::fmt::Write as _;

use crate::motion::probe::{self, FrameCost, Phase};

/// The phases a frame's time is split into in the report: the renderer's, grouped where
/// a table has no room for every one, and what no phase accounts for.
pub fn grouped(cost: &FrameCost) -> [(&'static str, f32); 10] {
    [
        ("update", cost.phase(Phase::Update)),
        (
            "view+layout",
            cost.phase(Phase::View) + cost.phase(Phase::Diff) + cost.phase(Phase::Layout),
        ),
        ("events", cost.phase(Phase::Events)),
        ("draw", cost.phase(Phase::Draw)),
        ("prepare", cost.prepare_ms()),
        ("encode", cost.phase(Phase::Encode)),
        ("submit", cost.phase(Phase::Submit)),
        (
            "acquire+present",
            cost.phase(Phase::Acquire) + cost.phase(Phase::Present),
        ),
        ("gpu", cost.phase(Phase::Gpu)),
        ("other", cost.other_ms()),
    ]
}

/// The frames of one step in one round.
pub struct Sample {
    pub name: &'static str,
    pub round: u32,
    /// A rest step (an untouched screen) rather than a transition.
    pub rest: bool,
    /// How long the step was watched, in seconds.
    pub secs: f32,
    /// When the step began, in seconds since the system started (Linux `/proc/uptime`), so
    /// it can be lined up with what was sampled outside the program; `None` elsewhere.
    pub uptime_s: Option<f64>,
    pub costs: Vec<FrameCost>,
}

/// Seconds since the system started, `secs` ago; `None` where the system does not say.
pub fn uptime_before(secs: f32) -> Option<f64> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    let now: f64 = text.split_whitespace().next()?.parse().ok()?;
    Some(now - f64::from(secs))
}

/// What the run was measured on.
pub struct Header {
    pub commit: &'static str,
    pub version: &'static str,
    pub optimised: bool,
    pub surface: String,
    pub viewport: String,
    pub backend: String,
    pub adapter: String,
    pub graphics: String,
    pub language: String,
    pub repeat: u32,
    pub rest_secs: u32,
    pub gpu_sync: bool,
    pub budget_ms: f32,
}

/// One transition over every round.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub name: &'static str,
    pub rounds: usize,
    /// Median over rounds: milliseconds from the tap to the first frame presented.
    pub response_ms: Option<f32>,
    /// Median over rounds: milliseconds from the tap to the first frame that moves.
    pub first_move_ms: Option<f32>,
    /// Moving frames over all rounds.
    pub frames: usize,
    /// Over all rounds, between one moving frame and the next.
    pub median_ms: Option<f32>,
    pub worst_ms: Option<f32>,
    /// Worst gap in the first round alone: what a first opening after start costs.
    pub first_round_worst_ms: Option<f32>,
    /// Share of gaps over one and a half times the median (as the old table).
    pub late_share: Option<f32>,
    /// Share of gaps over the frame budget (one and a half refreshes).
    pub over_budget_share: Option<f32>,
    /// Means over the frames that count (the moving ones, or all when none moved).
    pub passes: f32,
    pub draws: f32,
    pub uploads: f32,
    /// Mean passes per frame by kind, most first.
    pub pass_kinds: Vec<(&'static str, f32)>,
    pub mean: [(&'static str, f32); 10],
    /// The three slowest frames that count, with their round.
    pub worst: Vec<(u32, FrameCost)>,
}

/// One rest step over every round.
#[derive(Debug, Clone, PartialEq)]
pub struct Rest {
    pub name: &'static str,
    pub secs: f32,
    pub redraws_per_sec: f32,
    pub passes_per_redraw: f32,
    pub draws_per_redraw: f32,
    pub uploads_per_redraw: f32,
    /// Mean passes per redraw by kind, most first.
    pub pass_kinds: Vec<(&'static str, f32)>,
    pub median_gap_ms: Option<f32>,
    pub worst_gap_ms: Option<f32>,
    /// Share of the time the main thread spent in the measured phases.
    pub busy_share: f32,
    /// Mean milliseconds per redraw in each group (without "other").
    pub mean: [(&'static str, f32); 10],
    pub worst: Vec<(u32, FrameCost)>,
}

pub struct Summary {
    pub transitions: Vec<Transition>,
    pub rests: Vec<Rest>,
}

fn median(mut values: Vec<f32>) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f32::total_cmp);
    Some(values[values.len() / 2])
}

/// Mean of each group over `costs`.
fn mean_groups(costs: &[&FrameCost]) -> [(&'static str, f32); 10] {
    let mut sums = grouped(&FrameCost {
        at_ms: 0.0,
        gap_ms: 0.0,
        phases_ms: [0.0; 16],
        passes: 0,
        draws: 0,
        uploads: 0,
        moving: false,
        messages: Vec::new(),
        pass_kinds: Vec::new(),
    })
    .map(|(name, _)| (name, 0.0));
    for cost in costs {
        for (sum, (_, value)) in sums.iter_mut().zip(grouped(cost)) {
            sum.1 += value;
        }
    }
    let count = costs.len().max(1) as f32;
    sums.map(|(name, sum)| (name, sum / count))
}

/// Mean passes per frame of each kind over `costs`, most first.
fn mean_kinds(costs: &[&FrameCost]) -> Vec<(&'static str, f32)> {
    let mut sums: Vec<(&'static str, f32)> = Vec::new();
    for cost in costs {
        for (kind, count) in &cost.pass_kinds {
            match sums.iter_mut().find(|(name, _)| name == kind) {
                Some((_, sum)) => *sum += *count as f32,
                None => sums.push((kind, *count as f32)),
            }
        }
    }
    let count = costs.len().max(1) as f32;
    let mut means: Vec<(&'static str, f32)> = sums
        .into_iter()
        .map(|(kind, sum)| (kind, sum / count))
        .collect();
    means.sort_by(|a, b| b.1.total_cmp(&a.1));
    means
}

fn worst_three(mut frames: Vec<(u32, &FrameCost)>) -> Vec<(u32, FrameCost)> {
    frames.sort_by(|a, b| b.1.gap_ms.total_cmp(&a.1.gap_ms));
    frames
        .into_iter()
        .take(3)
        .map(|(round, cost)| (round, cost.clone()))
        .collect()
}

/// Gaps between consecutive moving frames of one sample.
fn moving_gaps(costs: &[FrameCost]) -> Vec<f32> {
    let at: Vec<f32> = costs
        .iter()
        .filter(|cost| cost.moving)
        .map(|cost| cost.at_ms)
        .collect();
    at.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// Folds the samples of every round together, in the order the steps first ran.
pub fn summarise(samples: &[Sample]) -> Summary {
    let mut names: Vec<(&'static str, bool)> = Vec::new();
    for sample in samples {
        if !names.contains(&(sample.name, sample.rest)) {
            names.push((sample.name, sample.rest));
        }
    }
    let mut transitions = Vec::new();
    let mut rests = Vec::new();
    for (name, rest) in names {
        let mine: Vec<&Sample> = samples
            .iter()
            .filter(|sample| sample.name == name && sample.rest == rest)
            .collect();
        if rest {
            rests.push(summarise_rest(name, &mine));
        } else {
            transitions.push(summarise_transition(name, &mine));
        }
    }
    Summary { transitions, rests }
}

fn summarise_transition(name: &'static str, samples: &[&Sample]) -> Transition {
    let response = samples
        .iter()
        .filter_map(|sample| sample.costs.first().map(|cost| cost.at_ms))
        .collect();
    let first_move = samples
        .iter()
        .filter_map(|sample| probe::pacing(&sample.costs).map(|p| p.first_frame_ms))
        .collect();
    let gaps: Vec<f32> = samples
        .iter()
        .flat_map(|sample| moving_gaps(&sample.costs))
        .collect();
    let first_round_worst = samples
        .iter()
        .filter(|sample| sample.round == 0)
        .flat_map(|sample| moving_gaps(&sample.costs))
        .reduce(f32::max);
    let any_moving = samples
        .iter()
        .any(|sample| sample.costs.iter().any(|cost| cost.moving));
    let counted: Vec<(u32, &FrameCost)> = samples
        .iter()
        .flat_map(|sample| {
            sample
                .costs
                .iter()
                // A step that moves nothing is judged by the frame that answers the tap;
                // the frames after it are the screen idling.
                .enumerate()
                .filter(move |(index, cost)| cost.moving || (!any_moving && *index == 0))
                .map(|(_, cost)| cost)
                .map(move |cost| (sample.round, cost))
        })
        .collect();
    let costs: Vec<&FrameCost> = counted.iter().map(|(_, cost)| *cost).collect();
    let count = costs.len().max(1) as f32;
    let median_gap = median(gaps.clone());
    let share = |test: &dyn Fn(f32) -> bool| {
        (!gaps.is_empty())
            .then(|| gaps.iter().filter(|gap| test(**gap)).count() as f32 / gaps.len() as f32)
    };
    Transition {
        name,
        rounds: samples.len(),
        response_ms: median(response),
        first_move_ms: median(first_move),
        frames: samples
            .iter()
            .map(|sample| sample.costs.iter().filter(|cost| cost.moving).count())
            .sum(),
        median_ms: median_gap,
        worst_ms: gaps.iter().copied().reduce(f32::max),
        first_round_worst_ms: first_round_worst,
        late_share: median_gap.and_then(|median| share(&|gap| gap > median * 1.5)),
        over_budget_share: share(&|gap| gap > probe::BUDGET_MS),
        passes: costs.iter().map(|cost| cost.passes as f32).sum::<f32>() / count,
        draws: costs.iter().map(|cost| cost.draws as f32).sum::<f32>() / count,
        uploads: costs.iter().map(|cost| cost.uploads as f32).sum::<f32>() / count,
        pass_kinds: mean_kinds(&costs),
        mean: mean_groups(&costs),
        worst: worst_three(counted),
    }
}

fn summarise_rest(name: &'static str, samples: &[&Sample]) -> Rest {
    let secs: f32 = samples.iter().map(|sample| sample.secs).sum();
    let counted: Vec<(u32, &FrameCost)> = samples
        .iter()
        .flat_map(|sample| sample.costs.iter().map(move |cost| (sample.round, cost)))
        .collect();
    let costs: Vec<&FrameCost> = counted.iter().map(|(_, cost)| *cost).collect();
    // The first frame of a rest is timed from when watching began, not from a frame.
    let gaps: Vec<f32> = samples
        .iter()
        .flat_map(|sample| sample.costs.iter().skip(1).map(|cost| cost.gap_ms))
        .collect();
    let redraws = costs.len() as f32;
    let per = redraws.max(1.0);
    let busy: f32 = costs
        .iter()
        .map(|cost| cost.phases_ms.iter().sum::<f32>())
        .sum();
    Rest {
        name,
        secs,
        redraws_per_sec: if secs > 0.0 { redraws / secs } else { 0.0 },
        passes_per_redraw: costs.iter().map(|cost| cost.passes as f32).sum::<f32>() / per,
        draws_per_redraw: costs.iter().map(|cost| cost.draws as f32).sum::<f32>() / per,
        uploads_per_redraw: costs.iter().map(|cost| cost.uploads as f32).sum::<f32>() / per,
        pass_kinds: mean_kinds(&costs),
        median_gap_ms: median(gaps.clone()),
        worst_gap_ms: gaps.into_iter().reduce(f32::max),
        busy_share: if secs > 0.0 {
            busy / (secs * 1000.0)
        } else {
            0.0
        },
        mean: mean_groups(&costs),
        worst: worst_three(counted),
    }
}

fn opt(value: Option<f32>, width: usize) -> String {
    match value {
        Some(value) => format!("{value:>width$.1}"),
        None => format!("{:>width$}", "-"),
    }
}

fn percent(value: Option<f32>) -> String {
    match value {
        Some(value) => format!("{:>5.1}%", value * 100.0),
        None => format!("{:>6}", "-"),
    }
}

/// The three biggest groups of a mean, as "draw 4.1, prepare 3.0, other 2.2".
fn top(mean: &[(&'static str, f32)], skip_other: bool) -> String {
    let mut sorted: Vec<&(&str, f32)> = mean
        .iter()
        .filter(|(name, _)| !(skip_other && *name == "other"))
        .collect();
    sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
    sorted
        .iter()
        .take(3)
        .map(|(name, ms)| format!("{name} {ms:.1}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn frame_line(round: u32, cost: &FrameCost) -> String {
    let mut groups: Vec<(&str, f32)> = grouped(cost)
        .into_iter()
        .filter(|(_, ms)| *ms >= 0.05)
        .collect();
    groups.sort_by(|a, b| b.1.total_cmp(&a.1));
    let groups = groups
        .iter()
        .map(|(name, ms)| format!("{name} {ms:.1}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut messages: Vec<&str> = cost.messages.iter().map(String::as_str).collect();
    let more = messages.len().saturating_sub(4);
    messages.truncate(4);
    let mut messages = messages.join("; ");
    if more > 0 {
        let _ = write!(messages, "; +{more} more");
    }
    format!(
        "    {:>6.1} ms at {:>6.0} ms (round {}{}), {} passes, {} draws: {groups}{}",
        cost.gap_ms,
        cost.at_ms,
        round + 1,
        if cost.moving { "" } else { ", still" },
        cost.passes,
        cost.draws,
        if messages.is_empty() {
            String::new()
        } else {
            format!("\n        messages: {messages}")
        }
    )
}

/// The short text table.
pub fn table(header: &Header, summary: &Summary) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "homeview --bench  commit {}  version {}{}",
        header.commit,
        header.version,
        if header.optimised {
            ""
        } else {
            "  (debug build)"
        }
    );
    let _ = writeln!(
        out,
        "surface {}  window {}  backend {}  adapter {}",
        header.surface, header.viewport, header.backend, header.adapter
    );
    let _ = writeln!(
        out,
        "graphics {}  language {}  rounds {}  rest {} s  frame budget {:.1} ms{}",
        header.graphics,
        header.language,
        header.repeat,
        header.rest_secs,
        header.budget_ms,
        if header.gpu_sync {
            "  GPU-SYNC (each frame waits for the chip)"
        } else {
            ""
        }
    );
    let _ = writeln!(
        out,
        "\nTimes in ms. \"tap\": tap to first frame presented; \"move\": tap to first moving frame.\n\
         Gaps are between moving frames over all rounds; \"late\" is over 1.5x the median,\n\
         \">budget\" over {:.1} ms. passes/draws: mean per frame. \"where\": mean ms per frame.\n",
        header.budget_ms
    );
    let _ = writeln!(
        out,
        "{:<30} {:>6} {:>6} {:>6} {:>6} {:>6} {:>7} {:>6} {:>7} {:>6} {:>6}  where",
        "transition",
        "tap",
        "move",
        "frames",
        "median",
        "worst",
        "1st wst",
        "late",
        ">budget",
        "passes",
        "draws"
    );
    let mut all_late = Vec::new();
    for t in &summary.transitions {
        let _ = writeln!(
            out,
            "{:<30} {} {} {:>6} {} {} {} {} {} {:>6.1} {:>6.0}  {}",
            t.name,
            opt(t.response_ms, 6),
            opt(t.first_move_ms, 6),
            t.frames,
            opt(t.median_ms, 6),
            opt(t.worst_ms, 6),
            opt(t.first_round_worst_ms, 7),
            percent(t.late_share),
            format!("{:>7}", percent(t.over_budget_share)),
            t.passes,
            t.draws,
            top(&t.mean, false)
        );
        all_late.extend(t.late_share);
    }
    if !all_late.is_empty() {
        let _ = writeln!(
            out,
            "\nlate frames over all transitions: {:.1}%",
            all_late.iter().sum::<f32>() / all_late.len() as f32 * 100.0
        );
    }
    if !summary.rests.is_empty() {
        let _ = writeln!(
            out,
            "\n{:<30} {:>6} {:>9} {:>7} {:>6} {:>6} {:>6} {:>6}  where (per redraw)",
            "rest", "secs", "redraws/s", "passes", "draws", "median", "worst", "busy"
        );
        for r in &summary.rests {
            let _ = writeln!(
                out,
                "{:<30} {:>6.1} {:>9.1} {:>7.1} {:>6.0} {} {} {:>5.1}%  {}",
                r.name,
                r.secs,
                r.redraws_per_sec,
                r.passes_per_redraw,
                r.draws_per_redraw,
                opt(r.median_gap_ms, 6),
                opt(r.worst_gap_ms, 6),
                r.busy_share * 100.0,
                top(&r.mean, true)
            );
        }
    }
    let _ = writeln!(
        out,
        "\nPasses per frame by kind (uploads: buffer writes and copies):"
    );
    for (name, kinds, uploads) in summary
        .rests
        .iter()
        .map(|r| (r.name, &r.pass_kinds, r.uploads_per_redraw))
        .chain(
            summary
                .transitions
                .iter()
                .map(|t| (t.name, &t.pass_kinds, t.uploads)),
        )
    {
        let kinds: Vec<String> = kinds
            .iter()
            .map(|(kind, mean)| format!("{kind} {mean:.1}"))
            .collect();
        let _ = writeln!(
            out,
            "  {name:<30} uploads {uploads:>5.1}  {}",
            kinds.join(", ")
        );
    }
    let _ = writeln!(out, "\nThe three slowest frames of each step:");
    for (name, worst) in summary
        .transitions
        .iter()
        .map(|t| (t.name, &t.worst))
        .chain(summary.rests.iter().map(|r| (r.name, &r.worst)))
    {
        let _ = writeln!(out, "  {name}");
        for (round, cost) in worst {
            let _ = writeln!(out, "{}", frame_line(*round, cost));
        }
    }
    out
}

fn json_str(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_num(value: f32) -> String {
    if value.is_finite() {
        format!("{:.3}", value)
    } else {
        "null".into()
    }
}

fn json_opt(value: Option<f32>) -> String {
    value.map_or_else(|| "null".into(), json_num)
}

fn json_groups(groups: &[(&'static str, f32)]) -> String {
    let fields: Vec<String> = groups
        .iter()
        .map(|(name, ms)| format!("{}:{}", json_str(name), json_num(*ms)))
        .collect();
    format!("{{{}}}", fields.join(","))
}

fn json_kinds<T: std::fmt::Display>(kinds: &[(&'static str, T)]) -> String {
    let fields: Vec<String> = kinds
        .iter()
        .map(|(kind, value)| format!("{}:{}", json_str(kind), value))
        .collect();
    format!("{{{}}}", fields.join(","))
}

fn json_frame(round: Option<u32>, cost: &FrameCost) -> String {
    let phases: Vec<String> = Phase::ALL
        .iter()
        .map(|phase| {
            format!(
                "{}:{}",
                json_str(phase.name()),
                json_num(cost.phase(*phase))
            )
        })
        .collect();
    let messages: Vec<String> = cost.messages.iter().map(|m| json_str(m)).collect();
    format!(
        "{{{}\"at_ms\":{},\"gap_ms\":{},\"moving\":{},\"passes\":{},\"draws\":{},\"uploads\":{},\"pass_kinds\":{},\"other_ms\":{},\"phases_ms\":{{{}}},\"messages\":[{}]}}",
        round.map_or(String::new(), |round| format!("\"round\":{},", round + 1)),
        json_num(cost.at_ms),
        json_num(cost.gap_ms),
        cost.moving,
        cost.passes,
        cost.draws,
        cost.uploads,
        json_kinds(&cost.pass_kinds),
        json_num(cost.other_ms()),
        phases.join(","),
        messages.join(",")
    )
}

/// Everything, for tools: the header, the summaries and every frame of every sample.
pub fn json(header: &Header, summary: &Summary, samples: &[Sample]) -> String {
    let mut out = String::from("{\n");
    let _ = writeln!(
        out,
        "\"header\":{{\"commit\":{},\"version\":{},\"optimised\":{},\"surface\":{},\"window\":{},\"backend\":{},\"adapter\":{},\"graphics\":{},\"language\":{},\"rounds\":{},\"rest_secs\":{},\"gpu_sync\":{},\"budget_ms\":{}}},",
        json_str(header.commit),
        json_str(header.version),
        header.optimised,
        json_str(&header.surface),
        json_str(&header.viewport),
        json_str(&header.backend),
        json_str(&header.adapter),
        json_str(&header.graphics),
        json_str(&header.language),
        header.repeat,
        header.rest_secs,
        header.gpu_sync,
        json_num(header.budget_ms)
    );
    let transitions: Vec<String> = summary
        .transitions
        .iter()
        .map(|t| {
            let worst: Vec<String> = t
                .worst
                .iter()
                .map(|(round, cost)| json_frame(Some(*round), cost))
                .collect();
            format!(
                "{{\"name\":{},\"rounds\":{},\"tap_ms\":{},\"first_move_ms\":{},\"frames\":{},\"median_ms\":{},\"worst_ms\":{},\"first_round_worst_ms\":{},\"late_share\":{},\"over_budget_share\":{},\"passes\":{},\"draws\":{},\"uploads\":{},\"pass_kinds\":{},\"mean_ms\":{},\"worst_frames\":[{}]}}",
                json_str(t.name),
                t.rounds,
                json_opt(t.response_ms),
                json_opt(t.first_move_ms),
                t.frames,
                json_opt(t.median_ms),
                json_opt(t.worst_ms),
                json_opt(t.first_round_worst_ms),
                json_opt(t.late_share),
                json_opt(t.over_budget_share),
                json_num(t.passes),
                json_num(t.draws),
                json_num(t.uploads),
                json_kinds(&t.pass_kinds.iter().map(|(k, v)| (*k, json_num(*v))).collect::<Vec<_>>()),
                json_groups(&t.mean),
                worst.join(",")
            )
        })
        .collect();
    let _ = writeln!(out, "\"transitions\":[\n{}\n],", transitions.join(",\n"));
    let rests: Vec<String> = summary
        .rests
        .iter()
        .map(|r| {
            let worst: Vec<String> = r
                .worst
                .iter()
                .map(|(round, cost)| json_frame(Some(*round), cost))
                .collect();
            format!(
                "{{\"name\":{},\"secs\":{},\"redraws_per_sec\":{},\"passes_per_redraw\":{},\"draws_per_redraw\":{},\"uploads_per_redraw\":{},\"pass_kinds\":{},\"median_gap_ms\":{},\"worst_gap_ms\":{},\"busy_share\":{},\"mean_ms\":{},\"worst_frames\":[{}]}}",
                json_str(r.name),
                json_num(r.secs),
                json_num(r.redraws_per_sec),
                json_num(r.passes_per_redraw),
                json_num(r.draws_per_redraw),
                json_num(r.uploads_per_redraw),
                json_kinds(&r.pass_kinds.iter().map(|(k, v)| (*k, json_num(*v))).collect::<Vec<_>>()),
                json_opt(r.median_gap_ms),
                json_opt(r.worst_gap_ms),
                json_num(r.busy_share),
                json_groups(&r.mean),
                worst.join(",")
            )
        })
        .collect();
    let _ = writeln!(out, "\"rests\":[\n{}\n],", rests.join(",\n"));
    let samples: Vec<String> = samples
        .iter()
        .map(|sample| {
            let frames: Vec<String> = sample
                .costs
                .iter()
                .map(|cost| json_frame(None, cost))
                .collect();
            format!(
                "{{\"name\":{},\"round\":{},\"rest\":{},\"secs\":{},\"uptime_s\":{},\"frames\":[{}]}}",
                json_str(sample.name),
                sample.round + 1,
                sample.rest,
                json_num(sample.secs),
                sample
                    .uptime_s
                    .map_or_else(|| "null".to_string(), |at| format!("{at:.3}")),
                frames.join(",")
            )
        })
        .collect();
    let _ = writeln!(out, "\"samples\":[\n{}\n]", samples.join(",\n"));
    out.push_str("}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(at_ms: f32, gap_ms: f32, moving: bool, draw_ms: f32) -> FrameCost {
        let mut phases_ms = [0.0; 16];
        phases_ms[Phase::Draw as usize] = draw_ms;
        FrameCost {
            at_ms,
            gap_ms,
            phases_ms,
            passes: 3,
            draws: 40,
            uploads: 2,
            moving,
            messages: vec!["Tick".into()],
            pass_kinds: vec![("iced first", 2), ("glow small", 1)],
        }
    }

    fn header() -> Header {
        Header {
            commit: "abc1234",
            version: "0.1.0",
            optimised: true,
            surface: "1920x1200 Bgra8UnormSrgb AutoVsync".into(),
            viewport: "1920x1200".into(),
            backend: "Vulkan".into(),
            adapter: "V3D 4.2".into(),
            graphics: "Balanced".into(),
            language: "en".into(),
            repeat: 2,
            rest_secs: 10,
            gpu_sync: false,
            budget_ms: probe::BUDGET_MS,
        }
    }

    fn samples() -> Vec<Sample> {
        let open = |round: u32, slow: f32| Sample {
            name: "open_spotify",
            round,
            rest: false,
            secs: 1.4,
            uptime_s: None,
            costs: vec![
                cost(8.0, 8.0, true, 2.0),
                cost(25.0, 17.0, true, 2.0),
                cost(42.0 + slow, 17.0 + slow, true, 9.0),
                cost(59.0 + slow, 17.0, true, 2.0),
            ],
        };
        vec![
            open(0, 33.0),
            open(1, 0.0),
            Sample {
                name: "settings_to_wifi",
                round: 0,
                rest: false,
                secs: 1.4,
                uptime_s: None,
                costs: vec![cost(30.0, 30.0, false, 12.0)],
            },
            Sample {
                name: "rest_home",
                round: 0,
                rest: true,
                secs: 2.0,
                uptime_s: Some(3061.5),
                costs: (0..30)
                    .map(|i| cost(i as f32 * 66.0, 66.0, false, 1.0))
                    .collect(),
            },
        ]
    }

    #[test]
    fn a_transition_is_summed_up_over_every_round() {
        let summary = summarise(&samples());
        let open = &summary.transitions[0];
        assert_eq!(open.rounds, 2);
        assert_eq!(open.frames, 8);
        assert_eq!(open.median_ms, Some(17.0));
        assert_eq!(open.worst_ms, Some(50.0));
        assert_eq!(open.first_round_worst_ms, Some(50.0));
        assert_eq!(open.over_budget_share, Some(1.0 / 6.0));
        assert_eq!(open.worst[0].1.gap_ms, 50.0);
        assert_eq!(open.worst[0].0, 0);
        assert_eq!(open.response_ms, Some(8.0));
    }

    #[test]
    fn a_page_that_does_not_move_is_judged_by_its_first_frame() {
        let summary = summarise(&samples());
        let wifi = &summary.transitions[1];
        assert_eq!(wifi.frames, 0);
        assert_eq!(wifi.median_ms, None);
        assert_eq!(wifi.response_ms, Some(30.0));
        assert_eq!(wifi.worst.len(), 1);
        assert!(
            (wifi.mean[3].1 - 12.0).abs() < 0.001,
            "draw is the fourth group"
        );
    }

    #[test]
    fn a_rest_counts_redraws_per_second_and_passes_per_redraw() {
        let summary = summarise(&samples());
        let rest = &summary.rests[0];
        assert!((rest.redraws_per_sec - 15.0).abs() < 0.001);
        assert!((rest.passes_per_redraw - 3.0).abs() < 0.001);
        assert_eq!(rest.median_gap_ms, Some(66.0));
        assert!((rest.busy_share - 30.0 / 2000.0).abs() < 0.0001);
    }

    #[test]
    fn the_table_and_the_json_name_every_step_and_the_machine() {
        let samples = samples();
        let summary = summarise(&samples);
        let table = table(&header(), &summary);
        for text in [
            "abc1234",
            "V3D 4.2",
            "Balanced",
            "open_spotify",
            "settings_to_wifi",
            "rest_home",
            "messages: Tick",
            "iced first 2.0, glow small 1.0",
        ] {
            assert!(table.contains(text), "{text} missing from\n{table}");
        }
        let json = json(&header(), &summary, &samples);
        for text in [
            "\"commit\":\"abc1234\"",
            "\"name\":\"rest_home\"",
            "\"draw\":12.000",
            "\"messages\":[\"Tick\"]",
            "\"pass_kinds\":{\"iced first\":2,\"glow small\":1}",
        ] {
            assert!(json.contains(text), "{text} missing from\n{json}");
        }
        assert_eq!(json.matches('{').count(), json.matches('}').count());
        assert_eq!(json.matches('[').count(), json.matches(']').count());
    }

    #[test]
    fn text_in_the_json_is_escaped() {
        assert_eq!(json_str("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
        assert_eq!(json_num(f32::NAN), "null");
    }
}
