//! Blob de statut publie par le runtime natif vers Java.
//!
//! Composants : C-27 (etat du runtime), C-45 (couverture de sonde), C-34/C-35 pour
//! l'exposition. Consommateur : `/rfx status` (C-38).

use serde::{Deserialize, Serialize};

use crate::{HardwareClass, Maturity};

/// Champs de [`HardwareClass`] reellement mesures sur cette plateforme.
///
/// Publiee a cote de la classe materielle pour qu'un `0` ne puisse jamais etre
/// confondu avec une mesure (voir la convention documentee sur [`HardwareClass`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeCoverage {
    /// Le nombre de coeurs physiques et logiques a ete mesure.
    pub cores: bool,
    /// La topologie des coeurs a ete determinee.
    pub topology: bool,
    /// La taille du cache L3 a ete mesuree.
    pub l3: bool,
    /// Le nombre de noeuds NUMA a ete mesure.
    pub numa: bool,
    /// Les capacites SIMD ont ete detectees.
    pub simd: bool,
    /// La memoire physique totale a ete mesuree.
    pub mem_total: bool,
    /// Le cout d'un aller-retour FFI a ete mesure.
    pub ffi_call: bool,
    /// Le debit de transfert Java vers natif a ete mesure.
    pub ffi_transfer: bool,
}

/// Compteurs de la fenetre de tick (IF-02), publies vers Java.
///
/// Definis ici plutot que dans `rfx-core` parce que `rfx-model` est la couche la plus
/// basse : le sens des dependances interdit l'inverse (INV-13).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickStatus {
    /// Ticks ouverts depuis le demarrage.
    pub ticks: u64,
    /// Ticks fermes implicitement faute de `tick_end` (R-706).
    pub unbalanced: u64,
    /// Transitions de phase refusees car non conformes a SM-04.
    pub invalid_transitions: u64,
    /// Hooks ayant depasse la deadline (R-707).
    pub hook_budget_exceeded: u64,
    /// Depassements de `rfx_tick_begin`. Absent d'un blob ancien : zero.
    #[serde(default)]
    pub hook_exceeded_begin: u64,
    /// Depassements de `rfx_phase`. Absent d'un blob ancien : zero.
    #[serde(default)]
    pub hook_exceeded_phase: u64,
    /// Depassements de `rfx_tick_end`. Absent d'un blob ancien : zero.
    #[serde(default)]
    pub hook_exceeded_end: u64,
    /// Depassements dus a la seule attente du verrou. Absent d'un blob ancien : zero.
    #[serde(default)]
    pub hook_exceeded_by_wait: u64,
    /// Depassements du travail seul dont le fil a calcule au moins la moitie.
    #[serde(default)]
    pub work_overrun_on_cpu: u64,
    /// Depassements du travail seul passes pour plus de moitie hors du processeur.
    #[serde(default)]
    pub work_overrun_off_cpu: u64,
    /// Les memes, selon ce qui tenait le verrou a l'arrivee du fil de jeu (`free` : rien).
    #[serde(default)]
    pub wait_exceeded_holders: std::collections::BTreeMap<String, u64>,
    /// Prises du verrou plus longues que le budget d'une accroche, par famille d'appels.
    #[serde(default)]
    pub long_lock_holds: std::collections::BTreeMap<String, u64>,
    /// Plus longue prise du verrou par famille d'appels, en nanosecondes.
    #[serde(default)]
    pub worst_lock_hold_ns: std::collections::BTreeMap<String, u64>,
    /// Unites relues par la cloture de tick, sur tous les ticks.
    #[serde(default)]
    pub end_units_total: u64,
    /// Unites relues par les clotures qui ont depasse leur deadline.
    #[serde(default)]
    pub end_overrun_units: u64,
    /// Depassements de cloture pendant lesquels toutes les unites ont ete revues.
    #[serde(default)]
    pub end_overrun_full_reviews: u64,
    /// Duree cumulee de `rfx_tick_end`, attente comprise, sur tous les ticks.
    #[serde(default)]
    pub end_ns_total: u64,
    /// Part de la consolidation des mesures dans les clotures, sur tous les ticks.
    #[serde(default)]
    pub end_consolidate_ns_total: u64,
    /// Part de l'ajustement des niveaux de sonde, sur tous les ticks.
    #[serde(default)]
    pub end_adapt_ns_total: u64,
    /// Duree cumulee des clotures qui ont depasse leur deadline.
    #[serde(default)]
    pub end_overrun_ns: u64,
    /// Part de la consolidation dans ces clotures en depassement.
    #[serde(default)]
    pub end_overrun_consolidate_ns: u64,
    /// Part de l'ajustement des niveaux dans ces clotures en depassement.
    #[serde(default)]
    pub end_overrun_adapt_ns: u64,
    /// Pire duree d'accroche observee, en nanosecondes. Absent d'un blob ancien : zero.
    #[serde(default)]
    pub worst_hook_ns: u64,
    /// Accroche de la pire duree : `begin`, `phase`, `end`, ou vide avant la premiere
    /// mesure.
    #[serde(default)]
    pub worst_hook: String,
    /// Duree de la derniere fenetre fermee, en nanosecondes.
    pub last_window_ns: u64,
}

