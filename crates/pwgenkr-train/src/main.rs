use clap::Parser;
use indicatif::{ProgressBar, ProgressStyle};
use pwgenkr_core::{
    ALLOWED_ONSETS, ALLOWED_VOWELS, PackedModel, RuntimeModel, Token, decompose_hangul,
    is_allowed_transition,
};
use rand::SeedableRng;
use rand::rngs::StdRng;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Parser)]
struct Args {
    /// Path to raw UTF-8 Korean corpus text file
    #[arg(short, long)]
    corpus: PathBuf,

    /// Output path for serialized binary model
    #[arg(short, long, default_value = "assets/ko_markov.bin")]
    output: PathBuf,

    /// Minimum corpus transition frequency
    #[arg(long, default_value_t = 50)]
    min_count: u32,

    /// Max outgoing onset transitions per state
    #[arg(long, default_value_t = 14)]
    max_onsets: usize,

    /// Max outgoing coda transitions per (L, V) state
    #[arg(long, default_value_t = 7)]
    max_codas: usize,

    /// Max outgoing vowel transitions per state
    #[arg(long, default_value_t = 13)]
    max_vowels: usize,

    /// Minimum branching factor per state (must be >= 2)
    #[arg(long, default_value_t = 2)]
    min_branch: usize,

    /// Temperature tau > 0 for weight flattening (pass "inf" for uniform support)
    #[arg(short = 't', long, default_value_t = 2.0)]
    temperature: f64,

    /// Maximum single-edge probability cap in (0, 1] (floored to 1/k per state)
    #[arg(long, default_value_t = 0.5)]
    max_prob: f64,

    /// Number of Monte Carlo samples for post-training diagnostics (0 skips sampling)
    #[arg(long, default_value_t = 10_000)]
    diag_samples: usize,

    /// Target min-entropy budget in bits for Monte Carlo diagnostics
    #[arg(long, default_value_t = 70.0)]
    diag_bits: f64,

    /// Deterministic PRNG seed for Monte Carlo diagnostics
    #[arg(long, default_value_t = 0x5eed_cafe)]
    diag_seed: u64,
}

#[derive(Debug)]
struct MonteCarloStats {
    samples: usize,
    target_bits: f64,
    mean_syllables: f64,
    p50_syllables: usize,
    p95_syllables: usize,
    max_syllables: usize,
    mean_realized_bits: f64,
    mean_bits_per_syllable: f64,
    coda_rate_all: f64,
    coda_rate_non_final: f64,
    step_surprisal_min: Option<f64>,
    step_surprisal_mean: Option<f64>,
    visit_shannon_mean: Option<f64>,
}

#[derive(Debug)]
struct DiagnosticsReport {
    start_shannon: f64,
    start_min_entropy: f64,
    state_shannon_min: f64,
    state_shannon_mean: f64,
    state_min_entropy_min: f64,
    state_min_entropy_mean: f64,
    mc: Option<MonteCarloStats>,
}

impl fmt::Display for DiagnosticsReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "\n=== Model Diagnostics ===")?;
        writeln!(
            f,
            "Start distribution : H1 = {:.3} bits, H_inf = {:.3} bits",
            self.start_shannon, self.start_min_entropy
        )?;
        writeln!(
            f,
            "State H1  (exact)  : min = {:.3} bits, mean = {:.3} bits",
            self.state_shannon_min, self.state_shannon_mean
        )?;
        writeln!(
            f,
            "State H_inf (exact): min = {:.3} bits, mean = {:.3} bits",
            self.state_min_entropy_min, self.state_min_entropy_mean
        )?;

        if let Some(mc) = &self.mc {
            writeln!(
                f,
                "Monte Carlo ({} samples @ {:.1} bits):",
                mc.samples, mc.target_bits
            )?;
            writeln!(
                f,
                "  Syllables        : mean = {:.2}, p50 = {}, p95 = {}, max = {}",
                mc.mean_syllables, mc.p50_syllables, mc.p95_syllables, mc.max_syllables
            )?;
            writeln!(
                f,
                "  Realized entropy : mean = {:.2} bits ({:.2} bits/syllable)",
                mc.mean_realized_bits, mc.mean_bits_per_syllable
            )?;
            writeln!(
                f,
                "  Empirical coda   : {:.2}% overall ({:.2}% non-final syllables)",
                mc.coda_rate_all * 100.0,
                mc.coda_rate_non_final * 100.0
            )?;
            if let (Some(min_s), Some(mean_s), Some(visit_h1)) = (
                mc.step_surprisal_min,
                mc.step_surprisal_mean,
                mc.visit_shannon_mean,
            ) {
                writeln!(
                    f,
                    "  Per-step (MC)    : min surprisal = {:.3} bits, mean surprisal = {:.3} bits (visit-weighted H1 = {:.3} bits)",
                    min_s, mean_s, visit_h1
                )?;
            }
        }
        Ok(())
    }
}

