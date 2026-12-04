//! C-33 : verdicts de compatibilite et quarantaines, tels qu'ils se decident et se
//! persistent.
//!
//! Cahier des charges : PARTIE 5.31 (R-551), PARTIE 4.17 (`compatibility.db`).
//! Decisions : ADR-067, ADR-095. Maturite : `STABLE`.
//!
//! Les noms de variantes sont ecrits dans `compatibility.db` : ils ne changent jamais de
//! sens ni de nom sans un nouveau schema du fichier.

use serde::{Deserialize, Serialize};

use crate::{Fingerprint, TransformationLevel};

/// Verdict de compatibilite, du moins au plus restrictif (ADR-067, decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Verdict {
    /// Aucune restriction.
    Allow,
    /// Parallelisme autorise, offload interdit.
    ForceParallel,
    /// Batching autorise, offload interdit.
    ForceBatch,
    /// Pas de parallelisme.
    ForceSerial,
    /// Execution Java uniquement.
    ForceJava,
    /// RF-X n'observe ni ne transforme l'unite.
    Disable,
}

impl Verdict {
    /// Niveau de transformation maximal ; `None` pour `Disable`, qui n'autorise pas
    /// meme l'observation.
    #[must_use]
    pub fn max_level(self) -> Option<TransformationLevel> {
        match self {
            Self::Allow => Some(TransformationLevel::Tl6),
            Self::ForceParallel => Some(TransformationLevel::Tl3),
            Self::ForceBatch | Self::ForceSerial => Some(TransformationLevel::Tl2),
            Self::ForceJava => Some(TransformationLevel::Tl0),
            Self::Disable => None,
        }
    }

    /// Nom normatif (PARTIE 5.31).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::ForceParallel => "FORCE_PARALLEL",
            Self::ForceBatch => "FORCE_BATCH",
            Self::ForceSerial => "FORCE_SERIAL",
            Self::ForceJava => "FORCE_JAVA",
            Self::Disable => "DISABLE",
        }
    }
}

/// Motif d'une quarantaine (PARTIE 5.31, source 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum QuarantineReason {
    /// Un retour arriere a eu lieu.
    Rollback,
    /// Une panic native a ete confinee.
    Panic,
    /// Une execution comparee a diverge.
    Mismatch,
}

/// Quarantaine datee, motivee, liee a une empreinte (R-551).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quarantine {
    /// Verdict impose.
    pub verdict: Verdict,
    /// Motif.
    pub reason: QuarantineReason,
    /// Date de l'incident, en secondes depuis l'epoque Unix.
    pub since_unix_secs: u64,
    /// Empreinte complete au moment de l'incident.
    pub fingerprint: Fingerprint,
}

impl Quarantine {
    /// `true` tant que l'empreinte est celle de l'incident ; tout changement, de
    /// l'environnement ou de l'unite, la leve (R-551).
    #[must_use]
    pub fn is_active(&self, current: &Fingerprint) -> bool {
        self.fingerprint == *current
    }
}
