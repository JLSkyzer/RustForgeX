//! C-38 : `rfx-cli inspect`, lister et filtrer les unites d'une base.
//!
//! Cahier des charges : PARTIE 5.36. Decision : ADR-094. Maturite : `STABLE`.

use std::cmp::Reverse;
use std::fmt::Write;

use rfx_cache::WorkloadRecord;
use rfx_model::Heat;

use crate::args::Args;
use crate::database::{self, Opened};
use crate::CliError;

/// Unites listees sans `--top`.
const DEFAULT_TOP: usize = 20;

/// Execute la commande.
///
/// # Errors
///
/// [`CliError`] sur une ligne de commande invalide ou une base illisible.
pub fn run(arguments: &[String]) -> Result<String, CliError> {
    let args = Args::parse(arguments, 1, &["owner", "heat", "top"])?;
    let filter = Filter {
        owner: args.option("owner"),
        heat: args.option("heat").map(heat).transpose()?,
        top: args.positive("top")?.unwrap_or(DEFAULT_TOP),
    };
    let opened = database::open(args.positional[0])?;
    Ok(render(&opened, &filter))
}

struct Filter<'a> {
    owner: Option<&'a str>,
    heat: Option<Heat>,
    top: usize,
}

fn heat(text: &str) -> Result<Heat, CliError> {
    match text {
        "cold" => Ok(Heat::Cold),
        "warm" => Ok(Heat::Warm),
        "hot" => Ok(Heat::Hot),
        "critical" => Ok(Heat::Critical),
        other => Err(CliError::Usage(format!(
            "classe de cout inconnue : {other}"
        ))),
    }
}

fn render(opened: &Opened, filter: &Filter<'_>) -> String {
    let [major, minor, patch] = opened.fingerprint.rfx_version;
    let db = &opened.db;
    let analysed = db.iter().filter(|r| r.analysis.is_some()).count();
    let called = db.iter().filter(|r| r.dynamics.total_calls > 0).count();
    let mut out = String::new();
    // L'ecriture dans une `String` ne peut pas echouer.
    let _ = writeln!(
        out,
        "base ecrite par RUSTFORGE-X {major}.{minor}.{patch} : {} unites, {called} appelees, {analysed} decrites",
        db.len()
    );
    let count = |h: Heat| db.iter().filter(|r| r.dynamics.heat == h).count();
    let _ = writeln!(
        out,
        "classes de cout : {} critical, {} hot, {} warm, {} cold",
        count(Heat::Critical),
        count(Heat::Hot),
        count(Heat::Warm),
        count(Heat::Cold)
    );

    let mut kept: Vec<&WorkloadRecord> = db
        .iter()
        .filter(|r| filter.owner.is_none_or(|o| r.descriptor.owner_id == o))
        .filter(|r| filter.heat.is_none_or(|h| r.dynamics.heat == h))
        .collect();
    kept.sort_by_key(|r| {
        let d = &r.dynamics;
        (Reverse(d.ns_per_tick()), Reverse(d.total_calls), r.id)
    });
    let shown = kept.len().min(filter.top);
    let _ = writeln!(out, "{shown} sur {} unites retenues", kept.len());
    if shown == 0 {
        return out;
    }
    let _ = writeln!(
        out,
        "ns/tick = appels par tick x mediane par appel (borne basse d'un compartiment) ; \
         0 : jamais chronometree"
    );
    let _ = writeln!(
        out,
        "{:16}  {:8}  {:>12}  {:>12}  {:>12}  unite",
        "id", "cout", "ns/tick", "appels/tick", "appels"
    );
    for r in kept.into_iter().take(shown) {
        let d = &r.dynamics;
        let _ = writeln!(
            out,
            "{:016x}  {:8}  {:>12}  {:>12.2}  {:>12}  {}:{}#{}{}",
            r.id.0,
            format!("{:?}", d.heat).to_lowercase(),
            d.ns_per_tick(),
            d.calls_per_tick.value(),
            d.total_calls,
            r.descriptor.owner_id,
            r.descriptor.class_internal_name,
            r.descriptor.method_name,
            r.descriptor.method_descriptor
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::tests::{record, write};

    fn words(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn units_are_listed_by_cost_and_filtered() {
        let path = write(
            "inspect",
            &[
                record("alpha", "small", 1, 1_000),
                record("beta", "big", 100, 100_000),
                record("alpha", "middle", 10, 20_000),
            ],
        );
        let db = path.to_str().unwrap();

        let all = run(&words(&[db])).unwrap();
        assert!(all.contains("3 unites, 3 appelees, 0 decrites"), "{all}");
        let at = |name: &str| all.find(name).unwrap_or_else(|| panic!("{name}\n{all}"));
        assert!(at("#big") < at("#middle") && at("#middle") < at("#small"));
        assert!(all.contains("alpha:alpha/Unit#middle()V"), "{all}");

        let alpha = run(&words(&[db, "--owner", "alpha", "--top", "1"])).unwrap();
        assert!(alpha.contains("1 sur 2 unites retenues"), "{alpha}");
        assert!(
            alpha.contains("#middle") && !alpha.contains("#big"),
            "{alpha}"
        );

        let critical = run(&words(&[db, "--heat", "critical"])).unwrap();
        assert!(
            critical.contains("#big") && !critical.contains("#small"),
            "{critical}"
        );

        assert!(run(&words(&[db, "--heat", "tiede"])).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