fn distribution_entropies(weights: &[u16]) -> (u32, f64, f64) {
    let total: u32 = weights.iter().map(|&w| u32::from(w)).sum();
    let max_w: u32 = weights.iter().copied().map(u32::from).max().unwrap_or(0);
    let total_f = f64::from(total);
    let shannon: f64 = weights
        .iter()
        .map(|&w| {
            let p = f64::from(w) / total_f;
            -p * p.log2()
        })
        .sum();
    let min_ent = (total_f / f64::from(max_w)).log2();
    (total, shannon, min_ent)
}

fn percentile_nearest_rank(sorted: &[usize], pct: usize) -> usize {
    debug_assert!(!sorted.is_empty() && (1..=100).contains(&pct));
    let rank = sorted.len().saturating_mul(pct).div_ceil(100);
    sorted[rank.saturating_sub(1)]
}

fn run_diagnostics(
    packed: &PackedModel,
    model: &RuntimeModel,
    target_bits: f64,
    samples: usize,
    seed: u64,
) -> DiagnosticsReport {
    let (_, start_shannon, start_min_entropy) = distribution_entropies(&packed.start_weights);

    let mut offsets = Vec::with_capacity(packed.lens.len() + 1);
    let mut row_totals = Vec::with_capacity(packed.lens.len());
    let mut row_shannon = Vec::with_capacity(packed.lens.len());
    let mut acc = 0usize;
    offsets.push(0);

    let mut state_shannon_min = f64::INFINITY;
    let mut state_shannon_sum = 0.0_f64;
    let mut state_min_entropy_min = f64::INFINITY;
    let mut state_min_entropy_sum = 0.0_f64;

    for &len in &packed.lens {
        let start = acc;
        acc += usize::from(len);
        offsets.push(acc);

        let (total, h1, hinf) = distribution_entropies(&packed.weights[start..acc]);
        row_totals.push(total);
        row_shannon.push(h1);
        state_shannon_min = state_shannon_min.min(h1);
        state_shannon_sum += h1;
        state_min_entropy_min = state_min_entropy_min.min(hinf);
        state_min_entropy_sum += hinf;
    }

    let state_count = packed.lens.len() as f64;
    let state_shannon_mean = state_shannon_sum / state_count;
    let state_min_entropy_mean = state_min_entropy_sum / state_count;

    let mc = if samples == 0 {
        None
    } else {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut syl_counts = Vec::with_capacity(samples);
        let mut total_syllables = 0usize;
        let mut total_non_final_syllables = 0usize;
        let mut total_codas = 0usize;
        let mut total_bits = 0.0_f64;

        let mut mc_steps = 0usize;
        let mut mc_step_surprisal_min = f64::INFINITY;
        let mut mc_step_surprisal_sum = 0.0_f64;
        let mut mc_visit_shannon_sum = 0.0_f64;
        let mut stream = Vec::new();

        for _ in 0..samples {
            let pw = model.generate_with_rng(target_bits, &mut rng);
            total_bits += pw.entropy_bits;
            stream.clear();

            let mut syl_count = 0usize;
            for c in pw.hangul.chars() {
                let (l, v, t) = decompose_hangul(c).expect("generated valid Hangul");
                syl_count += 1;
                stream.push(Token::L(l));
                stream.push(Token::V(v));
                if t != 0 {
                    total_codas += 1;
                    stream.push(Token::T(t));
                }
            }

            syl_counts.push(syl_count);
            total_syllables += syl_count;
            total_non_final_syllables += syl_count.saturating_sub(1);

            for w in stream.windows(3) {
                let key = [w[0].to_u8(), w[1].to_u8()];
                let row = packed.keys.binary_search(&key).expect("validated key");
                let vals = &packed.values[offsets[row]..offsets[row + 1]];
                let wts = &packed.weights[offsets[row]..offsets[row + 1]];
                let pos = vals.binary_search(&w[2].to_u8()).expect("validated edge");

                let surprisal = (f64::from(row_totals[row]) / f64::from(wts[pos])).log2();
                mc_step_surprisal_min = mc_step_surprisal_min.min(surprisal);
                mc_step_surprisal_sum += surprisal;
                mc_visit_shannon_sum += row_shannon[row];
                mc_steps += 1;
            }
        }

        syl_counts.sort_unstable();
        let samples_f = samples as f64;
        let total_syl_f = total_syllables as f64;

        Some(MonteCarloStats {
            samples,
            target_bits,
            mean_syllables: total_syl_f / samples_f,
            p50_syllables: percentile_nearest_rank(&syl_counts, 50),
            p95_syllables: percentile_nearest_rank(&syl_counts, 95),
            max_syllables: *syl_counts.last().unwrap(),
            mean_realized_bits: total_bits / samples_f,
            mean_bits_per_syllable: total_bits / total_syl_f,
            coda_rate_all: total_codas as f64 / total_syl_f,
            coda_rate_non_final: if total_non_final_syllables > 0 {
                total_codas as f64 / total_non_final_syllables as f64
            } else {
                0.0
            },
            step_surprisal_min: (mc_steps > 0).then_some(mc_step_surprisal_min),
            step_surprisal_mean: (mc_steps > 0).then_some(mc_step_surprisal_sum / mc_steps as f64),
            visit_shannon_mean: (mc_steps > 0).then_some(mc_visit_shannon_sum / mc_steps as f64),
        })
    };

    DiagnosticsReport {
        start_shannon,
        start_min_entropy,
        state_shannon_min,
        state_shannon_mean,
        state_min_entropy_min,
        state_min_entropy_mean,
        mc,
    }
}

