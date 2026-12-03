//! Blobs de l'analyse statique (C-07) echanges avec Java.
//!
//! Cahier des charges : PARTIE 5.7. Decision : ADR-051. Maturite : `STABLE`.

use serde::{Deserialize, Serialize};

/// Une classe de la hierarchie de l'installation, sans son bytecode :
/// `[nom interne, super-classe ("" si aucune), drapeaux d'acces]`.
///
/// Forme de tableau, et non de table : la hierarchie compte des dizaines de milliers
/// de classes, et un nom de champ repete par entree doublerait le blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HierarchyEntry(pub String, pub String, pub u32);

/// Nom d'une entree de hierarchie qui n'est pas une classe : elle declare que des classes
/// peuvent etre definies a l'execution (ADR-077). Aucun nom de classe de la JVM ne contient
/// `<` ni `>` (JVMS §4.2.2), le marqueur ne peut donc pas en recouvrir une.
///
/// La forme du blob ne change pas : un natif plus ancien le lirait comme une classe sans
/// parent, sans conséquence pour ce qu'il analyse.
pub const OPEN_WORLD_MARKER: &str = "<open-world>";

/// Etat de l'analyse, publie dans le statut (`rfx.callgraph.*`).
///
/// Tous les champs sont nuls tant que la hierarchie n'est pas chargee (R-660).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisStatus {
    /// `analysis.enabled`.
    pub enabled: bool,
    /// Classes declarees dans la hierarchie.
    pub hierarchy_classes: u64,
    /// Classes dont le bytecode a ete fourni.
    pub classes_provided: u64,
    /// Classes declarees absentes (cibles de mixin, illisibles).
    pub classes_absent: u64,
    /// Graphes construits (`rfx.callgraph.graphs`).
    pub graphs: u64,
    /// Tours de construction, relances comprises.
    pub rounds: u64,
    /// Noeuds, sommes sur tous les graphes.
    pub nodes: u64,
    /// Sites d'appel resolus, sommes sur tous les graphes.
    pub resolved_calls: u64,
    /// Sites d'appel non resolus, sommes sur tous les graphes.
    pub unresolved_calls: u64,
    /// Graphes arretes par une borne (R-340).
    pub truncated: u64,
    /// Graphes ou un appel reflexif a ete rencontre.
    pub reflection: u64,
    /// Duree de la derniere construction, en nanosecondes (`rfx.callgraph.build_ns`).
    pub last_build_ns: u64,
    /// Unites de travail en attente d'analyse.
    pub queue: u64,
    /// Refus du budget memoire natif : l'analyse s'est alors arretee (R-533).
    pub budget_refusals: u64,
    /// Descripteurs tenus a jour (C-08, `rfx.analysis.descriptors`).
    #[serde(default)]
    pub descriptors: u64,
    /// Descripteurs calcules, recalculs compris (`rfx.analysis.completed`).
    #[serde(default)]
    pub completed: u64,
    /// Descripteurs dont l'analyse a ete tronquee : borne ou budget (FM-16,
    /// `rfx.analysis.truncated`).
    #[serde(default)]
    pub descriptors_truncated: u64,
    /// Descripteurs `UNKNOWN` en ce moment (P-02).
    #[serde(default)]
    pub descriptors_unknown: u64,
    /// Changements significatifs d'un descripteur, a notifier a C-15.
    #[serde(default)]
    pub descriptor_changes: u64,
    /// Recalculs sur changement du bytecode de la methode racine (R-350).
    #[serde(default)]
    pub recomputes: u64,
    /// Descripteurs relus de `workload.db` au demarrage (ADR-064,
    /// `rfx.analysis.restored`).
    #[serde(default)]
    pub descriptors_restored: u64,
    /// Analyses relues mais ecartees : produites par un autre code d'analyse (ADR-064,
    /// `rfx.analysis.restore_rejected`).
    #[serde(default)]
    pub restore_rejected: u64,
    /// Temps passe dans les pas d'analyse, en nanosecondes, horloge monotone du fil
    /// d'analyse (`rfx.analysis.cpu_ms`) : une borne haute du temps processeur.
    #[serde(default)]
    pub step_ns: u64,
    /// Descripteurs dont les ecritures sont `EXACT` en ce moment (C-11,
    /// `rfx.dataflow.exact_ratio`).
    pub dataflow_exact: u64,
    /// Temps passe a composer les effets des unites, en nanosecondes, horloge
    /// monotone du fil d'analyse (C-11, `rfx.dataflow.analysis_ns`).
    pub dataflow_ns: u64,
    /// Dependances des unites decrites, vues de chacune (C-10, `rfx.dep.edges`).
    pub dep_edges: u64,
    /// Conflits d'ecriture (WAW), vus de chaque unite (C-10, `rfx.dep.conflicts`).
    pub dep_conflicts: u64,
    /// Dependances ajoutees par surete : tout le tick, verrous d'identite inconnue
    /// (C-10, `rfx.dep.conservative_edges`).
    pub dep_conservative_edges: u64,
    /// Temps passe a calculer les dependances, en nanosecondes, horloge monotone du fil
    /// d'analyse (C-10, `rfx.dep.analysis_ns`).
    pub dep_ns: u64,
    /// Descripteurs dont le fil autoritatif est requis en ce moment (C-12,
    /// `rfx.thread.main_required_ratio`).
    pub thread_main_required: u64,
    /// Descripteurs dont l'exigence de fil est inconnue en ce moment (C-12,
    /// `rfx.thread.unknown_ratio`).
    pub thread_unknown: u64,
    /// Descripteurs deterministes en ce moment (C-13, `rfx.det.deterministic_ratio`).
    pub det_deterministic: u64,
    /// Descripteurs portant chaque source de non-determinisme en ce moment, indexes par
    /// le discriminant de `NonDetSource` (C-13, `rfx.det.nondet_sources`).
    pub det_sources: [u64; 9],
}

