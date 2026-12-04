//! C-36 : collecte des micro-benchmarks vers le format de résultat normatif.
//!
//! Cahier des charges : PARTIE 21. Exigences : R-580 et R-860 (aucun chiffre publié
//! qui ne vienne d'un fichier généré), R-581 (aucun benchmark sans intervalle de
//! confiance ni nombre de répétitions), R-861 (résultat JSON versionné dans
//! `benchmarks/results/`). Maturité : `STABLE`.
//!
//! Criterion écrit ses mesures brutes sous `target/criterion/`. Ce programme les relit,
//! en tire médiane, écart interquartile et intervalle de confiance, et écrit un
//! fichier au schéma de la PARTIE 21.3.
//!
//! # Pourquoi recalculer médiane et IQR plutôt que lire celles de criterion
//!
//! Le fichier `estimates.json` de criterion donne une médiane et un écart absolu
//! médian, pas l'écart interquartile qu'exige le schéma. Les recalculer depuis les
//! échantillons bruts évite de faire passer une statistique pour une autre — et rend
//! le calcul lisible ici même, plutôt que de dépendre de la définition qu'en retient
//! une version donnée de criterion.
//!
//! # Ce que ce programme n'est pas
//!
//! Ce n'est pas le harnais macro. Il ne mesure rien en jeu, ne connaît ni MSPT ni TPS,
//! et ne peut donc pas répondre à la question « quel est l'overhead de RUSTFORGE-X ».
//! Cette réponse viendra du niveau B, décrit en PARTIE 21.2.

mod callgraph_acceptance;
mod callgraph_cost;
mod climate_file;
mod dataflow_corpus;
mod digest_diff;
mod insn_corpus;
mod interface_closure;
mod macro_bench;
mod ranking;
mod telemetry_cost;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Version du schéma de résultat (PARTIE 21.3).
const RESULT_SCHEMA: u32 = 1;

/// Niveau de confiance des intervalles rapportés par criterion.
const CONFIDENCE_LEVEL: f64 = 0.95;

/// Une mesure publiée, au format du schéma normatif.
#[derive(Debug, Serialize)]
struct Metric {
    /// Médiane des temps par itération.
    median: f64,
    /// Écart interquartile : la dispersion, jamais la moyenne seule (PARTIE 21.3).
    iqr: f64,
    /// Borne basse de l'intervalle de confiance de la médiane.
    ci_lower: f64,
    /// Borne haute de l'intervalle de confiance de la médiane.
    ci_upper: f64,
    /// Niveau de confiance de cet intervalle.
    confidence_level: f64,
    /// Nombre d'échantillons — R-581 l'exige explicitement.
    samples: usize,
    /// Unité, toujours la nanoseconde pour les micro-benchmarks.
    unit: &'static str,
}

/// Matériel de la machine de mesure, tel que C-45 le rapporte.
#[derive(Debug, Serialize)]
struct Hardware {
    /// Cœurs physiques mesurés.
    physical_cores: u16,
    /// Cœurs logiques mesurés.
    logical_cores: u16,
    /// Mémoire physique totale, en gibioctets.
    ram_gb: u64,
    /// `false` si la sonde matérielle n'a pas pu mesurer les cœurs : les valeurs
    /// ci-dessus ne sont alors pas des mesures, et le résultat le dit.
    probed: bool,
}

/// Fichier de résultat, au schéma de la PARTIE 21.3.
#[derive(Debug, Serialize)]
struct BenchmarkResult {
    /// Version du schéma.
    schema: u32,
    /// Version du paquet mesuré.
    rfx_version: String,
    /// Commit mesuré, ou `"unknown"` si le dépôt n'a pas pu être interrogé.
    commit: String,
    /// `true` si l'arbre de travail portait des modifications non commitées.
    dirty: bool,
    /// Niveau du harnais : `"micro"` ici, `"macro"` pour le niveau B.
    level: &'static str,
    /// Horodatage de la collecte, en secondes depuis l'époque Unix.
    collected_at: u64,
    /// Matériel de mesure.
    hardware: Hardware,
    /// Mesures, indexées par identifiant de benchmark.
    metrics: BTreeMap<String, Metric>,
    /// Remarques : tout ce qui limite la lecture du résultat.
    notes: Vec<String>,
}

/// Échantillons bruts écrits par criterion.
#[derive(Debug, Deserialize)]
struct Sample {
    /// Nombre d'itérations de chaque échantillon.
    iters: Vec<f64>,
    /// Temps total de chaque échantillon, en nanosecondes.
    times: Vec<f64>,
}

/// Estimation d'une statistique par criterion.
#[derive(Debug, Deserialize)]
struct Estimate {
    confidence_interval: ConfidenceInterval,
}

/// Intervalle de confiance rapporté par criterion.
#[derive(Debug, Deserialize)]
struct ConfidenceInterval {
    lower_bound: f64,
    upper_bound: f64,
}

/// Estimations écrites par criterion pour un benchmark.
#[derive(Debug, Deserialize)]
struct Estimates {
    median: Estimate,
}

fn main() {
    let level = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "micro".to_owned());
    match level.as_str() {
        "micro" => micro(),
        "macro" => macro_level(),
        "digest" => digest_level(),
        "roundtrip" => roundtrip_level(),
        "roundtrips" => roundtrips_level(),
        "telemetry" => telemetry_level(),
        "ranking" => ranking_level(),
        "callgraph" => callgraph_level(),
        "callgraph-acceptance" => callgraph_acceptance_level(),
        "insn" => insn_level(),
        "dataflow" => dataflow_level(),
        "interfaces" => interfaces_level(),
        "openworld" => openworld_level(),
        "kernels" => kernels_level(),
        "climate" => climate_level(),
        other => {
            eprintln!(
                "niveau inconnu « {other} » — attendu : micro | macro | digest | roundtrip \
                 | roundtrips | telemetry | ranking | callgraph | callgraph-acceptance | insn \
                 | dataflow | interfaces | openworld | kernels | climate"
            );
            std::process::exit(2);
        }
    }
}