/// Compteurs du flux de profilage (IF-03) et de la memoire native (C-31).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeStatus {
    /// Enregistrements de sonde consommes depuis le demarrage.
    pub records_consumed: u64,
    /// Enregistrements perdus par saturation des tampons (R-709).
    pub records_lost: u64,
    /// Octets natifs actuellement reserves, tous pools confondus (R-534).
    pub native_bytes: u64,
    /// Plafond de memoire native, en octets (R-533).
    pub native_limit_bytes: u64,
}

/// Compteurs du profiler (C-05), publies vers Java.
///
/// Toutes les valeurs sont entieres : le lecteur CBOR de Java ne decode
/// volontairement aucun flottant, ce qui lui evite un pan entier de la specification
/// CBOR pour un blob de statut. Les fractions traversent donc en centiemes de
/// pourcent — `250` se lit « 2,50 % ».
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProfilerStatus {
    /// Etat courant du profiler : `OFF`, `LIGHT`, `NORMAL`, `DEEP` ou `THROTTLED`.
    pub level: String,
    /// Unites de travail suivies (`rfx.profiler.workloads_tracked`).
    pub workloads_tracked: u64,
    /// Identifiants de sonde attribues, evinces compris.
    pub probes_allocated: u64,
    /// Cout du profilage en centiemes de pourcent d'un cœur
    /// (`rfx.profiler.overhead_pct`).
    pub overhead_pct_x100: u64,
    /// Cout du profilage en centiemes de pourcent du temps de tick.
    pub mspt_pct_x100: u64,
    /// Enregistrements agreges depuis le demarrage.
    pub records_ingested: u64,
    /// Enregistrements portant un identifiant de sonde inconnu.
    pub records_unknown: u64,
    /// Enregistrements reconnus mais non interpretes : evenements Forge (C-06) et
    /// natures inconnues, conserves au compteur plutot que devines.
    pub records_ignored: u64,
    /// Echantillons de pile agreges (`rfx.profiler.samples`).
    pub samples_ingested: u64,
    /// Unites de travail evincees du profiler (`rfx.profiler.evictions`, R-321).
    pub evictions: u64,
    /// Collisions de `WorkId` signalees (`E-2101`, R-202).
    pub collisions: u64,
    /// Sorties de duree nulle : horloge non monotone ou trop grossiere (FM-12).
    pub zero_duration_exits: u64,
    /// Changements de profondeur decides par l'auto-mesure.
    pub level_changes: u64,
    /// Mesures de ligne de base abouties (PARTIE 12.4). Zero signifie « pas encore
    /// mesure » : les champs qui suivent sont alors sans signification.
    pub baseline_measurements: u64,
    /// Cout de RUSTFORGE-X mesure par mise en pause, en nanosecondes par tick.
    pub baseline_overhead_ns: u64,
    /// Le meme cout, en centiemes de pourcent de la duree d'un tick sans profilage.
    pub baseline_overhead_pct_x100: u64,
    /// Cycles appaires agreges dans la derniere mesure de ligne de base.
    pub baseline_cycles: u64,
    /// Plus petite difference par cycle de la derniere mesure, signee, en nanosecondes.
    ///
    /// Publiee avec `baseline_delta_max_ns` et `baseline_positive_cycles` : une mediane
    /// seule ne dit pas si elle resume un signal ou du bruit.
    pub baseline_delta_min_ns: i64,
    /// Plus grande difference par cycle de la derniere mesure, signee, en nanosecondes.
    pub baseline_delta_max_ns: i64,
    /// Cycles a difference strictement positive dans la derniere mesure.
    ///
    /// Le profilage ne peut pas rendre un tick plus rapide : sur un signal reel, la
    /// quasi-totalite des cycles doit etre positive. Une proportion proche de la moitie
    /// signale que le bruit domine.
    pub baseline_positive_cycles: u64,
    /// Tick auquel la derniere mesure de ligne de base s'est achevee.
    pub baseline_tick: u64,
    /// Ticks restants avant la prochaine pause de mesure.
    pub baseline_ticks_until_pause: u64,
    /// Enregistrements ecartes parce qu'arrives pendant une pause de mesure.
    pub records_dropped_paused: u64,
    /// Duree demandee par la derniere session de diagnostic achevee, en ticks.
    ///
    /// Zero signifie qu'aucune session n'a encore eu lieu. Les deux champs qui suivent
    /// sont alors sans signification (R-660).
    pub profile_requested_ticks: u64,
    /// Duree REELLEMENT obtenue par cette session, en ticks.
    ///
    /// Le gouverneur coupe une session des que le budget est depasse (ADR-020). Sans ce
    /// champ, un operateur a qui l'on a promis soixante secondes de chronometrage lit
    /// ensuite un classement vide, et rien ne lui dit que la fenetre a ete fermee au
    /// bout de trois ticks (ADR-030).
    pub profile_granted_ticks: u64,
    /// `true` si cette session a ete coupee par le gouverneur, `false` si elle a expire.
    pub profile_cancelled: bool,
    /// Sessions de diagnostic coupees par le gouverneur depuis le demarrage.
    pub profile_sessions_cancelled: u64,
    /// Sondes eteintes en ce moment pour depassement du plafond d'appels par tick
    /// (ADR-038). L'echantillonnage continue d'en rendre le cout.
    #[serde(default)]
    pub call_capped: u64,
}