/// Converts raw corpus counts into nonzero u16 weights under temperature `tau`
/// and iterative water-filling probability cap `max_prob`.
fn quantize_weights(counts: &[u32], temperature: f64, max_prob: f64) -> Vec<u16> {
    assert!(!counts.is_empty());
    assert!(temperature > 0.0 && !temperature.is_nan());
    assert!(max_prob > 0.0 && max_prob <= 1.0);

    if temperature.is_infinite() {
        return vec![1u16; counts.len()];
    }

    let inv_t = 1.0 / temperature;
    let max_log = counts
        .iter()
        .map(|&c| f64::from(c.max(1)).ln())
        .fold(f64::NEG_INFINITY, f64::max);

    let mut probs: Vec<f64> = counts
        .iter()
        .map(|&c| ((f64::from(c.max(1)).ln() - max_log) * inv_t).exp())
        .collect();
    let sum: f64 = probs.iter().sum();
    for p in &mut probs {
        *p /= sum;
    }

    let cap = max_prob.max(1.0 / probs.len() as f64);
    if cap < 1.0 {
        const EPS: f64 = 1e-12;
        let mut clamped = vec![false; probs.len()];
        loop {
            let mut newly_clamped = false;
            let mut clamped_count = 0usize;
            let mut free_sum = 0.0_f64;

            for (p, is_clamped) in probs.iter_mut().zip(clamped.iter_mut()) {
                if *is_clamped {
                    clamped_count += 1;
                } else if *p > cap + EPS {
                    *p = cap;
                    *is_clamped = true;
                    clamped_count += 1;
                    newly_clamped = true;
                } else {
                    free_sum += *p;
                }
            }

            if !newly_clamped {
                break;
            }

            let remaining = 1.0 - (clamped_count as f64) * cap;
            if remaining <= EPS || free_sum <= 0.0 {
                let uniform = 1.0 / probs.len() as f64;
                probs.fill(uniform);
                break;
            }

            let scale = remaining / free_sum;
            for (p, &is_clamped) in probs.iter_mut().zip(clamped.iter()) {
                if !is_clamped {
                    *p *= scale;
                }
            }
        }
    }

    let max_p = probs.iter().copied().fold(0.0_f64, f64::max);
    let scale = f64::from(u16::MAX) / max_p;
    probs
        .into_iter()
        .map(|p| (p * scale).round().clamp(1.0, f64::from(u16::MAX)) as u16)
        .collect()
}