/// Test de gameplay G-08 : l'etat relu apres rechargement est-il celui qui a ete
/// sauvegarde ? Egalite stricte. Code de sortie : `0` fidele, `1` ecart, `2` invalide.
///
/// `rfx-bench roundtrip <empreinte-avant-sauvegarde> <empreinte-apres-rechargement>`
fn roundtrip_level() {
    let paths: Vec<String> = std::env::args().skip(2).collect();
    if paths.len() != 2 {
        eprintln!("usage : rfx-bench roundtrip <sauvegarde> <rechargement>");
        std::process::exit(2);
    }
    let load = |path: &str| -> digest_diff::DigestFile {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("{path} : illisible ({e})");
            std::process::exit(2);
        });
        serde_json::from_str(&text).unwrap_or_else(|e| {
            eprintln!("{path} : format inattendu ({e})");
            std::process::exit(2);
        })
    };
    let (saved, reloaded) = (load(&paths[0]), load(&paths[1]));
    let result = digest_diff::round_trip(&saved, &reloaded);

    println!(
        "aller-retour « {} » -> « {} » (RUSTFORGE-X {}) : {} chunks compares",
        saved.label,
        reloaded.label,
        if saved.rfx_active { "actif" } else { "inactif" },
        result.compared
    );
    for problem in &result.invalid {
        println!("INVALIDE : {problem}");
    }
    if result.components.is_empty() {
        println!("aucun ecart");
    }
    for (name, count) in &result.components {
        println!("    {name:<16} {count} chunks en ecart");
    }
    for (chunk, name) in &result.examples {
        println!("    exemple : {chunk:<10} {name}");
    }
    if !result.invalid.is_empty() {
        println!("VERDICT : aller-retour invalide");
        std::process::exit(2);
    }
    if result.passed() {
        println!("VERDICT : etat relu identique a l'etat sauvegarde");
    } else {
        println!("VERDICT : ECART entre l'etat sauvegarde et l'etat relu");
        std::process::exit(1);
    }
}

/// Test de gameplay G-08 : l'aller-retour du candidat change-t-il quelque chose que
/// celui des references ne change jamais ? Code de sortie : `0` rien d'imputable, `1`
/// changement imputable au candidat, `2` comparaison invalide.
///
/// `rfx-bench roundtrips <ref1-sauv> <ref1-relu> <ref2-sauv> <ref2-relu> <cand-sauv>
/// <cand-relu>`
fn roundtrips_level() {
    let paths: Vec<String> = std::env::args().skip(2).collect();
    if paths.len() != 6 {
        eprintln!(
            "usage : rfx-bench roundtrips <ref1-sauv> <ref1-relu> <ref2-sauv> <ref2-relu> \
             <cand-sauv> <cand-relu>"
        );
        std::process::exit(2);
    }
    let load = |path: &str| -> digest_diff::DigestFile {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("{path} : illisible ({e})");
            std::process::exit(2);
        });
        serde_json::from_str(&text).unwrap_or_else(|e| {
            eprintln!("{path} : format inattendu ({e})");
            std::process::exit(2);
        })
    };
    let files: Vec<digest_diff::DigestFile> = paths.iter().map(|p| load(p)).collect();
    let verdict = digest_diff::judge_round_trips(
        (&files[0], &files[1]),
        (&files[2], &files[3]),
        (&files[4], &files[5]),
    );

    println!(
        "allers-retours : references « {} » et « {} », candidat « {} » (RUSTFORGE-X {})",
        files[0].label,
        files[2].label,
        files[4].label,
        if files[4].rfx_active {
            "actif"
        } else {
            "inactif"
        }
    );
    if verdict.classes.is_empty() {
        println!("aucun changement, dans aucun aller-retour");
    } else {
        println!(
            "{:<60}{:>7}{:>7}{:>7}  verdict",
            "classe de changement", "ref1", "ref2", "cand."
        );
    }
    for c in &verdict.classes {
        let state = if c.attributable() {
            "IMPUTABLE au candidat"
        } else if c.candidate == 0 {
            "references seules"
        } else {
            "toleree, deja produite par le jeu"
        };
        println!(
            "{:<60}{:>7}{:>7}{:>7}  {state}",
            c.key, c.reference, c.second, c.candidate
        );
    }
    for problem in &verdict.invalid {
        println!("INVALIDE : {problem}");
    }
    if !verdict.invalid.is_empty() {
        println!("VERDICT : comparaison invalide");
        std::process::exit(2);
    }
    if verdict.passed() {
        println!("VERDICT : l'aller-retour du candidat ne change rien que le jeu ne change deja");
    } else {
        println!("VERDICT : CHANGEMENT imputable au candidat");
        std::process::exit(1);
    }
}

/// Test de gameplay (PARTIE 20.3.4) : egalite d'etat entre references et candidat.
///
/// `rfx-bench digest <reference> <seconde-reference> <candidat>`. Code de sortie : `0` si
/// rien n'est attribuable au candidat, `1` s'il diverge hors du bruit, `2` si la
/// comparaison ne vaut rien (fichier illisible, graines differentes, generation
/// incomplete).
fn digest_level() {
    let paths: Vec<String> = std::env::args().skip(2).collect();
    if paths.len() != 3 {
        eprintln!("usage : rfx-bench digest <reference> <seconde-reference> <candidat>");
        std::process::exit(2);
    }
    let load = |path: &str| -> digest_diff::DigestFile {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("{path} : illisible ({e})");
            std::process::exit(2);
        });
        serde_json::from_str(&text).unwrap_or_else(|e| {
            eprintln!("{path} : format inattendu ({e})");
            std::process::exit(2);
        })
    };
    let (reference, second, candidate) = (load(&paths[0]), load(&paths[1]), load(&paths[2]));
    let verdict = digest_diff::judge(&reference, &second, &candidate);

    println!(
        "references « {} » et « {} », candidat « {} » (RUSTFORGE-X {}, {} methodes sondees)",
        reference.label,
        second.label,
        candidate.label,
        if candidate.rfx_active {
            "actif"
        } else {
            "inactif"
        },
        candidate.methods_probed
    );
    println!(
        "{} chunks presents dans les trois executions",
        verdict.compared
    );
    println!(
        "{:<16}{:>9}{:>11}{:>11}{:>13}{:>13}{:>9}  verdict",
        "composante", "egaux", "ref1 seule", "ref2 seule", "cand. seul", "3 differents", "p"
    );
    let alpha = verdict.alpha();
    for c in &verdict.components {
        let state = match (c.passed_at(alpha), c.deterministic()) {
            (true, true) => "egalite stricte",
            (true, false) => "passe, resolution limitee par le bruit du jeu",
            (false, true) => "ECART sur une composante deterministe",
            (false, false) => "ECART : candidat intrus plus souvent que le hasard",
        };
        let p = if c.deterministic() {
            "-".to_owned()
        } else {
            format!("{:.3}", c.p_value())
        };
        println!(
            "{:<16}{:>9}{:>11}{:>11}{:>13}{:>13}{:>9}  {state}",
            c.name, c.all_equal, c.reference_odd, c.second_odd, c.candidate_odd, c.all_different, p
        );
    }
    println!(
        "seuil : p < {} / {} composantes bruitees = {:.5} (Bonferroni) ; egalite stricte sur \
         une composante deterministe",
        digest_diff::ALPHA,
        verdict.noisy_tests(),
        alpha
    );
    for problem in &verdict.invalid {
        println!("INVALIDE : {problem}");
    }

    if !verdict.invalid.is_empty() {
        println!("VERDICT : comparaison invalide");
        std::process::exit(2);
    }
    if verdict.passed() {
        println!("VERDICT : le candidat n'est pas plus ecarte que les references");
    } else {
        println!("VERDICT : DIVERGENCE imputable au candidat");
        std::process::exit(1);
    }
}

