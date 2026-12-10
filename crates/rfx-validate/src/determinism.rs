//! C-13, verification dynamique du determinisme : le meme travail, sur les memes
//! entrees, rend-il le meme resultat observable ?
//!
//! Cahier des charges : PARTIE 5.13 (« Verification dynamique »), R-401. Test : T-223.
//! Decision : ADR-086. Maturite : `STABLE` pour la logique ; rien ne l'alimente encore
//! dans le jeu (aucune execution fantome n'a de candidat, ADR-080).

use rfx_model::{DeterminismFacts, Tri};

use crate::oracle::{compare, Mismatch, Outcome};

/// Executions identiques exigees, la reference comprise.
pub const DETERMINISM_RUNS: u32 = 32;

/// Verification dynamique d'une unite, pour une empreinte de code.
#[derive(Debug, Clone)]
pub struct DeterminismCheck {
    fingerprint: u64,
    /// Empreinte des entrees et sortie de la premiere execution.
    reference: Option<(u64, Outcome)>,
    identical: u32,
    mismatch: Option<Mismatch>,
}

impl DeterminismCheck {
    /// Rien n'est encore verifie pour le code d'empreinte `fingerprint`.
    #[must_use]
    pub fn new(fingerprint: u64) -> Self {
        Self {
            fingerprint,
            reference: None,
            identical: 0,
            mismatch: None,
        }
    }

    /// Enregistre une execution fantome du code d'empreinte `fingerprint`, faite sur les
    /// entrees d'empreinte `inputs`. La premiere devient la reference. Une execution d'un
    /// autre code ou sur d'autres entrees n'apprend rien et est ignoree ; apres une
    /// divergence, plus rien n'est lu.
    pub fn record(&mut self, fingerprint: u64, inputs: u64, outcome: &Outcome) {
        if fingerprint != self.fingerprint || self.mismatch.is_some() {
            return;
        }
        match &self.reference {
            None => {
                self.reference = Some((inputs, outcome.clone()));
                self.identical = 1;
            }
            Some((expected, _)) if *expected != inputs => {}
            Some((_, reference)) => match compare(reference, outcome) {
                Ok(()) => self.identical = self.identical.saturating_add(1),
                Err(mismatch) => self.mismatch = Some(mismatch),
            },
        }
    }

    /// `No` apres une divergence, `Yes` apres [`DETERMINISM_RUNS`] executions identiques,
    /// `Unknown` sinon.
    #[must_use]
    pub fn verdict(&self) -> Tri {
        if self.mismatch.is_some() {
            Tri::No
        } else if self.identical >= DETERMINISM_RUNS {
            Tri::Yes
        } else {
            Tri::Unknown
        }
    }

    /// Executions identiques constatees, la reference comprise.
    #[must_use]
    pub fn verified_runs(&self) -> u32 {
        self.identical
    }

    /// La divergence qui a clos la verification.
    #[must_use]
    pub fn mismatch(&self) -> Option<Mismatch> {
        self.mismatch
    }

