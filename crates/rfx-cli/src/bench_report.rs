//! C-38 : `rfx-cli bench-report`, les ecarts entre deux resultats de benchmarks.
//!
//! Cahier des charges : PARTIE 5.34, PARTIE 5.36, R-580, R-581. Decision : ADR-094.
//! Maturite : `STABLE`.
//!
//! Une mesure est tout objet du fichier qui porte `median` avec, soit `ci_lower`,
//! `ci_upper` et `samples` (intervalle de confiance : micro-mesures), soit `min`, `max`
//! et `runs` (etendue des executions : macro-mesures) ; son nom est son chemin. L'outil
//! ne dit ni « mieux » ni « moins bien » : le sens depend de la mesure. Il dit l'ecart
//! des medianes, et si les deux dispersions sont disjointes. Une etendue n'est pas un
//! intervalle de confiance, et la sortie le dit.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::Value;

use crate::args::Args;
use crate::CliError;

/// Execute la commande.
///
/// # Errors
///
/// [`CliError`] sur une ligne de commande invalide, un fichier illisible, ou deux
/// fichiers sans mesure commune.
pub fn run(arguments: &[String]) -> Result<String, CliError> {
    let args = Args::parse(arguments, 2, &[])?;
    let reference = read(args.positional[0])?;
    let candidate = read(args.positional[1])?;
    render(&reference, &candidate)
}

fn read(path: &str) -> Result<Value, CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| CliError::Failed(format!("{path} : illisible ({e})")))?;
    serde_json::from_str(&text)
        .map_err(|e| CliError::Failed(format!("{path} : JSON invalide ({e})")))
}

/// Ce que la dispersion d'une mesure est.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spread {
    /// Intervalle de confiance.
    Confidence,
    /// Minimum et maximum des executions.
    Range,
}

#[derive(Debug)]
struct Measure<'a> {
    median: f64,
    spread: Spread,
    lower: f64,
    upper: f64,
    count: u64,
    unit: &'a str,
}

fn measure(value: &Value) -> Option<Measure<'_>> {
    let number = |key: &str| value.get(key).and_then(Value::as_f64);
    let dispersion = |spread, lower: &str, upper: &str, count: &str| {
        Some((
            spread,
            number(lower)?,
            number(upper)?,
            value.get(count).and_then(Value::as_u64)?,
        ))
    };
    let median = number("median")?;
    let (spread, lower, upper, count) =
        dispersion(Spread::Confidence, "ci_lower", "ci_upper", "samples")
            .or_else(|| dispersion(Spread::Range, "min", "max", "runs"))?;
    Some(Measure {
        median,
        spread,
        lower,
        upper,
        count,
        unit: value.get("unit").and_then(Value::as_str).unwrap_or(""),
    })
}

fn collect<'a>(value: &'a Value, path: &str, into: &mut BTreeMap<String, Measure<'a>>) {
    if let Some(found) = measure(value) {
        into.insert(path.to_owned(), found);
        return;
    }
    if let Value::Object(map) = value {
        for (key, child) in map {
            let child_path = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            collect(child, &child_path, into);
        }
    }
}

/// Ce qui empeche de lire l'ecart comme celui du seul code.
fn caveats(reference: &Value, candidate: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["level", "benchmark", "test"] {
        if reference.get(key) != candidate.get(key) {
            out.push(format!("les deux fichiers n'ont pas le meme `{key}`"));
        }
    }
    match (reference.get("hardware"), candidate.get("hardware")) {
        (Some(a), Some(b)) if a != b => out.push("materiels differents".to_owned()),
        (Some(_), Some(_)) => {}
        _ => out.push("materiel absent d'un fichier au moins : non compare".to_owned()),
    }
    for (name, file) in [("reference", reference), ("candidat", candidate)] {
        if file.get("dirty").and_then(Value::as_bool) == Some(true) {
            out.push(format!(
                "{name} mesure sur un arbre modifie : son commit ne le decrit pas"
            ));
        }
    }
    out
}

fn commit(file: &Value) -> String {
    let commit = file
        .get("commit")
        .and_then(Value::as_str)
        .unwrap_or("inconnu");
    commit.chars().take(7).collect()
}

/// Une mesure telle qu'elle s'ecrit : mediane, dispersion, repetitions, unite.
fn side(m: &Measure<'_>) -> String {
    let unit = if m.unit.is_empty() {
        String::new()
    } else {
        format!(" {}", m.unit)
    };
    format!(
        "{:.3} [{:.3} ; {:.3}] n={}{unit}",
        m.median, m.lower, m.upper, m.count
    )
}

/// Ce que les deux dispersions permettent de dire de l'ecart.
fn verdict(a: &Measure<'_>, b: &Measure<'_>) -> &'static str {
    if a.count < 2 || b.count < 2 {
        return "une seule repetition : dispersion inconnue, ecart non etabli (R-581)";
    }
    let apart = a.upper < b.lower || b.upper < a.lower;
    match (a.spread, b.spread, apart) {
        (Spread::Confidence, Spread::Confidence, true) => "intervalles disjoints",
        (Spread::Confidence, Spread::Confidence, false) => {
            "intervalles qui se chevauchent : ecart non etabli"
        }
        (Spread::Range, Spread::Range, true) => {
            "etendues disjointes (pas un intervalle de confiance)"
        }
        (Spread::Range, Spread::Range, false) => "etendues qui se chevauchent : ecart non etabli",
        _ => "dispersions de natures differentes : ecart non etabli",
    }
}