/// Niveau B : agrège les exécutions du serveur en un résultat comparatif.
fn macro_level() {
    let root = repository_root();
    let runs_dir = root.join("benchmarks").join("runs");

    let (result, mut notes) = match macro_bench::aggregate(&runs_dir) {
        Ok(pair) => pair,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };

    // Le commit mesuré vient des exécutions, écrit à la build ; `HEAD` n'est qu'un
    // dernier recours, car il a pu avancer depuis le lancement de la campagne.
    let (commit, dirty) = match &result.measured {
        macro_bench::MeasuredCommit::One { commit, dirty } => (commit.clone(), *dirty),
        macro_bench::MeasuredCommit::Mixed(commits) => {
            notes.push(format!(
                "exécutions de plusieurs commits ({}) : ce résultat n'en décrit aucun",
                commits.join(", ")
            ));
            ("mixed".to_owned(), true)
        }
        macro_bench::MeasuredCommit::Unrecorded => {
            notes.push(
                "commit déduit de HEAD à l'agrégation, qui a pu avancer : les exécutions ne le portent pas"
                    .to_owned(),
            );
            git_state(&root)
        }
    };
    if dirty {
        notes.push(
            "arbre de travail modifié : ce résultat ne décrit aucun commit publiable".to_owned(),
        );
    }
    for (label, configuration) in &result.configurations {
        if !configuration.methodology_compliant {
            notes.push(format!(
                "configuration « {label} » non conforme : {}",
                configuration.compliance_notes.join(" ; ")
            ));
        }
        if configuration.rejected {
            notes.push(format!(
                "configuration « {label} » rejetée : dispersion inter-exécutions au-delà du seuil (PARTIE 21.3, point 7)"
            ));
        }
    }

    let (hardware, coverage) = rfx_core::hw::probe();
    let collected_at = unix_time();

    #[derive(Serialize)]
    struct MacroFile<'a> {
        schema: u32,
        rfx_version: String,
        commit: String,
        dirty: bool,
        level: &'static str,
        collected_at: u64,
        hardware: Hardware,
        #[serde(flatten)]
        result: &'a macro_bench::MacroResult,
        notes: Vec<String>,
    }

    let file = MacroFile {
        schema: RESULT_SCHEMA,
        rfx_version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: commit.clone(),
        dirty,
        level: "macro",
        collected_at,
        hardware: Hardware {
            physical_cores: hardware.physical_cores,
            logical_cores: hardware.logical_cores,
            ram_gb: hardware.mem_total_bytes / (1024 * 1024 * 1024),
            probed: coverage.cores,
        },
        result: &result,
        notes,
    };

    let out_dir = root.join("benchmarks").join("results");
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("impossible de créer {} : {e}", out_dir.display());
        std::process::exit(1);
    }
    let out = out_dir.join(format!("macro-{collected_at}-{}.json", short(&commit)));

    let json = match serde_json::to_string_pretty(&file) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("sérialisation impossible : {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::write(&out, json + "\n") {
        eprintln!("écriture impossible dans {} : {e}", out.display());
        std::process::exit(1);
    }

    println!(
        "{} configuration(s) agrégée(s) dans {}",
        file.result.configurations.len(),
        out.display()
    );
    if file.result.comparisons.is_empty() {
        println!(
            "ATTENTION : aucune comparaison produite — il faut au moins une référence \
             et une variante"
        );
    }
    for comparison in &file.result.comparisons {
        if !comparison.trustworthy {
            println!(
                "ATTENTION : {} contre {} — campagne non conforme ou rejetée ; ce \
                 résultat sert à décider, pas à publier",
                comparison.candidate, comparison.baseline
            );
        }
    }
}

