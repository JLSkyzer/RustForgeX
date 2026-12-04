//! C-11, verification dynamique des acces : les acces reels d'une execution sont-ils couverts
//! par l'analyse statique ?
//!
//! Cahier des charges : PARTIE 5.11 (R-212, R-382). Test : T-205. Decision : ADR-090.
//! Maturite : `STABLE` pour la logique ; rien ne l'alimente encore dans le jeu (aucun releve
//! des acces reels n'existe).

use rfx_model::{AccessSet, Domain, Domains, Precision, SideEffectSet};

/// Domaines reellement lus et ecrits, releves pendant une execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObservedAccesses {
    /// Domaines lus.
    pub reads: Domains,
    /// Domaines ecrits.
    pub writes: Domains,
}

/// Verification dynamique des acces d'une unite, pour une empreinte de code.
#[derive(Debug, Clone)]
pub struct DataflowCheck {
    fingerprint: u64,
    samples: u64,
    mismatches: u64,
    undeclared: ObservedAccesses,
}

/// Les domaines de `observed` que `declared` n'annonce pas. Une annonce inconnue, par sa
/// precision ou par le domaine [`Domain::Unknown`], couvre tout (R-211).
fn uncovered(declared: AccessSet, observed: Domains) -> Domains {
    if declared.precision == Precision::Unknown || declared.domains.contains(Domain::Unknown) {
        return Domains::EMPTY;
    }
    Domains(observed.0 & !declared.domains.0)
}

/// L'ensemble ramene au pire cas, sans rien retirer de ce qu'il annoncait.
fn downgraded(set: AccessSet) -> AccessSet {
    AccessSet {
        domains: set.domains.with(Domain::Unknown),
        precision: Precision::Unknown,
    }
}

impl DataflowCheck {
    /// Rien n'est encore releve pour le code d'empreinte `fingerprint`.
    #[must_use]
    pub fn new(fingerprint: u64) -> Self {
        Self {
            fingerprint,
            samples: 0,
            mismatches: 0,
            undeclared: ObservedAccesses::default(),
        }
    }

    /// Confronte les acces releves pendant une execution a ceux que l'analyse statique
    /// annonce. Rend `true` si cette execution en montre un qui n'est pas annonce : une
    /// sous-approximation (R-212, R-382).
    pub fn record(
        &mut self,
        reads: AccessSet,
        writes: AccessSet,
        observed: ObservedAccesses,
    ) -> bool {
        let reads = uncovered(reads, observed.reads);
        let writes = uncovered(writes, observed.writes);
        self.samples = self.samples.saturating_add(1);
        if reads.is_empty() && writes.is_empty() {
            return false;
        }
        self.mismatches = self.mismatches.saturating_add(1);
        self.undeclared.reads.0 |= reads.0;
        self.undeclared.writes.0 |= writes.0;
        true
    }

    /// Executions confrontees.
    #[must_use]
    pub fn samples(&self) -> u64 {
        self.samples
    }

    /// Executions divergentes (`rfx.dataflow.mismatch`).
    #[must_use]
    pub fn mismatches(&self) -> u64 {
        self.mismatches
    }

    /// Tous les domaines vus sans avoir ete annonces.
    #[must_use]
    pub fn undeclared(&self) -> ObservedAccesses {
        self.undeclared
    }

    /// Les faits statiques apres la verification : inchanges sans divergence, car des
    /// executions conformes ne prouvent rien de plus ; au pire cas des la premiere
    /// divergence, l'analyse de ce code n'etant plus croyable (R-206).
    #[must_use]
    pub fn apply(
        &self,
        reads: AccessSet,
        writes: AccessSet,
        effects: SideEffectSet,
    ) -> (AccessSet, AccessSet, SideEffectSet) {
        if self.mismatches == 0 {
            return (reads, writes, effects);
        }
        let effects = SideEffectSet {
            unknown: true,
            mutates_world: true,
            ..effects
        };
        (downgraded(reads), downgraded(writes), effects)
    }

