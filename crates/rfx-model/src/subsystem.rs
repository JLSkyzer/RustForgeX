//! Sous-systemes du runtime auxquels une panic est attribuee (R-523, ADR-110).
//!
//! Composant : C-27. Maturite : `STABLE`.

use serde::{Deserialize, Serialize};

/// Sous-systeme auquel appartient un point d'entree natif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subsystem {
    /// Cycle de vie, statut, materiel et verification du confinement. Jamais desactive
    /// seul : le couper retirerait le moyen de voir et d'arreter le reste.
    Core,
    /// Fenetre de tick, sondes et profileur (C-04, C-05, IF-02, IF-03).
    Profiling,
    /// Analyse statique et decisions calculees (C-07 a C-15).
    Analysis,
    /// Base des unites de travail (C-09).
    Database,
    /// Releve de la charge externe pour l'ordonnanceur (C-17).
    LoadReport,
    /// Classement et fiches a la demande (C-35).
    Reports,
}

impl Subsystem {
    /// Tous les sous-systemes, dans l'ordre de declaration.
    pub const ALL: [Self; 6] = [
        Self::Core,
        Self::Profiling,
        Self::Analysis,
        Self::Database,
        Self::LoadReport,
        Self::Reports,
    ];

    /// Nom publie dans le statut ; le cote Java s'en sert pour savoir quoi arreter.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Profiling => "profiling",
            Self::Analysis => "analysis",
            Self::Database => "database",
            Self::LoadReport => "load_report",
            Self::Reports => "reports",
        }
    }

    /// `true` si le seuil de panics coupe ce sous-systeme.
    #[must_use]
    pub fn can_be_disabled(self) -> bool {
        !matches!(self, Self::Core)
    }
}

/// Pannes d'un sous-systeme, publiees tant qu'il en compte au moins une.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubsystemStatus {
    /// Nom, voir [`Subsystem::name`].
    pub name: String,
    /// Panics comptees depuis le demarrage.
    pub panics: u64,
    /// `true` une fois le sous-systeme desactive pour le reste de la partie.
    pub disabled: bool,
    /// Point d'entree de la derniere panic.
    pub last_entry: String,
    /// Message de la derniere panic, tronque ; vide s'il n'est pas lisible.
    pub last_message: String,
}