/// T-140 : stabilite du classement des unites les plus couteuses entre deux executions
/// identiques, et cout du profilage releve par chacune (ligne de base, PARTIE 12.4).
///
/// `rfx-bench ranking <execution-1.json> <execution-2.json>`. Code de sortie : `0`
/// stable, `1` instable ou incalculable, `2` fichier illisible.
fn ranking_level() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    if args.len() != 2 {
        eprintln!("usage : rfx-bench ranking <execution-1.json> <execution-2.json>");
        std::process::exit(2);
    }
    let mut lists = Vec::new();
    for path in &args {
        let run: serde_json::Value = match read_json(Path::new(path)) {
            Ok(v) => v,
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(2);
            }
        };
        // Le classement releve en cours de mesure, sondes armees, quand il existe : celui
        // de fin de mesure peut etre vide si le gouverneur a bride juste avant (ADR-036).
        let ranking = &run["rfx"]["ranking"];
        let source = if ranking["entries"].is_array() {
            println!(
                "{path} : classement releve au tick mesure {}",
                ranking["captured_at_measured_tick"]
            );
            ranking
        } else {
            &run["rfx"]["top"]
        };
        let units: Vec<String> = source["entries"]
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .map(|e| {
                        format!(
                            "{} {}",
                            e["owner"].as_str().unwrap_or("?"),
                            e["method"].as_str().unwrap_or("?")
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let baseline = &run["rfx"]["baseline"];
        // `overhead_pct` rapporte le cout au tick median pendant la pause (baseline.rs) :
        // c'est une part du tick, pas une part d'un coeur. Celle-ci se deduit du cout
        // rapporte aux 50 ms d'un tick nominal (H-07).
        let core_pct = baseline["overhead_ns"]
            .as_f64()
            .map(|ns| ns * 100.0 / 50_000_000.0);
        println!(
            "{path} : {} unites classees, MSPT p50 {} ms, cout releve {} ns ({} % du tick, \
             {} % d'un coeur), {}/{} cycles positifs, niveau final {}",
            units.len(),
            run["metrics"]["mspt_p50"],
            baseline["overhead_ns"],
            baseline["overhead_pct"],
            core_pct.map_or_else(|| "?".to_owned(), |p| format!("{p:.2}")),
            baseline["positive_cycles"],
            baseline["cycles"],
            run["rfx"]["profiler_level"]
        );
        lists.push(units);
    }

    let verdict = ranking::compare(&lists[0], &lists[1], ranking::TOP_K);
    for row in &verdict.rows {
        let show = |p: Option<usize>| p.map_or_else(|| "-".to_owned(), |p| p.to_string());
        println!(
            "  {:>3} {:>3}  {}",
            show(row.first),
            show(row.second),
            row.unit
        );
    }
    match verdict.rho {
        Some(rho) => println!(
            "Top {} : {} unites communes, union {}, correlation de rang {rho:.3} (seuil {}) — {}",
            verdict.k,
            verdict.overlap,
            verdict.union,
            verdict.threshold,
            if verdict.stable { "STABLE" } else { "INSTABLE" }
        ),
        None => println!("Correlation incalculable : trop peu d'unites classees"),
    }
    std::process::exit(i32::from(!verdict.stable));
}

/// T-401 : cout de la telemetrie contre R-561 (ADR-034).
///
/// Lit les executions de `benchmarks/runs/t401/` et la part native mesuree par
/// `cargo bench -p rfx-bench --bench tick`. Code de sortie : `0` conforme, `1` non
/// conforme ou campagne insuffisante, `2` donnees absentes.
fn telemetry_level() {
    let root = repository_root();
    let runs_dir = root.join("benchmarks").join("runs").join("t401");
    let native_dir = root
        .join("target")
        .join("criterion")
        .join("tick_window")
        .join("cycle")
        .join("new");

    let native = match measure(&native_dir) {
        Ok(metric) => metric,
        Err(reason) => {
            eprintln!(
                "part native absente ({reason}) : lancer d'abord \
                 `cargo bench -p rfx-bench --bench tick`"
            );
            std::process::exit(2);
        }
    };

    let mut paths: Vec<PathBuf> = match std::fs::read_dir(&runs_dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect(),
        Err(e) => {
            eprintln!("{} illisible : {e}", runs_dir.display());
            std::process::exit(2);
        }
    };
    paths.sort();
    let mut runs = Vec::new();
    let mut unreadable = Vec::new();
    for path in &paths {
        match read_json::<telemetry_cost::RunFile>(path) {
            Ok(run) => runs.push(run),
            Err(reason) => unreadable.push(reason),
        }
    }

    // Borne haute de l'IC : la part native est un majorant, elle le reste.
    let mut verdict = telemetry_cost::judge(&runs, native.ci_upper);
    verdict.notes.extend(unreadable);

    let (commit, dirty) = git_state(&root);
    let collected_at = unix_time();

    #[derive(Serialize)]
    struct TelemetryFile<'a> {
        schema: u32,
        test: &'static str,
        commit: String,
        dirty: bool,
        collected_at: u64,
        native_metric: &'a Metric,
        #[serde(flatten)]
        verdict: &'a telemetry_cost::Verdict,
    }
    let file = TelemetryFile {
        schema: RESULT_SCHEMA,
        test: "T-401",
        commit: commit.clone(),
        dirty,
        collected_at,
        native_metric: &native,
        verdict: &verdict,
    };

    let out_dir = root.join("benchmarks").join("results");
    let out = out_dir.join(format!("telemetry-{collected_at}-{}.json", short(&commit)));
    let written = std::fs::create_dir_all(&out_dir)
        .map_err(|e| e.to_string())
        .and_then(|()| serde_json::to_string_pretty(&file).map_err(|e| e.to_string()))
        .and_then(|json| std::fs::write(&out, json + "\n").map_err(|e| e.to_string()));
    if let Err(e) = written {
        eprintln!("écriture impossible dans {} : {e}", out.display());
        std::process::exit(1);
    }

    println!(
        "T-401 : {} exécution(s), pire rapport {:.5} % du MSPT (seuil {} %), médiane \
         {:.5} % — Java {:.1} ns/tick (médiane), natif {:.1} ns/tick (borne haute), MSPT \
         médian {:.3} ms",
        verdict.runs,
        verdict.worst_ratio_pct,
        verdict.threshold_pct,
        verdict.ratio_pct.median,
        verdict.java_ns_per_tick.median,
        verdict.native_ns_per_tick,
        verdict.mspt_ms.median
    );
    for note in &verdict.notes {
        println!("  note : {note}");
    }
    println!(
        "{} — {}",
        if verdict.conforms {
            "CONFORME"
        } else {
            "NON CONFORME"
        },
        out.display()
    );
    std::process::exit(i32::from(!verdict.conforms));
}

/// Cout d'un graphe d'appel sur des classes reelles (C-07, ADR-052).
///
/// `rfx-bench callgraph <corpus> [repetitions] [racines]` : chaque repetition repart
/// d'une analyse neuve, declare toute la hierarchie puis construit le graphe de chaque
/// racine, comme le fil d'analyse en jeu. Ecrit `benchmarks/results/callgraph-*.json`.
fn callgraph_level() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let Some(path) = args.first() else {
        eprintln!("usage : rfx-bench callgraph <corpus> [repetitions] [racines]");
        std::process::exit(2);
    };
    let repetitions: usize = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(3).max(1);
    let root_count: usize = args
        .get(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(rfx_core::analysis::ROOTS_PER_REFILL);

    let corpus = match callgraph_cost::Corpus::load(Path::new(path)) {
        Ok(corpus) => corpus,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let started = std::time::Instant::now();
    let (hierarchy, unreadable) = corpus.hierarchy();
    let parse_ms = started.elapsed().as_secs_f64() * 1e3;
    let roots = corpus.roots(root_count);
    println!(
        "corpus : {} classes, {} illisibles, en-tetes lus en {parse_ms:.0} ms ; {} racines",
        corpus.classes.len(),
        unreadable,
        roots.len()
    );

    let mut runs = Vec::with_capacity(repetitions);
    for repetition in 0..repetitions {
        let run = callgraph_cost::run(&corpus, &hierarchy, &roots);
        let total: u64 = run.graphs.iter().map(|g| g.total_ns).sum();
        println!(
            "repetition {} : hierarchie declaree en {:.1} ms, {} graphes en {:.1} ms",
            repetition + 1,
            run.declare_ns as f64 / 1e6,
            run.graphs.len(),
            total as f64 / 1e6
        );
        runs.push(run);
    }

    let ms = |ns: u64| ns as f64 / 1e6;
    let all = || runs.iter().flat_map(|run| run.graphs.iter());
    let total_ms: Vec<f64> = all().map(|g| ms(g.total_ns)).collect();
    let step_ms: Vec<f64> = all().map(|g| ms(g.step_ns)).collect();
    let provide_ms: Vec<f64> = all().map(|g| ms(g.provide_ns)).collect();
    let declare_ms: Vec<f64> = runs.iter().map(|run| ms(run.declare_ns)).collect();

    println!();
    println!(
        "{:<70} {:>9} {:>9} {:>9} {:>5} {:>6} {:>6} {:>5} {:>5}",
        "racine (premiere repetition)",
        "total ms",
        "pas ms",
        "lect. ms",
        "tours",
        "noeuds",
        "fournies",
        "res.",
        "non r."
    );
    for graph in &runs[0].graphs {
        println!(
            "{:<70} {:>9.1} {:>9.1} {:>9.1} {:>5} {:>6} {:>6} {:>5} {:>5}{}",
            graph.root.chars().take(70).collect::<String>(),
            ms(graph.total_ns),
            ms(graph.step_ns),
            ms(graph.provide_ns),
            graph.rounds,
            graph.nodes,
            graph.provided,
            graph.resolved_calls,
            graph.unresolved_calls,
            if graph.truncated { " tronque" } else { "" }
        );
    }

    #[derive(Serialize)]
    struct CallGraphFile<'a> {
        schema: u32,
        benchmark: &'static str,
        commit: String,
        dirty: bool,
        collected_at: u64,
        corpus_classes: usize,
        corpus_unreadable: usize,
        roots: usize,
        repetitions: usize,
        graph_total_ms: callgraph_cost::Distribution,
        graph_step_ms: callgraph_cost::Distribution,
        graph_provide_ms: callgraph_cost::Distribution,
        hierarchy_declare_ms: callgraph_cost::Distribution,
        runs: &'a [callgraph_cost::Repetition],
    }
    let root = repository_root();
    let (commit, dirty) = git_state(&root);
    let collected_at = unix_time();
    let file = CallGraphFile {
        schema: RESULT_SCHEMA,
        benchmark: "callgraph",
        commit: commit.clone(),
        dirty,
        collected_at,
        corpus_classes: corpus.classes.len(),
        corpus_unreadable: unreadable,
        roots: roots.len(),
        repetitions,
        graph_total_ms: callgraph_cost::Distribution::of(&total_ms),
        graph_step_ms: callgraph_cost::Distribution::of(&step_ms),
        graph_provide_ms: callgraph_cost::Distribution::of(&provide_ms),
        hierarchy_declare_ms: callgraph_cost::Distribution::of(&declare_ms),
        runs: &runs,
    };
    let out_dir = root.join("benchmarks").join("results");
    let out = out_dir.join(format!("callgraph-{collected_at}-{}.json", short(&commit)));
    let written = std::fs::create_dir_all(&out_dir)
        .map_err(|e| e.to_string())
        .and_then(|()| serde_json::to_string_pretty(&file).map_err(|e| e.to_string()))
        .and_then(|json| std::fs::write(&out, json + "\n").map_err(|e| e.to_string()));
    if let Err(e) = written {
        eprintln!("écriture impossible dans {} : {e}", out.display());
        std::process::exit(1);
    }
    let d = &file.graph_total_ms;
    println!();
    println!(
        "graphe : mediane {:.1} ms [IC95 {:.1} ; {:.1}], IQR {:.1} ms, p90 {:.1} ms, max \
         {:.1} ms sur {} graphes — pas {:.1} ms, lecture {:.1} ms (medianes)",
        d.median,
        d.ci_lower,
        d.ci_upper,
        d.iqr,
        d.p90,
        d.max,
        d.samples,
        file.graph_step_ms.median,
        file.graph_provide_ms.median
    );
    println!(
        "{}{}",
        out.display(),
        if dirty { " (arbre modifie)" } else { "" }
    );
}