    /// Les faits de l'analyse statique completes par la verification. Celle-ci est
    /// necessaire, jamais suffisante : elle ne releve pas un fait que l'analyse n'a pas
    /// etabli (UNKNOWN = CONSERVATIVE), et une divergence ferme tout.
    #[must_use]
    pub fn apply(&self, facts: DeterminismFacts) -> DeterminismFacts {
        let deterministic = match (self.verdict(), facts.deterministic) {
            (Tri::No, _) | (_, Tri::No) => Tri::No,
            (Tri::Yes, Tri::Yes) => Tri::Yes,
            _ => Tri::Unknown,
        };
        DeterminismFacts {
            deterministic,
            verified_runs: self.identical,
            mismatches: u32::from(self.mismatch.is_some()),
            ..facts
        }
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
    use crate::oracle::Value;

    fn outcome(value: i64) -> Outcome {
        Outcome {
            returned: vec![Value::Int(value)],
            ..Outcome::default()
        }
    }

    /// T-223 : il faut 32 executions identiques ; la 31e ne suffit pas.
    #[test]
    fn t223_promotion_needs_thirty_two_identical_runs() {
        let mut check = DeterminismCheck::new(1);
        assert_eq!(check.verdict(), Tri::Unknown);
        for _ in 0..DETERMINISM_RUNS - 1 {
            check.record(1, 7, &outcome(42));
            assert_eq!(check.verdict(), Tri::Unknown);
        }
        check.record(1, 7, &outcome(42));
        assert_eq!(DETERMINISM_RUNS, 32);
        assert_eq!(check.verified_runs(), 32);
        assert_eq!(check.verdict(), Tri::Yes);
    }

    /// Une divergence est definitive pour l'empreinte, avant comme apres la promotion.
    #[test]
    fn a_divergence_is_final_for_the_fingerprint() {
        for identical_before in [1, DETERMINISM_RUNS + 5] {
            let mut check = DeterminismCheck::new(1);
            for _ in 0..identical_before {
                check.record(1, 7, &outcome(42));
            }
            check.record(1, 7, &outcome(43));
            assert_eq!(check.verdict(), Tri::No);
            assert_eq!(check.mismatch(), Some(Mismatch::Returned));
            for _ in 0..DETERMINISM_RUNS * 2 {
                check.record(1, 7, &outcome(42));
            }
            assert_eq!(check.verdict(), Tri::No);
            assert_eq!(check.verified_runs(), identical_before);
            check.on_fingerprint(1);
            assert_eq!(check.verdict(), Tri::No, "meme empreinte");
        }
    }

    /// Des entrees differentes ne prouvent rien : ni confirmation, ni divergence.
    #[test]
    fn runs_on_other_inputs_prove_nothing() {
        let mut check = DeterminismCheck::new(1);
        check.record(1, 7, &outcome(42));
        for _ in 0..DETERMINISM_RUNS * 2 {
            check.record(1, 8, &outcome(42));
            check.record(1, 9, &outcome(1));
        }
        assert_eq!(check.verified_runs(), 1);
        assert_eq!(check.verdict(), Tri::Unknown);
    }

    /// Une execution de l'ancien code ne devient pas la reference du nouveau.
    #[test]
    fn a_run_of_another_fingerprint_is_ignored() {
        let mut check = DeterminismCheck::new(1);
        check.on_fingerprint(2);
        check.record(1, 7, &outcome(42));
        assert_eq!(check.verified_runs(), 0);
        check.record(2, 7, &outcome(43));
        check.record(1, 7, &outcome(44));
        assert_eq!(check.verified_runs(), 1);
        assert_eq!(check.mismatch(), None);
    }

    /// Un code qui change repart de zero.
    #[test]
    fn a_new_fingerprint_starts_over() {
        let mut check = DeterminismCheck::new(1);
        check.record(1, 7, &outcome(42));
        check.record(1, 7, &outcome(43));
        check.on_fingerprint(2);
        assert_eq!(check.verdict(), Tri::Unknown);
        assert_eq!(check.verified_runs(), 0);
        check.record(2, 8, &outcome(1));
        assert_eq!(check.verified_runs(), 1, "nouvelle reference");
    }

    /// DM-10 : la verification ne releve jamais ce que l'analyse statique a ferme, et ne
    /// fait que fermer apres une divergence.
    #[test]
    fn the_facts_are_only_opened_by_a_full_verification_of_an_open_candidate() {
        let facts = |deterministic| DeterminismFacts {
            deterministic,
            ..DeterminismFacts::default()
        };
        let mut check = DeterminismCheck::new(1);
        check.record(1, 7, &outcome(42));
        for statique in [Tri::Yes, Tri::Unknown, Tri::No] {
            let seen = check.apply(facts(statique));
            assert_eq!(seen.verified_runs, 1);
            assert_eq!(seen.mismatches, 0);
            let expected = if statique == Tri::No {
                Tri::No
            } else {
                Tri::Unknown
            };
            assert_eq!(seen.deterministic, expected, "{statique:?} non verifie");
        }
        for _ in 1..DETERMINISM_RUNS {
            check.record(1, 7, &outcome(42));
        }
        assert_eq!(check.apply(facts(Tri::Yes)).deterministic, Tri::Yes);
        assert_eq!(check.apply(facts(Tri::Unknown)).deterministic, Tri::Unknown);
        assert_eq!(check.apply(facts(Tri::No)).deterministic, Tri::No);
        check.record(1, 7, &outcome(43));
        let seen = check.apply(facts(Tri::Yes));
        assert_eq!((seen.deterministic, seen.mismatches), (Tri::No, 1));
    }
}