/// Ce qu'on garde, d'une partie a l'autre, du descripteur d'une unite de travail
/// (C-08, DM-03, ADR-064) : les faits qui ne dependent que d'elle.
///
/// Les dependances de C-10 (`data_deps`, `order_deps`) dependent des autres unites
/// decrites ; drapeaux et confiance s'en deduisent (R-351). Rien de cela n'est garde :
/// tout est recalcule apres la relecture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedAnalysis {
    /// Tampon du code d'analyse qui a produit ces faits : un autre tampon les ecarte.
    pub stamp: u64,
    /// Hachage du code de la methode racine, s'il etait lisible (R-350).
    pub bytecode_hash: Option<u64>,
    /// Noeuds du graphe d'appel (C-07).
    pub nodes: u32,
    /// Sites d'appel resolus.
    pub resolved_calls: u32,
    /// Sites d'appel non resolus.
    pub unresolved_calls: u32,
    /// Une borne a arrete l'exploration du graphe (R-340).
    pub graph_truncated: bool,
    /// Un appel reflexif a ete rencontre.
    pub reflection: bool,
    /// La racine appartient a un cycle d'appels.
    pub recursive_root: bool,
    /// Tours de construction.
    pub rounds: u32,
    /// Appels sortants resolus de la racine (DM-08).
    pub calls: Vec<String>,
    /// Profondeur d'analyse atteinte (DM-08).
    pub depth: u16,
    /// Analyse arretee par une borne ou par le budget (DM-08, FM-16).
    pub truncated: bool,
    /// Verrous externes ; `None` : inconnus (DM-08).
    pub external_locks: Option<Vec<String>>,
    /// Lectures (DM-06, C-11).
    pub reads: crate::AccessSet,
    /// Ecritures (DM-06, C-11).
    pub writes: crate::AccessSet,
    /// Effets de bord (DM-07, C-11).
    pub side_effects: crate::SideEffectSet,
    /// Un verrou est pris sur un objet non local (C-11).
    pub locks: bool,
    /// Contraintes de fil (DM-09, C-12).
    pub thread: crate::ThreadFacts,
    /// Determinisme (DM-10, C-13).
    pub determinism: crate::DeterminismFacts,
    /// La racine peut etre un rappel qu'un repartiteur decide d'appeler (ADR-060).
    pub may_be_dispatched: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hierarchy_entries_are_compact_arrays() {
        let entry = HierarchyEntry("a/B".to_owned(), "a/A".to_owned(), 0x21);
        let bytes = crate::to_cbor(&entry).unwrap();
        // Tableau de trois elements (0x83), sans aucun nom de champ.
        assert_eq!(bytes[0], 0x83);
        assert_eq!(crate::from_cbor::<HierarchyEntry>(&bytes).unwrap(), entry);
    }

    #[test]
    fn the_status_is_readable_by_java() {
        let status = AnalysisStatus {
            enabled: true,
            graphs: 3,
            nodes: 120,
            det_sources: [0, 1, 2, 3, 4, 5, 6, 7, 300],
            ..AnalysisStatus::default()
        };
        crate::assert_java_readable(&crate::to_cbor(&status).unwrap()).unwrap();
    }
}
