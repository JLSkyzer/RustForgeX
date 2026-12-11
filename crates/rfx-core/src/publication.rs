//! C-15 : publication de l'analyse par tranches (ADR-068, R-707).
//!
//! Le decompte des decisions croit avec le nombre d'unites decrites ; fait d'un bloc, il
//! tenait le verrou que le tick partage. La publication porte ici son avancement, et
//! l'appelant rend le verrou entre deux tranches. Maturite : `STABLE`.

use rfx_model::{DecisionStatus, WorkId};

use crate::analysis::Analysis;

/// Unites decrites evaluees par prise du verrou.
pub const PUBLICATION_SLICE: usize = 64;

/// Avancement d'une publication.
#[derive(Debug, Default)]
pub struct PublicationScan {
    /// Unites decrites au depart de la publication.
    pub(crate) ids: Vec<WorkId>,
    /// Rang de la premiere unite pas encore evaluee.
    pub(crate) next: usize,
    /// Decompte en cours, publie une fois complet.
    pub(crate) status: DecisionStatus,
    /// Tick du profileur de la premiere tranche : le meme pour toutes les unites.
    pub(crate) now: Option<u64>,
    /// L'analyse etait occupee : le decompte precedent reste publie.
    pub(crate) abandoned: bool,
}

impl PublicationScan {
    /// Releve ce que la publication doit parcourir. A appeler sous le verrou de
    /// l'analyse, sans celui du runtime.
    #[must_use]
    pub fn of(analysis: &Analysis) -> Self {
        Self {
            ids: analysis.described().map(|(id, _)| id).collect(),
            status: DecisionStatus {
                conflicting_classes: analysis.conflicting_classes(),
                ..DecisionStatus::default()
            },
            ..Self::default()
        }
    }

    /// Publication sans recompte, quand l'analyse n'a pas pu etre lue.
    pub(crate) fn abandoned() -> Self {
        Self {
            abandoned: true,
            ..Self::default()
        }
    }
}
