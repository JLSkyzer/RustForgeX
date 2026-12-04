//! C-38 : `rfx-cli explain`, la fiche d'une unite relue d'une base (T-411, premier pas).
//!
//! Cahier des charges : PARTIE 5.33, PARTIE 5.36. Decision : ADR-094. Maturite :
//! `STABLE`.
//!
//! Les descripteurs sont repris par le meme chemin que le runtime
//! ([`Analysis::restore`]), et la decision calculee par la meme fonction
//! ([`decision_card`]). Ce que la base ne garde pas est suppose au plus prudent et dit
//! dans la fiche : bytecode final inconnu (R-552), aucune regle `[overrides]`.

use std::fmt::Write;
use std::thread::available_parallelism;

use rfx_cache::WorkloadRecord;
use rfx_core::analysis::Analysis;
use rfx_core::explain::{decision_card, Context};
use rfx_model::{AnalysisCard, DecisionCard, RuntimeConfig, RuntimeMode, TopEntry, WorkId};

use crate::args::Args;
use crate::database::{self, Opened};
use crate::CliError;

/// Execute la commande.
///
/// # Errors
///
/// [`CliError`] sur une ligne de commande invalide, une base illisible ou une unite
/// absente.
pub fn run(arguments: &[String]) -> Result<String, CliError> {
    let args = Args::parse(arguments, 2, &["mode", "cores"])?;
    let text = args.positional[1].trim_start_matches("0x");
    let id = u64::from_str_radix(text, 16)
        .map(WorkId)
        .map_err(|_| CliError::Usage(format!("identifiant hexadecimal attendu : {text}")))?;
    let mode = match args.option("mode") {
        None => RuntimeMode::default(),
        Some(label) => RuntimeMode::parse(label)
            .ok_or_else(|| CliError::Usage(format!("mode inconnu : {label}")))?,
    };
    let cores = match args.positive("cores")? {
        Some(n) => u16::try_from(n).unwrap_or(u16::MAX),
        None => available_parallelism().map_or(1, |n| u16::try_from(n.get()).unwrap_or(u16::MAX)),
    };
    let opened = database::open(args.positional[0])?;
    render(&opened, id, mode, cores)
}

/// La mesure telle que la decision la lit.
fn measured(record: &WorkloadRecord) -> TopEntry {
    let d = &record.dynamics;
    // Borne par la saturation de `as` ; la moyenne est ramenee a zero au moins.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let calls_per_tick_x100 = (d.calls_per_tick.value().max(0.0) * 100.0).round() as u64;
    TopEntry {
        calls_per_tick_x100,
        cpu_ns_p50: d.cpu_ns.p50(),
        cpu_ns_p95: d.cpu_ns.p95(),
        ..TopEntry::default()
    }
}

fn render(opened: &Opened, id: WorkId, mode: RuntimeMode, cores: u16) -> Result<String, CliError> {
    let record = opened
        .db
        .get(id)
        .ok_or_else(|| CliError::Failed(format!("unite {:016x} absente de la base", id.0)))?;
    let mut analysis = Analysis::new(&RuntimeConfig::default());
    analysis.restore(
        opened
            .db
            .iter()
            .filter_map(|r| r.analysis.clone().map(|a| (r.id, a)))
            .collect(),
    );

    let mut out = String::new();
    let d = &record.descriptor;
    // L'ecriture dans une `String` ne peut pas echouer.
    let _ = writeln!(out, "unite {:016x}", id.0);
    let _ = writeln!(
        out,
        "  {}:{}#{}{} ({:?})",
        d.owner_id, d.class_internal_name, d.method_name, d.method_descriptor, d.side
    );
    let m = measured(record);
    let dynamics = &record.dynamics;
    let _ = writeln!(out, "MEASURED");
    let _ = writeln!(
        out,
        "  appels {} ; par tick {:.2} ; cpu par appel p50 {} ns, p95 {} ns ; {:?}",
        dynamics.total_calls,
        dynamics.calls_per_tick.value(),
        m.cpu_ns_p50,
        m.cpu_ns_p95,
        dynamics.heat
    );
    let Some(descriptor) = analysis.descriptor(id) else {
        let why = if record.analysis.is_some() {
            "analyse ecrite par une autre version de l'analyse : ecartee"
        } else {
            "unite non decrite dans cette base"
        };
        let _ = writeln!(out, "ANALYSIS\n  {why}\nDECISION\n  aucune sans analyse");
        return Ok(out);
    };
    analysis_block(&mut out, &descriptor.card());
    let card = decision_card(
        descriptor,
        Some(&m),
        &Context {
            mode,
            logical_cores: cores,
            identity: Some(d),
            user_rules: &[],
            foreign_transformer: true,
        },
    );
    decision_block(&mut out, &card, cores);
    Ok(out)
}

fn list(items: &[String]) -> String {
    if items.is_empty() {
        "aucun".to_owned()
    } else {
        items.join(", ")
    }
}