/// Decodeur d'instructions de C-11 sur un corpus reel (ADR-055).
///
/// `rfx-bench insn <corpus>` : decode chaque methode et rejoue sa pile contre le
/// `max_stack` du compilateur. Ecrit `benchmarks/results/insn-*.json`. Code de sortie :
/// `0` aucun ecart qui trahisse une erreur du decodeur, `1` sinon, `2` entree invalide.
fn insn_level() {
    let Some(path) = std::env::args().nth(2) else {
        eprintln!("usage : rfx-bench insn <corpus>");
        std::process::exit(2);
    };
    let corpus = match callgraph_cost::Corpus::load(Path::new(&path)) {
        Ok(corpus) => corpus,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let report = insn_corpus::run(&corpus);

    #[derive(Serialize)]
    struct InsnFile<'a> {
        schema: u32,
        benchmark: &'static str,
        commit: String,
        dirty: bool,
        collected_at: u64,
        sound: bool,
        report: &'a insn_corpus::Report,
    }
    let root = repository_root();
    let (commit, dirty) = git_state(&root);
    let collected_at = unix_time();
    let file = InsnFile {
        schema: RESULT_SCHEMA,
        benchmark: "insn",
        commit: commit.clone(),
        dirty,
        collected_at,
        sound: report.sound(),
        report: &report,
    };
    let out_dir = root.join("benchmarks").join("results");
    let out = out_dir.join(format!("insn-{collected_at}-{}.json", short(&commit)));
    let written = std::fs::create_dir_all(&out_dir)
        .map_err(|e| e.to_string())
        .and_then(|()| serde_json::to_string_pretty(&file).map_err(|e| e.to_string()))
        .and_then(|json| std::fs::write(&out, json + "\n").map_err(|e| e.to_string()));
    if let Err(e) = written {
        eprintln!("écriture impossible dans {} : {e}", out.display());
        std::process::exit(1);
    }
    println!(
        "{} classes ({} illisibles), {} methodes avec code",
        report.classes, report.unreadable_classes, report.methods
    );
    println!(
        "rejouees : {} — hauteur egale {}, inferieure {}, SUPERIEURE {}",
        report.replayed, report.depth_equal, report.depth_below, report.depth_above
    );
    println!(
        "jsr/ret : {} ; non decodables : {} ; rejeu impossible : {} ; locales hors bornes : {}",
        report.subroutines, report.decode_errors, report.replay_errors, report.locals_out_of_range
    );
    for (category, samples) in &report.samples {
        println!("[{category}]");
        for sample in samples {
            println!("  {sample}");
        }
    }
    println!(
        "{}{}",
        out.display(),
        if dirty { " (arbre modifie)" } else { "" }
    );
    if !report.sound() {
        std::process::exit(1);
    }
}