    /// Nouvelle empreinte du code : tout repart de zero. Sans effet si elle est la meme.
    pub fn on_fingerprint(&mut self, fingerprint: u64) {
        if fingerprint != self.fingerprint {
            *self = Self::new(fingerprint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domains(list: &[Domain]) -> Domains {
        list.iter().fold(Domains::EMPTY, |set, &d| set.with(d))
    }

    fn exact(list: &[Domain]) -> AccessSet {
        AccessSet {
            domains: domains(list),
            precision: Precision::Exact,
        }
    }

    fn observed(reads: &[Domain], writes: &[Domain]) -> ObservedAccesses {
        ObservedAccesses {
            reads: domains(reads),
            writes: domains(writes),
        }
    }

    /// T-205 : une ecriture que l'analyse n'annonce pas est une divergence, et toute
    /// l'unite retombe au pire cas (R-382, R-206).
    #[test]
    fn t205_an_undeclared_write_downgrades_the_workload() {
        let reads = exact(&[Domain::EntityState]);
        let writes = exact(&[Domain::EntityState]);
        let mut check = DataflowCheck::new(1);
        let diverged = check.record(
            reads,
            writes,
            observed(&[], &[Domain::EntityState, Domain::WorldBlocks]),
        );
        assert!(diverged);
        assert_eq!(check.mismatches(), 1);
        assert_eq!(check.undeclared(), observed(&[], &[Domain::WorldBlocks]));

        let (r, w, effects) = check.apply(reads, writes, SideEffectSet::default());
        for set in [r, w] {
            assert_eq!(set.precision, Precision::Unknown);
            assert!(set.domains.contains(Domain::Unknown));
            assert!(
                set.domains.contains(Domain::EntityState),
                "rien n'est retire"
            );
        }
        assert!(effects.unknown);
        assert!(
            effects.mutates_world,
            "ecriture inconnue : modification du monde"
        );
    }

    /// Une lecture non annoncee diverge aussi, et une ecriture annoncee ne couvre pas
    /// une lecture, ni l'inverse.
    #[test]
    fn reads_and_writes_are_checked_each_against_their_own_set() {
        let reads = exact(&[Domain::EntityState]);
        let writes = exact(&[Domain::ChunkData]);
        let mut check = DataflowCheck::new(1);
        assert!(check.record(reads, writes, observed(&[Domain::ChunkData], &[])));
        assert!(check.record(reads, writes, observed(&[], &[Domain::EntityState])));
        assert!(check.record(reads, writes, observed(&[Domain::Time], &[Domain::Network])));
        assert_eq!(check.mismatches(), 3);
        assert_eq!(
            check.undeclared(),
            observed(
                &[Domain::ChunkData, Domain::Time],
                &[Domain::EntityState, Domain::Network]
            ),
            "tous les domaines vus s'ajoutent"
        );
    }

    /// Des acces annonces, meme en partie seulement, ne changent rien et ne relevent rien.
    #[test]
    fn covered_accesses_change_nothing() {
        let reads = AccessSet {
            domains: domains(&[Domain::EntityState, Domain::Random]),
            precision: Precision::OverApprox,
        };
        let writes = exact(&[Domain::EntityState]);
        let effects = SideEffectSet::default();
        let mut check = DataflowCheck::new(1);
        for _ in 0..100 {
            assert!(!check.record(reads, writes, observed(&[Domain::Random], &[])));
            assert!(!check.record(reads, writes, observed(&[], &[Domain::EntityState])));
        }
        assert_eq!(check.samples(), 200);
        assert_eq!(check.mismatches(), 0);
        assert_eq!(
            check.apply(reads, writes, effects),
            (reads, writes, effects)
        );
    }

    /// Une analyse deja inconnue couvre tout : il n'y a rien a sous-estimer (R-211).
    #[test]
    fn an_unknown_analysis_cannot_be_under_approximated() {
        let by_precision = AccessSet {
            domains: Domains::EMPTY,
            precision: Precision::Unknown,
        };
        let by_domain = AccessSet {
            domains: domains(&[Domain::Unknown]),
            precision: Precision::OverApprox,
        };
        let mut check = DataflowCheck::new(1);
        let everything = observed(&Domain::ALL, &Domain::ALL);
        assert!(!check.record(by_precision, by_domain, everything));
        assert!(!check.record(by_domain, by_precision, everything));
        assert_eq!(check.mismatches(), 0);
    }

    /// Un acces releve que personne ne sait classer n'est couvert par aucune annonce
    /// connue (UNKNOWN = CONSERVATIVE).
    #[test]
    fn an_unclassified_access_is_not_covered_by_a_known_set() {
        let all_known = exact(&Domain::ALL[..Domain::ALL.len() - 1]);
        let mut check = DataflowCheck::new(1);
        assert!(check.record(all_known, all_known, observed(&[], &[Domain::Unknown])));
    }

    /// La divergence est definitive pour l'empreinte : des executions conformes ensuite ne
    /// l'effacent pas ; un code qui change repart de zero.
    #[test]
    fn a_divergence_is_final_for_the_fingerprint() {
        let set = exact(&[Domain::EntityState]);
        let mut check = DataflowCheck::new(1);
        check.record(set, set, observed(&[], &[Domain::Network]));
        for _ in 0..100 {
            check.record(set, set, observed(&[Domain::EntityState], &[]));
        }
        check.on_fingerprint(1);
        assert_eq!(check.mismatches(), 1);
        let (_, writes, _) = check.apply(set, set, SideEffectSet::default());
        assert_eq!(writes.precision, Precision::Unknown);

        check.on_fingerprint(2);
        assert_eq!((check.samples(), check.mismatches()), (0, 0));
        assert_eq!(check.undeclared(), ObservedAccesses::default());
        assert_eq!(check.apply(set, set, SideEffectSet::default()).1, set);
    }
}