fn train_packed(path: &Path, args: &Args) -> std::io::Result<PackedModel> {
    let file = File::open(path)?;
    let total_bytes = file.metadata()?.len();

    let pb = ProgressBar::new(total_bytes);
    pb.set_style(
        ProgressStyle::with_template(
            "{spinner:.green} [{elapsed_precise}] [{wide_bar:.cyan/blue}] \
             {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})",
        )
        .unwrap()
        .progress_chars("#>-"),
    );

    let mut reader = BufReader::with_capacity(64 * 1024, pb.wrap_read(file));
    let mut counts: HashMap<(Token, Token), HashMap<Token, u32>> = HashMap::new();
    let mut start_counts: HashMap<(u8, u8), u32> = HashMap::new();

    let mut line = String::new();
    let mut stream = Vec::new();

    while reader.read_line(&mut line)? > 0 {
        for word in line.split(|c: char| decompose_hangul(c).is_none()) {
            if word.is_empty() {
                continue;
            }
            stream.clear();
            for (idx, c) in word.chars().enumerate() {
                let (l, v, t) = decompose_hangul(c).unwrap();
                if idx == 0 && ALLOWED_ONSETS.contains(&l) && ALLOWED_VOWELS.contains(&v) {
                    *start_counts.entry((l, v)).or_insert(0) += 1;
                }
                stream.push(Token::L(l));
                stream.push(Token::V(v));
                if t != 0 {
                    stream.push(Token::T(t));
                }
            }
            for w in stream.windows(3) {
                if is_allowed_transition(w[0], w[1], w[2]) {
                    *counts
                        .entry((w[0], w[1]))
                        .or_default()
                        .entry(w[2])
                        .or_insert(0) += 1;
                }
            }
        }
        line.clear();
    }
    pb.finish_with_message("counted transitions");

    let sp = ProgressBar::new_spinner();
    sp.enable_steady_tick(Duration::from_millis(80));
    sp.set_style(
        ProgressStyle::with_template("{spinner:.green} [{elapsed_precise}] {msg}").unwrap(),
    );
    sp.set_message(format!("pruning {} states...", counts.len()));

    let mut table: HashMap<(Token, Token), Vec<(Token, u32)>> = HashMap::new();
    for (state, next_map) in counts {
        let mut entries: Vec<(Token, u32)> = next_map
            .into_iter()
            .filter(|&(_, cnt)| cnt >= args.min_count)
            .collect();
        entries.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));

        let selected: Vec<(Token, u32)> = match state {
            (Token::L(_), Token::V(_)) => {
                let onsets = entries
                    .iter()
                    .filter(|(t, _)| matches!(t, Token::L(_)))
                    .take(args.max_onsets);
                let codas = entries
                    .iter()
                    .filter(|(t, _)| matches!(t, Token::T(_)))
                    .take(args.max_codas);
                onsets.chain(codas).copied().collect()
            }
            (Token::V(_), Token::T(_)) => entries
                .into_iter()
                .filter(|(t, _)| matches!(t, Token::L(_)))
                .take(args.max_onsets)
                .collect(),
            (Token::T(_), Token::L(_)) | (Token::V(_), Token::L(_)) => entries
                .into_iter()
                .filter(|(t, _)| matches!(t, Token::V(_)))
                .take(args.max_vowels)
                .collect(),
            _ => Vec::new(),
        };

        if selected.len() >= args.min_branch {
            table.insert(state, selected);
        }
    }

    // Fixed-point sink removal
    let mut pass = 0usize;
    loop {
        pass += 1;
        sp.set_message(format!("sink removal pass {pass} ({} states)", table.len()));
        let valid_states: HashSet<(Token, Token)> = table.keys().copied().collect();
        let mut changed = false;
        table.retain(|&(_, b), nexts| {
            let before = nexts.len();
            nexts.retain(|&(c, _)| valid_states.contains(&(b, c)));
            let keep = nexts.len() >= args.min_branch;
            if nexts.len() != before || !keep {
                changed = true;
            }
            keep
        });
        if !changed {
            break;
        }
    }

    let mut start_pairs: Vec<([u8; 2], u32)> = start_counts
        .into_iter()
        .filter(|&((l, v), cnt)| {
            cnt >= args.min_count && table.contains_key(&(Token::L(l), Token::V(v)))
        })
        .map(|((l, v), cnt)| ([l, v], cnt))
        .collect();
    start_pairs.sort_unstable_by_key(|&(lv, _)| lv);

    // Prune states unreachable from starts (closed subgraph preserves all out-degrees)
    let mut reachable: HashSet<(Token, Token)> = HashSet::new();
    let mut queue: VecDeque<(Token, Token)> = VecDeque::new();
    for &([l, v], _) in &start_pairs {
        let s = (Token::L(l), Token::V(v));
        if reachable.insert(s) {
            queue.push_back(s);
        }
    }
    while let Some(state @ (_, b)) = queue.pop_front() {
        if let Some(nexts) = table.get(&state) {
            for &(c, _) in nexts {
                let next_state = (b, c);
                if reachable.insert(next_state) {
                    queue.push_back(next_state);
                }
            }
        }
    }
    table.retain(|s, _| reachable.contains(s));

    let starts: Vec<[u8; 2]> = start_pairs.iter().map(|&(lv, _)| lv).collect();
    let raw_start_counts: Vec<u32> = start_pairs.iter().map(|&(_, c)| c).collect();
    let start_weights = quantize_weights(&raw_start_counts, args.temperature, args.max_prob);

    let mut entries = table
        .into_iter()
        .map(|((a, b), nexts)| {
            let mut pairs: Vec<(u8, u32)> =
                nexts.into_iter().map(|(t, c)| (t.to_u8(), c)).collect();
            pairs.sort_unstable_by_key(|&(tok, _)| tok);
            ([a.to_u8(), b.to_u8()], pairs)
        })
        .collect::<Vec<_>>();
    entries.sort_unstable_by_key(|(k, _)| *k);

    let total_edges: usize = entries.iter().map(|(_, v)| v.len()).sum();
    let mut keys = Vec::with_capacity(entries.len());
    let mut lens = Vec::with_capacity(entries.len());
    let mut values = Vec::with_capacity(total_edges);
    let mut weights = Vec::with_capacity(total_edges);

    for (k, pairs) in entries {
        let row_counts: Vec<u32> = pairs.iter().map(|&(_, c)| c).collect();
        let row_weights = quantize_weights(&row_counts, args.temperature, args.max_prob);
        keys.push(k);
        lens.push(u8::try_from(pairs.len()).expect("out-degree <= 67"));
        for ((v, _), w) in pairs.into_iter().zip(row_weights) {
            values.push(v);
            weights.push(w);
        }
    }

    sp.finish_with_message(format!(
        "finished: {} reachable states, {} starts, {} edges ({pass} sink passes)",
        keys.len(),
        starts.len(),
        values.len()
    ));

    Ok(PackedModel {
        starts,
        start_weights,
        keys,
        lens,
        values,
        weights,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    if args.min_branch < 2 {
        return Err("--min-branch must be at least 2".into());
    }
    if !matches!(
        args.temperature.partial_cmp(&0f64),
        Some(std::cmp::Ordering::Greater)
    ) {
        return Err("--temperature must be positive (or inf)".into());
    }
    if !(args.max_prob > 0.0 && args.max_prob <= 1.0) {
        return Err("--max-prob must lie in (0, 1]".into());
    }
    if !(args.diag_bits.is_finite() && args.diag_bits >= 0.0) {
        return Err("--diag-bits must be finite and non-negative".into());
    }

    let packed = train_packed(&args.corpus, &args)?;
    let bytes = packed.to_bytes()?;
    let model = RuntimeModel::from_bytes(&bytes)?;

    if let Some(parent) = args.output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(&args.output, &bytes)?;
    println!("wrote {} ({} bytes)", args.output.display(), bytes.len());

    let report = run_diagnostics(
        &packed,
        &model,
        args.diag_bits,
        args.diag_samples,
        args.diag_seed,
    );
    print!("{report}");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantize_uniform_at_infinite_temperature() {
        assert_eq!(
            quantize_weights(&[10, 500, 10_000], f64::INFINITY, 0.5),
            vec![1, 1, 1]
        );
    }

    #[test]
    fn quantize_enforces_max_prob_and_nonzero_floor() {
        let w = quantize_weights(&[100_000, 50_000, 100], 1.0, 0.4);
        let sum: f64 = w.iter().map(|&x| f64::from(x)).sum();
        for &x in &w {
            assert!(x >= 1);
            assert!(f64::from(x) / sum <= 0.4005);
        }
        // First two entries are capped equally at 0.4; third takes remaining 0.2
        assert_eq!(w[0], w[1]);
        assert!(w[0] > w[2]);
    }

    #[test]
    fn quantize_temperature_flattens_ratios() {
        let sharp = quantize_weights(&[1000, 100], 1.0, 1.0);
        let flat = quantize_weights(&[1000, 100], 2.0, 1.0);
        let ratio_sharp = f64::from(sharp[0]) / f64::from(sharp[1]);
        let ratio_flat = f64::from(flat[0]) / f64::from(flat[1]);
        assert!((ratio_sharp - 10.0).abs() < 0.05);
        assert!((ratio_flat - 10.0_f64.sqrt()).abs() < 0.05);
    }
}
