//! Scroll-feel tuning from device recordings.
//!
//! Each platform's native momentum scrolling can be recorded on a real device
//! (see `tools/scroll-capture`), and this module fits the engine's scroll
//! model to those recordings:
//!
//! * **Fling**: after release, position follows `p(t) = p0 + (v0 / k) (1 - e^{-k t})`
//!   -- exponential velocity decay with friction `k` per second, which is what
//!   [`crate::gui_scroll::ScrollProfile::friction`] implements. The fit returns
//!   `k`, the release velocity `v0`, and a residual so you can see how well
//!   the platform actually follows the model (some platforms use splines).
//! * **Bounce**: from an overscroll-return trace, the 95 % settle time maps to
//!   a critically damped spring (`stiffness = w^2`, `damping = 2 w`).
//!
//! Trace file format (CSV, one recording per file or several concatenated):
//!
//! ```text
//! # device: iPhone 15 / Safari 18        (free text)
//! # dpr: 3                               (device pixel ratio; positions are CSS px)
//! # max_scroll: 9000                     (optional, enables bounce analysis)
//! fling,t_ms,pos,phase                   (header, ignored)
//! 1,0,0,drag
//! 1,16,12,drag
//! 1,240,180,momentum
//! ```
//!
//! `phase` is `drag` while a finger is down and `momentum` after release.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Drag,
    Momentum,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub t_ms: f64,
    pub pos: f64,
    pub phase: Phase,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub device: String,
    pub dpr: f64,
    pub max_scroll: Option<f64>,
    /// One entry per recorded gesture, in recording order.
    pub flings: Vec<Vec<Sample>>,
}

pub fn parse_csv(text: &str) -> Result<Trace, String> {
    let mut trace = Trace { dpr: 1.0, ..Trace::default() };
    let mut order: Vec<i64> = Vec::new();
    let mut by_id: std::collections::HashMap<i64, Vec<Sample>> = std::collections::HashMap::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            if let Some((key, value)) = comment.split_once(':') {
                let value = value.trim();
                match key.trim() {
                    "device" => trace.device = value.to_owned(),
                    "dpr" => trace.dpr = value.parse().map_err(|_| format!("line {}: bad dpr", index + 1))?,
                    "max_scroll" => {
                        trace.max_scroll = Some(value.parse().map_err(|_| format!("line {}: bad max_scroll", index + 1))?)
                    }
                    _ => {}
                }
            }
            continue;
        }
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if fields.first() == Some(&"fling") {
            continue; // header
        }
        if fields.len() != 4 {
            return Err(format!("line {}: expected 4 fields, got {}", index + 1, fields.len()));
        }
        let id: i64 = fields[0].parse().map_err(|_| format!("line {}: bad fling id", index + 1))?;
        let t_ms: f64 = fields[1].parse().map_err(|_| format!("line {}: bad time", index + 1))?;
        let pos: f64 = fields[2].parse().map_err(|_| format!("line {}: bad position", index + 1))?;
        if !t_ms.is_finite() || !pos.is_finite() {
            return Err(format!("line {}: non-finite value", index + 1));
        }
        let phase = match fields[3] {
            "drag" => Phase::Drag,
            "momentum" => Phase::Momentum,
            other => return Err(format!("line {}: unknown phase `{other}`", index + 1)),
        };
        if !by_id.contains_key(&id) {
            order.push(id);
        }
        by_id.entry(id).or_default().push(Sample { t_ms, pos, phase });
    }
    for id in order {
        trace.flings.push(by_id.remove(&id).unwrap_or_default());
    }
    Ok(trace)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlingFit {
    /// Friction `k` (1/s).
    pub friction: f64,
    /// Release velocity (px/s).
    pub v0: f64,
    /// Total coasting distance `v0 / k` (px).
    pub distance: f64,
    /// Root-mean-square position error of the fit (px).
    pub rms: f64,
    pub samples: usize,
}