fn render(reference: &Value, candidate: &Value) -> Result<String, CliError> {
    let mut before = BTreeMap::new();
    let mut after = BTreeMap::new();
    collect(reference, "", &mut before);
    collect(candidate, "", &mut after);
    let common: Vec<_> = before
        .iter()
        .filter_map(|(name, a)| after.get(name).map(|b| (name, a, b)))
        .collect();
    if common.is_empty() {
        return Err(CliError::Failed(
            "aucune mesure commune avec une dispersion et un nombre de repetitions (R-581)"
                .to_owned(),
        ));
    }
    let mut out = String::new();
    // L'ecriture dans une `String` ne peut pas echouer.
    let _ = writeln!(
        out,
        "reference {} -> candidat {} : {} mesures communes",
        commit(reference),
        commit(candidate),
        common.len()
    );
    for caveat in caveats(reference, candidate) {
        let _ = writeln!(out, "RESERVE : {caveat}");
    }
    for (name, a, b) in common {
        let delta = if a.median == 0.0 {
            "ecart relatif sans objet".to_owned()
        } else {
            format!("{:+.1} %", (b.median - a.median) / a.median.abs() * 100.0)
        };
        let _ = writeln!(
            out,
            "{name} : {} -> {} ; {delta} ; {}",
            side(a),
            side(b),
            verdict(a, b)
        );
    }
    for (label, only, other) in [
        ("la reference", &before, &after),
        ("le candidat", &after, &before),
    ] {
        for name in only.keys().filter(|k| !other.contains_key(*k)) {
            let _ = writeln!(out, "seulement dans {label} : {name}");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn file(commit: &str, dirty: bool, encode: [f64; 3], extra: &str) -> Value {
        let metric = |m: [f64; 3]| json!({"median": m[0], "ci_lower": m[1], "ci_upper": m[2], "samples": 100, "unit": "ns"});
        let mut metrics = serde_json::Map::new();
        metrics.insert("encode".to_owned(), metric(encode));
        metrics.insert("decode".to_owned(), metric([100.0, 90.0, 110.0]));
        metrics.insert(extra.to_owned(), metric([1.0, 1.0, 1.0]));
        json!({"commit": commit, "dirty": dirty, "level": "micro",
               "hardware": {"logical_cores": 16}, "metrics": metrics})
    }

    #[test]
    fn deltas_are_given_with_whether_they_exceed_the_noise() {
        let before = file("aaaaaaaaaa", false, [10.0, 9.0, 11.0], "gone");
        let after = file("bbbbbbbbbb", false, [20.0, 19.0, 21.0], "new");
        let text = render(&before, &after).unwrap();
        assert!(
            text.starts_with("reference aaaaaaa -> candidat bbbbbbb : 2 mesures"),
            "{text}"
        );
        assert!(text.contains("metrics.encode : 10.000"), "{text}");
        assert!(text.contains("+100.0 % ; intervalles disjoints"), "{text}");
        assert!(
            text.contains("+0.0 % ; intervalles qui se chevauchent"),
            "{text}"
        );
        assert!(
            text.contains("seulement dans la reference : metrics.gone"),
            "{text}"
        );
        assert!(
            text.contains("seulement dans le candidat : metrics.new"),
            "{text}"
        );
        assert!(!text.contains("RESERVE"), "{text}");
    }

    #[test]
    fn differences_that_blur_the_comparison_are_said() {
        let before = file("a", true, [10.0, 9.0, 11.0], "x");
        let mut after = file("b", false, [10.0, 9.0, 11.0], "x");
        after["hardware"] = json!({"logical_cores": 4});
        after["level"] = json!("macro");
        let text = render(&before, &after).unwrap();
        assert!(text.contains("materiels differents"), "{text}");
        assert!(text.contains("meme `level`"), "{text}");
        assert!(
            text.contains("reference mesure sur un arbre modifie"),
            "{text}"
        );
    }

    #[test]
    fn runs_with_a_range_are_compared_and_not_called_an_interval() {
        let macro_file = |median: f64, min: f64, max: f64| {
            json!({"level": "macro", "configurations": {"c": {"metrics": {
                "mspt_p50": {"median": median, "min": min, "max": max, "runs": 5}}}}})
        };
        let apart = render(&macro_file(4.0, 3.9, 4.1), &macro_file(5.0, 4.8, 5.2)).unwrap();
        assert!(
            apart.contains("configurations.c.metrics.mspt_p50 : 4.000"),
            "{apart}"
        );
        assert!(
            apart.contains("+25.0 % ; etendues disjointes (pas un intervalle"),
            "{apart}"
        );
        let close = render(&macro_file(4.0, 3.9, 4.1), &macro_file(4.05, 3.9, 4.2)).unwrap();
        assert!(close.contains("etendues qui se chevauchent"), "{close}");
        let mut once = macro_file(9.0, 9.0, 9.0);
        once["configurations"]["c"]["metrics"]["mspt_p50"]["runs"] = json!(1);
        let single = render(&once, &macro_file(4.0, 3.9, 4.1)).unwrap();
        assert!(single.contains("une seule repetition"), "{single}");
    }

    #[test]
    fn a_value_without_interval_is_not_a_measure() {
        let bare = json!({"metrics": {"x": {"median": 1.0}}});
        assert!(render(&bare, &bare).is_err());
    }
}