/// Etat d'un composant, tel qu'affiche par `/rfx status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentStatus {
    /// Identifiant normatif du composant, par exemple `"C-27"`.
    pub id: String,
    /// Nom lisible du composant.
    pub name: String,
    /// Niveau de maturite declare (contrat agent 4.1).
    pub maturity: Maturity,
    /// `true` si le composant est actif dans cette execution.
    pub active: bool,
}

/// Ordonnanceur (C-17) : charge externe relevee (R-421, ADR-046) et compteurs du pool
/// (ADR-061).
///
/// La charge est mesuree cote Java : le nombre de fils tiers qui ont consomme au moins
/// 10 % d'un coeur depuis le releve precedent. Tous nuls tant qu'aucun releve n'est
/// arrive, et les compteurs du pool tant qu'il n'a pas demarre (R-660).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerStatus {
    /// Dernier releve.
    pub external_runnable: u32,
    /// Plus grand releve depuis le demarrage.
    pub external_runnable_max: u32,
    /// Nombre de releves recus.
    pub external_load_reports: u64,
    /// L'ordonnanceur a demarre (`rfx.sched.running`).
    #[serde(default)]
    pub running: bool,
    /// Workers demarres.
    #[serde(default)]
    pub workers: u32,
    /// Workers actifs, apres reduction pour sur-souscription (`rfx.sched.workers_active`).
    #[serde(default)]
    pub workers_active: u32,
    /// Taches en attente dans les files d'injection (`rfx.sched.queue_depth`).
    #[serde(default)]
    pub queue_depth: u64,
    /// Taches executees (`rfx.sched.executed`).
    #[serde(default)]
    pub executed: u64,
    /// Vols de travail (`rfx.sched.steals`).
    #[serde(default)]
    pub steals: u64,
    /// Soumissions refusees, contre-pression ou serie (`rfx.sched.rejected`).
    #[serde(default)]
    pub rejected: u64,
    /// Taches qui ont panique, worker sauf (`rfx.sched.panics`).
    #[serde(default)]
    pub panics: u64,
    /// Echeances depassees (`rfx.sched.deadline_misses`).
    #[serde(default)]
    pub deadline_misses: u64,
    /// Execution en serie apres sur-souscription persistante (FM-25).
    #[serde(default)]
    pub serial: bool,
}

/// Statut global du runtime natif.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStatus {
    /// Version du schema du blob.
    pub schema: u32,
    /// Version de l'ABI implementee par le binaire natif charge (IF-01).
    pub abi_version: u32,
    /// Version du paquet natif (`CARGO_PKG_VERSION`).
    pub native_version: String,
    /// Etat courant du runtime : `INIT`, `RUNNING`, `DEGRADED` ou `HALTED`.
    pub state: String,
    /// Nombre de panics capturees depuis le demarrage : points d'entree FFI et travaux
    /// de fond confies aux workers (R-523).
    pub panics: u64,
    /// Sous-systemes qui ont connu une panic, et ceux qui sont desactives (ADR-110).
    /// Absent d'un blob ancien : vide.
    #[serde(default)]
    pub subsystems: Vec<crate::SubsystemStatus>,
    /// Classe materielle mesuree par C-45.
    pub hardware: HardwareClass,
    /// Champs de `hardware` reellement mesures.
    pub probe_coverage: ProbeCoverage,
    /// Etat des composants natifs.
    pub components: Vec<ComponentStatus>,
    /// Compteurs de la fenetre de tick (IF-02).
    pub tick: TickStatus,
    /// Compteurs du flux de profilage et de la memoire native.
    pub probes: ProbeStatus,
    /// Compteurs du profiler (C-05).
    pub profiler: ProfilerStatus,
    /// Charge externe relevee pour l'ordonnanceur. Absent d'un blob ancien : zero.
    #[serde(default)]
    pub scheduler: SchedulerStatus,
    /// Base des unites de travail (C-09). Absent d'un blob ancien : zero.
    #[serde(default)]
    pub db: crate::DbStatus,
    /// Analyse statique (C-07). Absent d'un blob ancien : zero.
    #[serde(default)]
    pub analysis: crate::AnalysisStatus,
    /// Decisions calculees, non appliquees (C-14, C-15, C-33). Absent d'un blob ancien :
    /// zero.
    #[serde(default)]
    pub decision: DecisionStatus,
}