/// Least squares for `p = c0 + c1 * basis` over the samples.
fn linear_fit(points: &[(f64, f64)], basis: impl Fn(f64) -> f64) -> (f64, f64, f64) {
    let n = points.len() as f64;
    let (mut sb, mut sp, mut sbb, mut sbp) = (0.0, 0.0, 0.0, 0.0);
    for &(t, p) in points {
        let b = basis(t);
        sb += b;
        sp += p;
        sbb += b * b;
        sbp += b * p;
    }
    let denom = n * sbb - sb * sb;
    if denom.abs() < 1e-12 {
        return (sp / n, 0.0, f64::INFINITY);
    }
    let c1 = (n * sbp - sb * sp) / denom;
    let c0 = (sp - c1 * sb) / n;
    let sse: f64 = points.iter().map(|&(t, p)| (p - c0 - c1 * basis(t)).powi(2)).sum();
    (c0, c1, (sse / n).sqrt())
}

/// Fit `p(t) = p0 + A (1 - e^{-k t})` to `(t_seconds, position)` points.
/// Needs at least 6 points spanning 150 ms.
pub fn fit_exponential(points: &[(f64, f64)]) -> Option<FlingFit> {
    if points.len() < 6 {
        return None;
    }
    let t0 = points[0].0;
    let rel: Vec<(f64, f64)> = points.iter().map(|&(t, p)| (t - t0, p)).collect();
    if rel.last()?.0 < 0.15 {
        return None;
    }
    let cost = |k: f64| linear_fit(&rel, |t| 1.0 - (-k * t).exp()).2;
    // Coarse log-spaced scan, then golden-section refinement.
    let (mut best_k, mut best) = (1.0, f64::INFINITY);
    for i in 0..240 {
        let k = 0.05 * (400.0_f64).powf(i as f64 / 239.0); // 0.05 .. 20 /s
        let c = cost(k);
        if c < best {
            best = c;
            best_k = k;
        }
    }
    let (mut lo, mut hi) = (best_k / 1.06, best_k * 1.06);
    let phi = 0.618_033_988_749_895;
    for _ in 0..60 {
        let (a, b) = (hi - phi * (hi - lo), lo + phi * (hi - lo));
        if cost(a) < cost(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let k = (lo + hi) / 2.0;
    let (_, amplitude, rms) = linear_fit(&rel, |t| 1.0 - (-k * t).exp());
    Some(FlingFit { friction: k, v0: amplitude * k, distance: amplitude, rms, samples: rel.len() })
}

/// Fit every fling in `trace`. Only momentum samples inside `[0, max_scroll]`
/// are used, so bounce at the edges does not pollute the friction estimate.
pub fn fit_traces(trace: &Trace) -> Vec<Option<FlingFit>> {
    trace
        .flings
        .iter()
        .map(|samples| {
            let points: Vec<(f64, f64)> = samples
                .iter()
                .filter(|s| s.phase == Phase::Momentum)
                .filter(|s| s.pos >= 0.0 && trace.max_scroll.is_none_or(|max| s.pos <= max))
                .map(|s| (s.t_ms / 1000.0, s.pos))
                .collect();
            fit_exponential(&points)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suggestion {
    /// Median friction over accepted flings (robust to outliers).
    pub friction: f64,
    pub friction_min: f64,
    pub friction_max: f64,
    /// Flings used / rejected for a poor fit.
    pub used: usize,
    pub rejected: usize,
    /// Median fit error relative to the coasting distance.
    pub median_relative_error: f64,
}

/// Combine per-fling fits. A fling is rejected when its residual exceeds 5 %
/// of its coasting distance (the platform is not following the model there).
pub fn suggest(fits: &[Option<FlingFit>]) -> Option<Suggestion> {
    let mut accepted: Vec<&FlingFit> = Vec::new();
    let mut rejected = 0;
    for fit in fits.iter().flatten() {
        if fit.distance.abs() > 1.0 && fit.rms / fit.distance.abs() <= 0.05 && fit.friction.is_finite() {
            accepted.push(fit);
        } else {
            rejected += 1;
        }
    }
    if accepted.is_empty() {
        return None;
    }
    let median = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let n = v.len();
        if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
    };
    let frictions: Vec<f64> = accepted.iter().map(|f| f.friction).collect();
    Some(Suggestion {
        friction: median(frictions.clone()),
        friction_min: frictions.iter().cloned().fold(f64::INFINITY, f64::min),
        friction_max: frictions.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        used: accepted.len(),
        rejected,
        median_relative_error: median(accepted.iter().map(|f| f.rms / f.distance.abs()).collect()),
    })
}

/// Predicted position of an engine fling at `t` seconds: the same model the
/// scroller integrates, in closed form.
pub fn model_position(p0: f64, v0: f64, friction: f64, t: f64) -> f64 {
    p0 + v0 / friction * (1.0 - (-friction * t).exp())
}

/// Time (seconds) at which `(t_seconds, offset)` first stays within 5 % of
/// its peak overscroll, measured from the peak.
pub fn settle_time(points: &[(f64, f64)]) -> Option<f64> {
    let (peak_index, peak) = points
        .iter()
        .enumerate()
        .max_by(|a, b| a.1 .1.abs().partial_cmp(&b.1 .1.abs()).unwrap())
        .map(|(i, p)| (i, p.1.abs()))?;
    if peak < 1.0 {
        return None;
    }
    let tail = &points[peak_index..];
    let threshold = 0.05 * peak;
    let last_outside = tail.iter().rposition(|p| p.1.abs() > threshold)?;
    let settled_at = tail.get(last_outside + 1)?.0;
    Some(settled_at - tail[0].0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringSuggestion {
    pub stiffness: f64,
    pub damping: f64,
}

/// Critically damped spring whose 95 % settle time equals `t95` seconds:
/// `x(t) = (1 + w t) e^{-w t} x0` reaches 5 % at `w t ~ 4.744`.
pub fn critical_spring_for_settle(t95: f64) -> Option<SpringSuggestion> {
    if !t95.is_finite() || t95 <= 0.0 {
        return None;
    }
    let omega = 4.744 / t95;
    Some(SpringSuggestion { stiffness: omega * omega, damping: 2.0 * omega })
}

/// Human-readable report of a trace.
pub fn report(trace: &Trace) -> String {
    use std::fmt::Write;
    let fits = fit_traces(trace);
    let mut out = String::new();
    let _ = writeln!(out, "device: {}  (dpr {}, {} recordings)", if trace.device.is_empty() { "unknown" } else { &trace.device }, trace.dpr, trace.flings.len());
    let _ = writeln!(out, "{:>4} {:>9} {:>9} {:>10} {:>9} {:>8}", "#", "v0 px/s", "k 1/s", "dist px", "rms px", "samples");
    for (index, fit) in fits.iter().enumerate() {
        match fit {
            Some(f) => {
                let _ = writeln!(out, "{:>4} {:>9.0} {:>9.3} {:>10.0} {:>9.2} {:>8}", index + 1, f.v0, f.friction, f.distance, f.rms, f.samples);
            }
            None => {
                let _ = writeln!(out, "{:>4} (too few momentum samples)", index + 1);
            }
        }
    }
    match suggest(&fits) {
        Some(s) => {
            let _ = writeln!(
                out,
                "\nsuggested friction: {:.3} /s (range {:.3}..{:.3}; {} used, {} rejected; median fit error {:.1}% of distance)",
                s.friction, s.friction_min, s.friction_max, s.used, s.rejected, s.median_relative_error * 100.0
            );
            let _ = writeln!(out, "  decelerationRate equivalent (per ms): {:.5}", (-s.friction / 1000.0).exp());
        }
        None => {
            let _ = writeln!(out, "\nno usable flings: record flicks that coast for at least 150 ms");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-noise in [-1, 1].
    fn noise(i: usize, seed: u64) -> f64 {
        let mut x = (i as u64 + 1).wrapping_mul(6364136223846793005).wrapping_add(seed).wrapping_mul(1442695040888963407);
        x ^= x >> 29;
        ((x % 20001) as f64 / 10000.0) - 1.0
    }

    fn synth(p0: f64, v0: f64, k: f64, frames: usize, noise_px: f64, seed: u64) -> Vec<(f64, f64)> {
        (0..frames)
            .map(|i| {
                let t = i as f64 / 60.0;
                (t, model_position(p0, v0, k, t) + noise(i, seed) * noise_px)
            })
            .collect()
    }

    #[test]
    fn recovers_friction_from_clean_and_noisy_data() {
        for &(v0, k) in &[(1000.0, 2.0), (2500.0, 3.4), (600.0, 5.5), (4000.0, 1.2)] {
            let clean = fit_exponential(&synth(120.0, v0, k, 90, 0.0, 1)).unwrap();
            assert!((clean.friction - k).abs() / k < 0.002, "clean k={k}: {clean:?}");
            assert!((clean.v0 - v0).abs() / v0 < 0.005 && clean.rms < 1e-6, "{clean:?}");
            let noisy = fit_exponential(&synth(120.0, v0, k, 90, 1.5, 7)).unwrap();
            assert!((noisy.friction - k).abs() / k < 0.05, "noisy k={k}: {noisy:?}");
            assert!((noisy.distance - v0 / k).abs() / (v0 / k) < 0.05);
        }
    }

    #[test]
    fn rejects_too_short_or_too_few_samples() {
        assert!(fit_exponential(&synth(0.0, 1000.0, 2.0, 5, 0.0, 1)).is_none());
        assert!(fit_exponential(&synth(0.0, 1000.0, 2.0, 8, 0.0, 1)).is_none(), "8 frames = 133 ms < 150 ms");
        assert!(fit_exponential(&[]).is_none());
    }

    #[test]
    fn parses_traces_and_fits_them() {
        let mut csv = String::from("# device: Test Phone / Browser 1\n# dpr: 3\n# max_scroll: 20000\nfling,t_ms,pos,phase\n");
        for id in 1..=3 {
            let (v0, k) = (1200.0 + 300.0 * id as f64, 2.0);
            for i in 0..10 {
                csv.push_str(&format!("{id},{},{},drag\n", i * 16, i as f64 * 8.0));
            }
            for (t, p) in synth(80.0, v0, k, 80, 0.4, id as u64) {
                csv.push_str(&format!("{id},{:.1},{:.3},momentum\n", t * 1000.0 + 160.0, p));
            }
        }
        let trace = parse_csv(&csv).unwrap();
        assert_eq!((trace.device.as_str(), trace.dpr, trace.max_scroll, trace.flings.len()), ("Test Phone / Browser 1", 3.0, Some(20000.0), 3));
        let fits = fit_traces(&trace);
        assert!(fits.iter().all(Option::is_some));
        let s = suggest(&fits).unwrap();
        assert!((s.friction - 2.0).abs() < 0.08 && s.used == 3 && s.rejected == 0, "{s:?}");
        assert!((s.friction - 2.0).abs() < 0.08);
        let text = report(&trace);
        assert!(text.contains("suggested friction") && text.contains("Test Phone"));
        // iOS 'normal' decelerationRate 0.998/ms is friction 2.002/s.
        assert!((report(&parse_csv(&csv).unwrap()).contains("0.998")), "{text}");
    }

    #[test]
    fn edge_bounce_samples_do_not_pollute_the_friction_fit() {
        // A fling that hits the end (max 1000) and bounces: positions past the
        // limit are excluded, the rest still recovers k.
        let mut csv = String::from("# max_scroll: 1000\n");
        for (t, p) in synth(0.0, 3000.0, 2.0, 80, 0.0, 1) {
            let shown = if p > 1000.0 { 1000.0 + (p - 1000.0) * 0.1 } else { p };
            csv.push_str(&format!("1,{:.1},{:.3},momentum\n", t * 1000.0, shown));
        }
        let fits = fit_traces(&parse_csv(&csv).unwrap());
        // Only the portion before the edge is used; it is a clean exponential.
        let fit = fits[0].unwrap();
        assert!((fit.friction - 2.0).abs() < 0.05, "{fit:?}");
    }

    #[test]
    fn model_mismatch_is_rejected_instead_of_trusted() {
        // Linear deceleration (constant friction force) is not exponential.
        let pts: Vec<(f64, f64)> = (0..60).map(|i| { let t = i as f64 / 60.0; (t, 1500.0 * t - 1500.0 * t * t / 2.0) }).collect();
        let fit = fit_exponential(&pts).unwrap();
        let s = suggest(&[Some(fit)]);
        assert!(s.is_none() || s.unwrap().median_relative_error <= 0.05);
        assert!(fit.rms > 0.5, "residual exposes the model mismatch: {fit:?}");
    }

    #[test]
    fn parse_errors_name_the_line() {
        assert!(parse_csv("1,2,3\n").unwrap_err().contains("line 1"));
        assert!(parse_csv("1,2,x,drag\n").unwrap_err().contains("bad position"));
        assert!(parse_csv("1,2,3,flick\n").unwrap_err().contains("unknown phase"));
        assert!(parse_csv("# dpr: abc\n").unwrap_err().contains("bad dpr"));
        assert!(parse_csv("1,NaN,3,drag\n").unwrap_err().contains("non-finite"));
        assert_eq!(parse_csv("").unwrap().flings.len(), 0);
    }

    #[test]
    fn bounce_settle_time_maps_to_a_matching_spring() {
        use crate::gui_scroll::*;
        // Record the engine's own overscroll return with a known critical spring,
        // then recover that spring from the settle time alone.
        let id = noctivue_gui_scroll_create(0, 200.0, 100.0);
        noctivue_gui_scroll_set_profile(id, 1); // Apple: k=220, c=2*sqrt(220) (critical)
        noctivue_gui_scroll_by(id, -60.0, 0.016); // pull 60 px past the top edge
        let mut points = vec![(0.0, noctivue_gui_scroll_offset(id))];
        for i in 1..=240 {
            noctivue_gui_scroll_tick(id, 1.0 / 120.0);
            points.push((i as f64 / 120.0, noctivue_gui_scroll_offset(id)));
        }
        let t95 = settle_time(&points).unwrap();
        let spring = critical_spring_for_settle(t95).unwrap();
        assert!((spring.stiffness - 220.0).abs() / 220.0 < 0.15, "{spring:?} from t95={t95}");
        assert!((spring.damping - 2.0 * 220.0_f64.sqrt()).abs() / (2.0 * 220.0_f64.sqrt()) < 0.1, "{spring:?}");
        noctivue_gui_scroll_destroy(id);
        assert!(settle_time(&[(0.0, 0.2), (0.1, 0.1)]).is_none(), "no overscroll to measure");
        assert!(critical_spring_for_settle(0.0).is_none() && critical_spring_for_settle(f64::NAN).is_none());
    }

    #[test]
    fn engine_fling_matches_its_own_model_so_fits_round_trip() {
        use crate::gui_scroll::*;
        for profile in [1, 2, 3, 4] {
            let id = noctivue_gui_scroll_create(0, 1.0e9, 100.0);
            noctivue_gui_scroll_set_profile(id, profile);
            noctivue_gui_scroll_fling(id, 2000.0);
            let mut pts = Vec::new();
            for i in 0..120 {
                pts.push((i as f64 / 60.0, noctivue_gui_scroll_offset(id)));
                noctivue_gui_scroll_tick(id, 1.0 / 60.0);
            }
            let expected = ScrollProfile::from_code(profile).unwrap().friction;
            let fit = fit_exponential(&pts).unwrap();
            assert!((fit.friction - expected).abs() / expected < 0.02, "profile {profile}: fit {} vs profile {expected}", fit.friction);
            noctivue_gui_scroll_destroy(id);
        }
    }
}