fn analysis_block(out: &mut String, a: &AnalysisCard) {
    let _ = writeln!(out, "ANALYSIS");
    let _ = writeln!(
        out,
        "  graphe : {} noeuds, {} appels resolus, {} non resolus{}{}",
        a.graph_nodes,
        a.resolved_calls,
        a.unresolved_calls,
        if a.truncated { ", tronque" } else { "" },
        if a.reflection { ", reflexion" } else { "" }
    );
    let _ = writeln!(out, "  lit ({}) : {}", a.reads_precision, list(&a.reads));
    let _ = writeln!(
        out,
        "  ecrit ({}) : {}",
        a.writes_precision,
        list(&a.writes)
    );
    let _ = writeln!(
        out,
        "  effets de bord : {}{}",
        list(&a.side_effects),
        if a.side_effects_unknown {
            " (partie inconnue)"
        } else {
            ""
        }
    );
    let _ = writeln!(
        out,
        "  fil autoritatif requis : {} ; deterministe : {} ; sensible a l'ordre : {}",
        a.main_thread_required, a.deterministic, a.order_sensitive
    );
    let _ = writeln!(out, "  drapeaux : {}", list(&a.flags));
    let _ = writeln!(out, "  confiance : {}/1000", a.confidence_x1000);
}

fn decision_block(out: &mut String, c: &DecisionCard, cores: u16) {
    let _ = writeln!(out, "DECISION (recalculee hors ligne, non appliquee)");
    let _ = writeln!(
        out,
        "  hypotheses : bytecode final inconnu (R-552), aucune regle [overrides], {cores} coeurs \
         logiques"
    );
    let _ = writeln!(
        out,
        "  mode {} ; strategie {} (TL{}) ; gain attendu {} ns/tick",
        c.mode, c.strategy, c.level, c.expected_gain_ns
    );
    let _ = writeln!(
        out,
        "  risques /1000 : correction {}, stabilite {}, compatibilite {}, donnees {} ; portee {}",
        c.correctness_x1000, c.stability_x1000, c.compat_x1000, c.data_x1000, c.blast
    );
    let _ = writeln!(out, "  regles de risque : {}", list(&c.risk_rules));
    let _ = writeln!(
        out,
        "  compatibilite : {} (source {})",
        c.compat_verdict, c.compat_source
    );
    for r in &c.rejected {
        let _ = writeln!(out, "  rejete {} : {}", r.strategy, list(&r.reasons));
    }
    for r in &c.reasons {
        let _ = writeln!(
            out,
            "  raison {} {} [{}] sujet {} poids {}{}",
            r.code,
            r.key,
            r.evidence,
            r.subject,
            r.weight,
            if r.blocking { " (bloquante)" } else { "" }
        );
    }
}

#[cfg(test)]
mod tests {
    use rfx_core::analysis::ANALYSIS_STAMP;
    use rfx_model::{AccessSet, DeterminismFacts, PersistedAnalysis, SideEffectSet, ThreadFacts};

    use super::*;
    use crate::database::tests::{record, write};

    fn words(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn an_undescribed_unit_has_a_measure_and_no_decision() {
        let unit = record("alpha", "work", 10, 20_000);
        let id = format!("{:016x}", unit.id.0);
        let path = write("explain-bare", &[unit]);
        let db = path.to_str().unwrap();
        let text = run(&words(&[db, &id])).unwrap();
        assert!(text.contains("appels 10 ; par tick 10.00"), "{text}");
        assert!(text.contains("non decrite"), "{text}");
        assert!(text.contains("aucune sans analyse"), "{text}");
        assert!(matches!(run(&words(&[db, "1"])), Err(CliError::Failed(_))));
        assert!(matches!(run(&words(&[db, "zz"])), Err(CliError::Usage(_))));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_described_unit_gets_a_conservative_decision() {
        let mut unit = record("alpha", "work", 10, 20_000);
        unit.analysis = Some(PersistedAnalysis {
            stamp: ANALYSIS_STAMP,
            bytecode_hash: None,
            nodes: 3,
            resolved_calls: 2,
            unresolved_calls: 0,
            graph_truncated: false,
            reflection: false,
            recursive_root: false,
            rounds: 1,
            calls: Vec::new(),
            depth: 1,
            truncated: false,
            external_locks: None,
            reads: AccessSet::default(),
            writes: AccessSet::default(),
            side_effects: SideEffectSet::default(),
            locks: false,
            thread: ThreadFacts::default(),
            determinism: DeterminismFacts::default(),
            may_be_dispatched: false,
        });
        let id = format!("0x{:x}", unit.id.0);
        let path = write("explain-full", std::slice::from_ref(&unit));
        let db = path.to_str().unwrap();
        let text = run(&words(&[db, &id, "--mode", "safe", "--cores", "4"])).unwrap();
        assert!(text.contains("3 noeuds, 2 appels resolus"), "{text}");
        assert!(text.contains("mode Safe"), "{text}");
        assert!(text.contains("4 coeurs"), "{text}");
        assert!(
            text.contains("compatibilite : FORCE_SERIAL (source Detected)"),
            "{text}"
        );
        assert!(text.contains("java_only_fallback"), "{text}");
        assert!(run(&words(&[db, &id, "--mode", "turbo"])).is_err());
        std::fs::remove_file(path).unwrap();

        // Un autre tampon d'analyse : ecartee, et la fiche le dit.
        if let Some(a) = unit.analysis.as_mut() {
            a.stamp ^= 1;
        }
        let path = write("explain-stale", &[unit]);
        let text = run(&words(&[path.to_str().unwrap(), &id])).unwrap();
        assert!(text.contains("autre version de l'analyse"), "{text}");
        std::fs::remove_file(path).unwrap();
    }
}