/// Analyse intraprocedurale de C-11 sur un corpus reel (ADR-055).
///
/// `rfx-bench dataflow <corpus> [max_cells] [max_visites_par_bloc]` : analyse chaque
/// methode sous ce budget (illimite par defaut, pour le mesurer) ; rapporte les
/// methodes jugees incoherentes et la distribution du travail. Ecrit
/// `benchmarks/results/dataflow-*.json`. Code de sortie : `0` aucune methode
/// incoherente, `1` sinon, `2` entree invalide.
fn dataflow_level() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let Some(path) = args.first() else {
        eprintln!("usage : rfx-bench dataflow <corpus> [max_cells] [max_visites_par_bloc]");
        std::process::exit(2);
    };
    let limits = rfx_analyzer::dataflow::DataflowLimits {
        max_cells: args
            .get(1)
            .and_then(|v| v.parse().ok())
            .unwrap_or(usize::MAX),
        max_visits_per_block: args.get(2).and_then(|v| v.parse().ok()).unwrap_or(u32::MAX),
    };
    let corpus = match callgraph_cost::Corpus::load(Path::new(path)) {
        Ok(corpus) => corpus,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let report = dataflow_corpus::run(&corpus, &limits);
    let roots =
        callgraph_acceptance::reference_methods(&corpus, callgraph_acceptance::REFERENCE_METHODS);
    let workloads = dataflow_corpus::workloads(&corpus, &roots, &limits);

    #[derive(Serialize)]
    struct DataflowFile<'a> {
        schema: u32,
        benchmark: &'static str,
        commit: String,
        dirty: bool,
        collected_at: u64,
        max_cells: Option<usize>,
        max_visits_per_block: Option<u32>,
        report: &'a dataflow_corpus::Report,
        workloads: &'a dataflow_corpus::WorkloadReport,
    }
    let root = repository_root();
    let (commit, dirty) = git_state(&root);
    let collected_at = unix_time();
    let file = DataflowFile {
        schema: RESULT_SCHEMA,
        benchmark: "dataflow",
        commit: commit.clone(),
        dirty,
        collected_at,
        max_cells: (limits.max_cells != usize::MAX).then_some(limits.max_cells),
        max_visits_per_block: (limits.max_visits_per_block != u32::MAX)
            .then_some(limits.max_visits_per_block),
        report: &report,
        workloads: &workloads,
    };
    let out_dir = root.join("benchmarks").join("results");
    let out = out_dir.join(format!("dataflow-{collected_at}-{}.json", short(&commit)));
    let written = std::fs::create_dir_all(&out_dir)
        .map_err(|e| e.to_string())
        .and_then(|()| serde_json::to_string_pretty(&file).map_err(|e| e.to_string()))
        .and_then(|json| {
            std::fs::write(
                &out,
                json + "
",
            )
            .map_err(|e| e.to_string())
        });
    if let Err(e) = written {
        eprintln!("écriture impossible dans {} : {e}", out.display());
        std::process::exit(1);
    }
    println!(
        "{} classes ({} illisibles), {} methodes avec code, analysees en {:.0} ms",
        report.classes, report.unreadable_classes, report.methods, report.total_ms
    );
    println!(
        "analysees : {} ; bytecode : {} ; INCOHERENTES : {} ; hors budget : {}",
        report.analysed, report.bytecode, report.incoherent, report.budget
    );
    println!("bornes de sources atteintes : {}", report.widened_methods);
    let q = |name: &str, q: &dataflow_corpus::Quantiles| {
        println!(
            "{name:<24} p50 {:>10.1}  p99 {:>10.1}  p99.9 {:>10.1}  max {:>12.1}",
            q.p50, q.p99, q.p999, q.max
        );
    };
    q("blocs", &report.blocks);
    q("emplacements d'etat", &report.cells);
    q("passages max par bloc", &report.max_block_visits);
    q("duree (us)", &report.micros);
    println!("precision des ecritures : {:?}", report.write_precision);
    println!(
        "  methodes sans appel : {:?}",
        report.write_precision_without_calls
    );
    println!("domaines ecrits : {:?}", report.write_domains);
    println!("ancres absentes : {:?}", report.missing_anchors);
    println!();
    println!(
        "unites de travail : {} methodes de reference, graphes construits comme en jeu",
        workloads.roots
    );
    println!(
        "  precision des ecritures : {:?}",
        workloads.write_precision
    );
    println!("  domaines ecrits : {:?}", workloads.write_domains);
    println!("  causes d'inconnu : {:?}", workloads.unknown_causes);
    println!("  aretes non resolues : {:?}", workloads.unresolved_edges);
    let mut sites: Vec<(&String, &u64)> = workloads.unresolved_sites.iter().collect();
    sites.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    println!("  sites non resolus (raison | receveur | code), les plus nombreux :");
    for (key, count) in sites.iter().take(15) {
        println!("    {count:>6}  {key}");
    }
    q("  methodes analysees", &workloads.analysed_methods);
    q("  effets (ms)", &workloads.effects_ms);
    for (category, samples) in &report.samples {
        println!("[{category}]");
        for sample in samples {
            println!("  {sample}");
        }
    }
    println!(
        "{}{}",
        out.display(),
        if dirty { " (arbre modifie)" } else { "" }
    );
    if report.incoherent > 0 {
        std::process::exit(1);
    }
}

/// Coût par point du noyau `ImprovedNoise` en Rust (ADR-082).
///
/// `rfx-bench climate <fichier>` : la recherche de biome du noyau sur l'arbre et les requêtes
/// écrits par `ReferenceClimateTree.java overworld`, qui chronomètre le jeu sur la même suite.
/// Vérifie d'abord que les réponses sont celles du jeu. Hors traversée JNI.
fn climate_level() {
    let Some(path) = std::env::args().nth(2) else {
        eprintln!("usage : rfx-bench climate <fichier de ReferenceClimateTree overworld>");
        std::process::exit(2);
    };
    let (tree, points, expected) = match climate_file::load(Path::new(&path)) {
        Ok(loaded) => loaded,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let mut out = vec![0; points.len()];
    let mut per_query = Vec::new();
    for _ in 0..25 {
        let mut last = None;
        let start = std::time::Instant::now();
        tree.search_batch(&points, &mut last, &mut out);
        std::hint::black_box(&out);
        per_query.push(start.elapsed().as_secs_f64() * 1e9 / points.len() as f64);
    }
    // La première passe part sans feuille précédente, comme le premier passage du jeu.
    if out != expected {
        eprintln!("les réponses du noyau diffèrent de celles du jeu : mesure sans objet");
        std::process::exit(1);
    }
    let mut warm = per_query[10..].to_vec();
    warm.sort_by(f64::total_cmp);
    println!(
        "rust : {:.1} ns/requête (min), {:.1} (médiane), {:.1} (max) sur {} lots de {} requêtes",
        warm[0],
        warm[warm.len() / 2],
        warm[warm.len() - 1],
        warm.len(),
        points.len()
    );
}

/// `rfx-bench kernels` : même distribution de points que `TimeImprovedNoise.java`, qui mesure
/// le bruit réel du jeu sur la JVM ; les deux chiffres se lisent côte à côte, sur la même
/// machine. Hors traversée JNI : seulement le calcul.
fn kernels_level() {
    let mut table = [0_u8; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        *slot = i as u8;
    }
    // Permutation quelconque mais fixe : le coût ne depend pas de la graine.
    let mut state = 12_345_u64;
    for i in (1..256).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        table.swap(i, (state >> 33) as usize % (i + 1));
    }
    let noise = rfx_kernels::improved_noise::ImprovedNoise::new(table, [11.5, 97.25, 203.125]);
    let n = 1_usize << 18;
    let mut xs = vec![0.0; n];
    let mut ys = vec![0.0; n];
    let mut zs = vec![0.0; n];
    for i in 0..n {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        xs[i] = (state >> 11) as f64 / (1_u64 << 53) as f64 * 64.0;
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ys[i] = (state >> 11) as f64 / (1_u64 << 53) as f64 * 64.0;
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        zs[i] = (state >> 11) as f64 / (1_u64 << 53) as f64 * 64.0;
    }
    let mut out = vec![0.0; n];
    let mut per_point = Vec::new();
    for _ in 0..25 {
        let start = std::time::Instant::now();
        let _ = noise.noise_batch(&xs, &ys, &zs, 0.0, 0.0, &mut out);
        std::hint::black_box(&out);
        per_point.push(start.elapsed().as_secs_f64() * 1e9 / n as f64);
    }
    let mut warm = per_point[10..].to_vec();
    warm.sort_by(f64::total_cmp);
    println!(
        "rust : {:.1} ns/point (min), {:.1} (mediane), {:.1} (max) sur {} lots de {} points",
        warm[0],
        warm[warm.len() / 2],
        warm[warm.len() - 1],
        warm.len(),
        n
    );
}