/// Decompte des decisions calculees sur les unites decrites (`rfx.decision.*`,
/// `rfx.risk.*`, `rfx.compat.*`, ADR-068). Chaque tableau est indexe par l'ordre de
/// declaration de son enumeration : `StrategyKind`, `RejectReason`, regles R1..R10,
/// `Verdict`, `Blast`, puis tranches de risque de correction (bornes 0,05 ; 0,15 ;
/// 0,30 ; 0,70 ; 1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionStatus {
    /// Unites evaluees.
    pub evaluated: u64,
    /// Unites par strategie retenue.
    pub strategies: [u64; 9],
    /// Motifs de rejet, sur tous les genres candidats rejetes.
    pub rejected: [u64; 17],
    /// Unites ou chaque regle de risque a pose un plancher.
    pub risk_rules: [u64; 10],
    /// Unites par verdict de compatibilite.
    pub verdicts: [u64; 6],
    /// Classes de racine dont le bytecode final est inconnu, parmi celles des unites
    /// decrites (R-552).
    #[serde(default)]
    pub conflicting_classes: u64,
    /// Unites par blast radius.
    pub blasts: [u64; 4],
    /// Unites par tranche de risque de correction.
    pub correctness: [u64; 5],
    /// Changements de strategie tenue depuis le demarrage (R-412).
    #[serde(default)]
    pub changes: u64,
    /// Unites verrouillees sur `JAVA_ONLY` pour oscillation en ce moment (FM-21,
    /// `E-2201`).
    #[serde(default)]
    pub locked: u64,
    /// Comparaisons A/A conclues depuis le demarrage (ADR-069).
    #[serde(default)]
    pub aa_runs: u64,
    /// Comparaisons A/A qui ont conclu a un gain : toutes fausses, les bras etant
    /// identiques. Leur part doit rester de l'ordre du seuil, 5 %.
    #[serde(default)]
    pub aa_false_gains: u64,
    /// Ticks releves integres a l'etalonnage depuis le demarrage.
    #[serde(default)]
    pub aa_ticks: u64,
    /// Unites relevees tick par tick en ce moment.
    #[serde(default)]
    pub traced: u64,
    /// Ticks perdus parce qu'un releve etait plein.
    #[serde(default)]
    pub trace_dropped: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips_through_cbor() {
        let s = RuntimeStatus {
            schema: crate::MODEL_SCHEMA_VERSION,
            abi_version: 1,
            native_version: "0.1.0".to_owned(),
            state: "RUNNING".to_owned(),
            panics: 0,
            subsystems: vec![crate::SubsystemStatus {
                name: "database".to_owned(),
                panics: 3,
                disabled: true,
                last_entry: "rfx_db_sync".to_owned(),
                last_message: "message".to_owned(),
            }],
            hardware: HardwareClass::default(),
            probe_coverage: ProbeCoverage::default(),
            components: vec![ComponentStatus {
                id: "C-27".to_owned(),
                name: "Rust Runtime Core".to_owned(),
                maturity: Maturity::Stable,
                active: true,
            }],
            tick: TickStatus::default(),
            probes: ProbeStatus::default(),
            profiler: ProfilerStatus::default(),
            scheduler: SchedulerStatus {
                external_runnable: 12,
                external_runnable_max: 31,
                external_load_reports: 4,
                running: true,
                workers: 6,
                workers_active: 3,
                queue_depth: 2,
                executed: 900,
                steals: 40,
                rejected: 1,
                panics: 0,
                deadline_misses: 0,
                serial: false,
            },
            db: crate::DbStatus {
                enabled: true,
                open: true,
                load: 4,
                entries: 9,
                writes: 2,
                ..crate::DbStatus::default()
            },
            analysis: crate::AnalysisStatus {
                enabled: true,
                graphs: 4,
                ..crate::AnalysisStatus::default()
            },
            decision: DecisionStatus {
                evaluated: 3,
                strategies: [3, 0, 0, 0, 0, 0, 0, 0, 0],
                ..DecisionStatus::default()
            },
        };
        let bytes = crate::to_cbor(&s).expect("encodage");
        crate::assert_java_readable(&bytes).expect("lisible par Java");
        let back: RuntimeStatus = crate::from_cbor(&bytes).expect("decodage");
        assert_eq!(s, back);
    }
}