/// Monde fermé contre monde ouvert sur des racines de tick serveur (ADR-077).
///
/// `rfx-bench openworld <corpus> [racines]` : memes racines, deux analyses ; la
/// difference est ce que coute la prudence du monde ouvert. Sortie texte.
fn openworld_level() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let Some(path) = args.first() else {
        eprintln!("usage : rfx-bench openworld <corpus> [racines]");
        std::process::exit(2);
    };
    let count: usize = args
        .get(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
        .max(1);
    let corpus = match callgraph_cost::Corpus::load(Path::new(path)) {
        Ok(corpus) => corpus,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let (hierarchy, _) = corpus.hierarchy();
    let roots = corpus.server_roots(count);
    println!(
        "corpus : {} classes ; {} racines de tick serveur",
        corpus.classes.len(),
        roots.len()
    );
    let mut open_hierarchy = hierarchy.clone();
    open_hierarchy.push(rfx_model::HierarchyEntry(
        rfx_model::OPEN_WORLD_MARKER.to_owned(),
        String::new(),
        0,
    ));
    let closed = callgraph_cost::run(&corpus, &hierarchy, &roots);
    let open = callgraph_cost::run(&corpus, &open_hierarchy, &roots);
    for (world, rep) in [("ferme", &closed), ("ouvert", &open)] {
        let resolved: u64 = rep.graphs.iter().map(|g| u64::from(g.resolved_calls)).sum();
        let unresolved: u64 = rep
            .graphs
            .iter()
            .map(|g| u64::from(g.unresolved_calls))
            .sum();
        let total = (resolved + unresolved).max(1);
        let clean = rep
            .graphs
            .iter()
            .filter(|g| g.unresolved_calls == 0)
            .count();
        let mostly = rep
            .graphs
            .iter()
            .filter(|g| {
                let t = u64::from(g.resolved_calls) + u64::from(g.unresolved_calls);
                t > 0 && u64::from(g.unresolved_calls) * 10 <= t
            })
            .count();
        let truncated = rep.graphs.iter().filter(|g| g.truncated).count();
        let nodes: u64 = rep.graphs.iter().map(|g| u64::from(g.nodes)).sum();
        println!(
            "monde {world:<6} : {} graphes, {nodes} noeuds ; resolus {resolved} / non resolus \
             {unresolved} ({:.1} % non resolus) ; graphes sans non resolu {clean} ; au plus 10 % \
             non resolus {mostly} ; tronques {truncated}",
            rep.graphs.len(),
            100.0 * unresolved as f64 / total as f64
        );
    }
    println!(
        "\n{:<64} {:>14} {:>14}",
        "racine", "ferme (r/nr)", "ouvert (r/nr)"
    );
    for (c, o) in closed.graphs.iter().zip(&open.graphs).take(20) {
        println!(
            "{:<64} {:>14} {:>14}",
            c.root,
            format!("{}/{}", c.resolved_calls, c.unresolved_calls),
            format!("{}/{}", o.resolved_calls, o.unresolved_calls)
        );
    }
}

/// Diagnostic de fermeture des interfaces (ADR-051, ADR-055).
///
/// `rfx-bench interfaces <corpus>` : sites « interface ouverte » des graphes des
/// methodes de reference, par nombre d'implementations connues, et appelants de la
/// definition de classes cachees. Sortie texte, sans fichier de resultat : outil de
/// decision.
fn interfaces_level() {
    let Some(path) = std::env::args().nth(2) else {
        eprintln!("usage : rfx-bench interfaces <corpus>");
        std::process::exit(2);
    };
    let corpus = match callgraph_cost::Corpus::load(Path::new(&path)) {
        Ok(corpus) => corpus,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let roots =
        callgraph_acceptance::reference_methods(&corpus, callgraph_acceptance::REFERENCE_METHODS);
    let report = interface_closure::run(&corpus, &roots);
    println!(
        "sites interface ouverte, par implementations connues (classes + lambdas) : {:?}",
        report.open_sites
    );
    println!(
        "interfaces implementees par au moins une lambda : {}",
        report.lambda_interfaces
    );
    println!("definitions de classes cachees ou generees, par paquet :");
    for (package, (count, example)) in &report.definers {
        println!("  {count:>4}  {package}  (ex. {example})");
    }
}

/// Acceptance de C-07, moitie native (ADR-053).
///
/// `rfx-bench callgraph-acceptance <corpus> <sites.tsv>` : construit le graphe des 200
/// methodes de reference, ecrit le taux de resolution et la liste des sites resolus,
/// que `benchmarks/CallGraphOracle.java` confronte ensuite a la JVM.
fn callgraph_acceptance_level() {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let (Some(corpus_path), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!("usage : rfx-bench callgraph-acceptance <corpus> <sites.tsv>");
        std::process::exit(2);
    };
    let corpus = match callgraph_cost::Corpus::load(Path::new(corpus_path)) {
        Ok(corpus) => corpus,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    let roots =
        callgraph_acceptance::reference_methods(&corpus, callgraph_acceptance::REFERENCE_METHODS);
    let started = std::time::Instant::now();
    let (report, lines) = callgraph_acceptance::run(&corpus, &roots);
    let elapsed = started.elapsed().as_secs_f64();
    let roots_text: String = roots
        .iter()
        .map(|r| {
            format!(
                "{r}
"
            )
        })
        .collect();
    let written = std::fs::write(out, &lines)
        .and_then(|()| std::fs::write(format!("{out}.roots"), roots_text))
        .and_then(|()| {
            std::fs::write(
                format!("{out}.report.json"),
                serde_json::to_string_pretty(&report).unwrap_or_default()
                    + "
",
            )
        });
    if let Err(e) = written {
        eprintln!("écriture impossible dans {out} : {e}");
        std::process::exit(1);
    }
    let pct = |a: u64, b: u64| {
        if b == 0 {
            0.0
        } else {
            a as f64 * 100.0 / b as f64
        }
    };
    println!(
        "{} methodes de reference, graphes construits en {elapsed:.1} s",
        report.methods
    );
    println!(
        "sites des methodes de reference : {} resolus sur {} ({:.1} %)",
        report.reference_resolved,
        report.reference_sites,
        pct(report.reference_resolved, report.reference_sites)
    );
    println!(
        "sites de tous les graphes : {} resolus sur {} ({:.1} %) ; {} graphes tronques",
        report.graph_resolved,
        report.graph_sites,
        pct(report.graph_resolved, report.graph_sites),
        report.truncated_graphs
    );
    println!(
        "non resolus (methodes de reference) : {:?}",
        report.reference_unresolved_by_reason
    );
    println!(
        "{} sites resolus ecrits pour l'oracle dans {out} ; {} non decrits",
        report.oracle_lines, report.undescribed
    );
}

/// Niveau A : collecte les micro-benchmarks de criterion.
fn micro() {
    let root = repository_root();
    let criterion_dir = root.join("target").join("criterion");
    if !criterion_dir.is_dir() {
        eprintln!(
            "aucune mesure sous {} — lancer d'abord `cargo bench -p rfx-bench`",
            criterion_dir.display()
        );
        std::process::exit(2);
    }

    let mut metrics = BTreeMap::new();
    let mut notes = Vec::new();
    collect(&criterion_dir, &criterion_dir, &mut metrics, &mut notes);

    if metrics.is_empty() {
        eprintln!(
            "aucun benchmark exploitable trouvé sous {}",
            criterion_dir.display()
        );
        std::process::exit(2);
    }

    let (hardware, coverage) = rfx_core::hw::probe();
    let (commit, dirty) = git_state(&root);
    if dirty {
        notes.push(
            "arbre de travail modifié : ce résultat ne décrit aucun commit publiable".to_owned(),
        );
    }
    notes.push(
        "niveau micro : ne mesure pas l'overhead en jeu, qui relève du niveau B \
         (PARTIE 21.2)"
            .to_owned(),
    );

    let result = BenchmarkResult {
        schema: RESULT_SCHEMA,
        rfx_version: env!("CARGO_PKG_VERSION").to_owned(),
        commit,
        dirty,
        level: "micro",
        collected_at: unix_time(),
        hardware: Hardware {
            physical_cores: hardware.physical_cores,
            logical_cores: hardware.logical_cores,
            ram_gb: hardware.mem_total_bytes / (1024 * 1024 * 1024),
            probed: coverage.cores,
        },
        metrics,
        notes,
    };

    let out_dir = root.join("benchmarks").join("results");
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("impossible de créer {} : {e}", out_dir.display());
        std::process::exit(1);
    }
    let out = out_dir.join(format!(
        "micro-{}-{}.json",
        result.collected_at,
        short(&result.commit)
    ));

    let json = match serde_json::to_string_pretty(&result) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("sérialisation impossible : {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::write(&out, json + "\n") {
        eprintln!("écriture impossible dans {} : {e}", out.display());
        std::process::exit(1);
    }

    println!(
        "{} mesures écrites dans {}",
        result.metrics.len(),
        out.display()
    );
}

/// Parcourt l'arborescence de criterion et retient chaque benchmark exploitable.
fn collect(
    root: &Path,
    dir: &Path,
    metrics: &mut BTreeMap<String, Metric>,
    notes: &mut Vec<String>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.file_name().is_some_and(|n| n == "new") {
            match measure(&path) {
                Ok(metric) => {
                    let id = benchmark_id(root, &path);
                    metrics.insert(id, metric);
                }
                Err(reason) => notes.push(format!("{} ignoré : {reason}", path.display())),
            }
            continue;
        }
        // `base` et `change` sont les comparaisons de criterion, pas des mesures.
        if path
            .file_name()
            .is_some_and(|n| n == "base" || n == "change")
        {
            continue;
        }
        collect(root, &path, metrics, notes);
    }
}

/// Identifiant lisible d'un benchmark : son chemin relatif, sans le suffixe `new`.
fn benchmark_id(root: &Path, new_dir: &Path) -> String {
    new_dir
        .parent()
        .and_then(|p| p.strip_prefix(root).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| new_dir.to_string_lossy().into_owned())
}

/// Construit la mesure d'un benchmark depuis les fichiers de criterion.
fn measure(new_dir: &Path) -> Result<Metric, String> {
    let sample: Sample = read_json(&new_dir.join("sample.json"))?;
    let estimates: Estimates = read_json(&new_dir.join("estimates.json"))?;

    if sample.iters.len() != sample.times.len() || sample.iters.is_empty() {
        return Err("échantillons incohérents".to_owned());
    }

    // Temps par iteration : criterion mesure des lots, pas des appels isolés.
    let mut per_iter: Vec<f64> = sample
        .iters
        .iter()
        .zip(sample.times.iter())
        .filter(|(iters, _)| **iters > 0.0)
        .map(|(iters, total)| total / iters)
        .collect();
    if per_iter.is_empty() {
        return Err("aucun échantillon exploitable".to_owned());
    }
    per_iter.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let median = quantile(&per_iter, 0.50);
    let iqr = quantile(&per_iter, 0.75) - quantile(&per_iter, 0.25);

    Ok(Metric {
        median,
        iqr,
        ci_lower: estimates.median.confidence_interval.lower_bound,
        ci_upper: estimates.median.confidence_interval.upper_bound,
        confidence_level: CONFIDENCE_LEVEL,
        samples: per_iter.len(),
        unit: "ns",
    })
}

/// Quantile par interpolation linéaire sur un échantillon déjà trié.
pub(crate) fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let position = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let low = position.floor() as usize;
    let high = position.ceil() as usize;
    if low == high {
        return sorted[low];
    }
    let weight = position - (low as f64);
    sorted[low] * (1.0 - weight) + sorted[high] * weight
}

/// Lit et décode un fichier JSON.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{} illisible : {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{} indécodable : {e}", path.display()))
}

/// Racine du dépôt : le répertoire du crate, remonté de deux niveaux.
fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Commit courant et propreté de l'arbre de travail.
///
/// Un résultat qui ne cite pas son commit ne prouve rien (PARTIE 21.3, point 9), et un
/// résultat mesuré sur un arbre modifié ne décrit aucun état publiable — les deux sont
/// donc rapportés, jamais devinés.
fn git_state(root: &Path) -> (String, bool) {
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());

    let dirty = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| !o.stdout.is_empty())
        .unwrap_or(true);

    (commit, dirty)
}

/// Sept premiers caractères d'un identifiant de commit.
fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}

/// Horodatage Unix, en secondes.
fn unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_interpolate_between_samples() {
        let sorted = [10.0, 20.0, 30.0, 40.0];
        assert!((quantile(&sorted, 0.0) - 10.0).abs() < f64::EPSILON);
        assert!((quantile(&sorted, 1.0) - 40.0).abs() < f64::EPSILON);
        assert!((quantile(&sorted, 0.5) - 25.0).abs() < f64::EPSILON);
    }

    #[test]
    fn the_interquartile_range_measures_dispersion() {
        let tight = [100.0, 101.0, 102.0, 103.0, 104.0];
        let spread = [10.0, 60.0, 100.0, 140.0, 190.0];
        let iqr = |s: &[f64]| quantile(s, 0.75) - quantile(s, 0.25);
        assert!(iqr(&tight) < iqr(&spread));
    }

    #[test]
    fn a_single_sample_has_no_dispersion() {
        assert!((quantile(&[42.0], 0.25) - 42.0).abs() < f64::EPSILON);
        assert!((quantile(&[42.0], 0.75) - 42.0).abs() < f64::EPSILON);
    }

    #[test]
    fn an_empty_sample_never_panics() {
        assert!((quantile(&[], 0.5) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_short_commit_is_never_cut_mid_string() {
        assert_eq!(short("abcdef1234"), "abcdef1");
        assert_eq!(short("abc"), "abc");
        assert_eq!(short("unknown"), "unknown");
    }
}
