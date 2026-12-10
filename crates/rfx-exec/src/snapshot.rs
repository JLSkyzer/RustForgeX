//! C-19 Snapshot System, cote Rust : snapshots demandes, types et bornes.
//!
//! Cahier des charges : PARTIE 5.19 (C-19), R-440 a R-443, FM-26, FM-27, T-280 a T-284.
//! Decision : ADR-079. Maturite : `STABLE` ; rien n'en prend encore en jeu (la capture,
//! cote Java, attend le premier applicateur et l'accord de Killian).
//!
//! Un snapshot est une **valeur** : une epoch, la liste exacte des regions couvertes et des
//! octets copies. Il ne tient aucune reference a un objet Java (R-440) et ne peut plus
//! changer une fois produit. Il n'existe pas de snapshot global : chacun est demande avec
//! ses regions, et refuse plutot que de forcer le chargement d'un chunk (FM-27) ou
//! d'attendre quand le budget du tick est epuise (R-443).

use rfx_model::Region;

use crate::conflict::EpochTable;
use crate::Epoch;

/// Budget de snapshot par tick, par defaut : 4 Mio (PARTIE 5.19).
pub const DEFAULT_TICK_BUDGET_BYTES: usize = 4 * 1024 * 1024;

/// Taille maximale du contenu d'un `BLOCK_REGION` : 128 Kio (PARTIE 5.19).
pub const BLOCK_REGION_MAX_BYTES: usize = 128 * 1024;

/// Types de snapshot de la V1.0 (le type `CUSTOM` du SDK est `EXPERIMENTAL`, hors de ce module).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapshotKind {
    /// Valeurs primitives et tableaux copies des parametres d'un workload.
    ParamsOnly,
    /// Positions, vitesses, boites, drapeaux et cibles d'un ensemble d'entites.
    EntitySet,
    /// Palette et indices d'une boite de blocs.
    BlockRegion,
    /// Statut, hauteurs et biomes d'un ensemble de chunks.
    ChunkMeta,
}

impl SnapshotKind {
    /// Nombre de types, pour dimensionner les compteurs.
    pub const COUNT: usize = 4;

    const fn index(self) -> usize {
        match self {
            Self::ParamsOnly => 0,
            Self::EntitySet => 1,
            Self::BlockRegion => 2,
            Self::ChunkMeta => 3,
        }
    }

    /// Un type qui lit le monde exige au moins une region ; `ParamsOnly` n'en lit aucune.
    const fn needs_regions(self) -> bool {
        !matches!(self, Self::ParamsOnly)
    }
}

/// Motif de refus d'une prise de snapshot (`rfx.snapshot.rejected{reason}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// Le budget du tick est epuise : le workload se replie sur Java pour ce tick, sans
    /// attente (R-443).
    BudgetExceeded,
    /// Une region demandee n'est pas chargee : un snapshot partiel est refuse, la lecture
    /// d'un chunk non charge provoquerait une generation synchrone (FM-27).
    RegionNotLoaded,
    /// Le type lit le monde et aucune region n'est demandee, ou une region n'est pas bornee
    /// (`Any`, domaine inconnu) : il n'existe pas de snapshot global.
    UnboundedRegion,
    /// Le contenu depasse la taille permise pour ce type.
    TooLarge,
}

impl Refusal {
    /// Nombre de motifs, pour dimensionner les compteurs.
    pub const COUNT: usize = 4;

    const fn index(self) -> usize {
        match self {
            Self::BudgetExceeded => 0,
            Self::RegionNotLoaded => 1,
            Self::UnboundedRegion => 2,
            Self::TooLarge => 3,
        }
    }
}

/// Ce que le monde dit des regions : chargee ou non. Fourni par la capture ; jamais deduit
/// d'une lecture du monde.
pub trait Residency {
    /// `true` si la region est chargee et peut etre lue sans rien declencher.
    fn is_loaded(&self, region: Region) -> bool;
}

/// Un snapshot : immuable, sans reference Java (R-440).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    epoch: Epoch,
    taken_at_tick: u64,
    kind: SnapshotKind,
    regions: Vec<Region>,
    data: Box<[u8]>,
}

impl Snapshot {
    /// Version de l'etat autoritatif au moment de la capture.
    #[must_use]
    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// Tick de la capture.
    #[must_use]
    pub fn taken_at_tick(&self) -> u64 {
        self.taken_at_tick
    }

    /// Type du snapshot.
    #[must_use]
    pub fn kind(&self) -> SnapshotKind {
        self.kind
    }

    /// Liste exacte des regions couvertes.
    #[must_use]
    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Contenu copie, en lecture seule.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// R-441 : le snapshot est perime des qu'une region qu'il couvre a ete ecrite apres sa
    /// capture. Ne regarde que les regions couvertes : une ecriture ailleurs ne le perime pas.
    #[must_use]
    pub fn is_stale(&self, epochs: &EpochTable) -> bool {
        self.regions
            .iter()
            .any(|region| epochs.last_write(*region) > self.epoch)
    }
}

/// Compteurs de C-19 (`rfx.snapshot.*`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SnapshotStats {
    /// Octets pris, par type (`rfx.snapshot.bytes{type}`).
    pub bytes: [u64; SnapshotKind::COUNT],
    /// Snapshots pris, par type.
    pub taken: [u64; SnapshotKind::COUNT],
    /// Refus, par motif (`rfx.snapshot.rejected{reason}`).
    pub rejected: [u64; Refusal::COUNT],
    /// Snapshots trouves perimes a la validation (`rfx.snapshot.stale_at_commit`).
    pub stale_at_commit: u64,
}

impl SnapshotStats {
    /// Octets pris pour un type.
    #[must_use]
    pub fn bytes_of(&self, kind: SnapshotKind) -> u64 {
        self.bytes[kind.index()]
    }

    /// Refus pour un motif.
    #[must_use]
    pub fn rejected_for(&self, reason: Refusal) -> u64 {
        self.rejected[reason.index()]
    }
}

/// Prise de snapshot sous budget, sur le thread autoritatif et en phase pre-tick.
#[derive(Debug)]
pub struct SnapshotTaker {
    budget_bytes: usize,
    used_bytes: usize,
    tick: u64,
    epoch: Epoch,
    stats: SnapshotStats,
}

impl SnapshotTaker {
    /// Preneur de snapshots avec le budget par tick donne.
    #[must_use]
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            used_bytes: 0,
            tick: 0,
            epoch: Epoch(0),
            stats: SnapshotStats::default(),
        }
    }

    /// Ouvre un tick : le budget est remis a zero, et le rang d'ecriture courant de
    /// `epochs` est releve **avant** toute copie. Les captures du tick le portent : toute
    /// ecriture enregistree ensuite les perime (ADR-103).
    pub fn begin_tick(&mut self, tick: u64, epochs: &EpochTable) {
        self.tick = tick;
        self.epoch = epochs.now();
        self.used_bytes = 0;
    }

    /// Octets deja pris dans le tick.
    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    /// Compteurs cumules.
    #[must_use]
    pub fn stats(&self) -> &SnapshotStats {
        &self.stats
    }

    /// Prend un snapshot : copie `payload` si le type, les regions et le budget le permettent.
    ///
    /// Les verifications passent **avant** toute copie, et un refus ne consomme rien du
    /// budget. L'ordre des verifications est fixe : regions bornees, taille du type, budget,
    /// chargement des regions.
    ///
    /// # Errors
    ///
    /// Un [`Refusal`] : l'appelant replie le workload sur Java pour ce tick (R-443).
    pub fn take(
        &mut self,
        kind: SnapshotKind,
        regions: &[Region],
        payload: &[u8],
        residency: &impl Residency,
    ) -> Result<Snapshot, Refusal> {
        match self.check(kind, regions, payload.len(), residency) {
            Ok(()) => {}
            Err(reason) => {
                self.stats.rejected[reason.index()] += 1;
                return Err(reason);
            }
        }
        self.used_bytes += payload.len();
        self.stats.bytes[kind.index()] += payload.len() as u64;
        self.stats.taken[kind.index()] += 1;
        Ok(Snapshot {
            epoch: self.epoch,
            taken_at_tick: self.tick,
            kind,
            regions: regions.to_vec(),
            data: payload.into(),
        })
    }

    fn check(
        &self,
        kind: SnapshotKind,
        regions: &[Region],
        len: usize,
        residency: &impl Residency,
    ) -> Result<(), Refusal> {
        let unbounded = |region: &Region| {
            matches!(
                region,
                Region::Any | Region::Domain(rfx_model::Domain::Unknown)
            )
        };
        if (kind.needs_regions() && regions.is_empty()) || regions.iter().any(unbounded) {
            return Err(Refusal::UnboundedRegion);
        }
        if kind == SnapshotKind::BlockRegion && len > BLOCK_REGION_MAX_BYTES {
            return Err(Refusal::TooLarge);
        }
        if self.used_bytes.saturating_add(len) > self.budget_bytes {
            return Err(Refusal::BudgetExceeded);
        }
        if regions.iter().any(|region| !residency.is_loaded(*region)) {
            return Err(Refusal::RegionNotLoaded);
        }
        Ok(())
    }

    /// Validation d'un snapshot avant un commit (R-441) : `true` s'il est encore valable. Un
    /// snapshot perime est compte (`rfx.snapshot.stale_at_commit`).
    pub fn validate(&mut self, snapshot: &Snapshot, epochs: &EpochTable) -> bool {
        let stale = snapshot.is_stale(epochs);
        if stale {
            self.stats.stale_at_commit += 1;
        }
        !stale
    }
}

impl Default for SnapshotTaker {
    fn default() -> Self {
        Self::new(DEFAULT_TICK_BUDGET_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashSet;

    use rfx_model::{DimId, Domain, EntityKey};

    use super::*;

    fn chunk(cx: i32) -> Region {
        Region::Chunk {
            dim: DimId(0),
            cx,
            cz: 0,
        }
    }

    fn entity(id: i32) -> Region {
        Region::Entity(EntityKey { dim: DimId(0), id })
    }

    /// Monde de test : un ensemble de regions chargees, et le compte des questions posees.
    struct World {
        loaded: HashSet<Region>,
        asked: Cell<u32>,
    }

    impl World {
        fn with(loaded: &[Region]) -> Self {
            Self {
                loaded: loaded.iter().copied().collect(),
                asked: Cell::new(0),
            }
        }
    }

    impl Residency for World {
        fn is_loaded(&self, region: Region) -> bool {
            self.asked.set(self.asked.get() + 1);
            self.loaded.contains(&region)
        }
    }

    fn taker(tick: u64) -> SnapshotTaker {
        let mut taker = SnapshotTaker::default();
        taker.begin_tick(tick, &EpochTable::new());
        taker
    }

    /// T-280 : le snapshot porte l'etat au moment de la capture, et ne change plus.
    #[test]
    fn t280_a_snapshot_equals_the_state_at_capture_and_stays_so() {
        let world = World::with(&[chunk(0)]);
        let mut epochs = EpochTable::new();
        let written = epochs.record(chunk(0));
        let mut taker = SnapshotTaker::default();
        taker.begin_tick(42, &epochs);
        let mut state = vec![1_u8, 2, 3, 4];
        let snapshot = taker
            .take(SnapshotKind::BlockRegion, &[chunk(0)], &state, &world)
            .expect("pris");
        // L'etat autoritatif change apres la capture : le snapshot, non.
        state[0] = 99;
        assert_eq!(snapshot.data(), &[1, 2, 3, 4]);
        assert_eq!(snapshot.epoch(), written);
        assert_eq!(snapshot.taken_at_tick(), 42);
        assert_eq!(snapshot.kind(), SnapshotKind::BlockRegion);
        assert_eq!(snapshot.regions(), &[chunk(0)]);
    }

    /// T-281 : le budget du tick est respecte, un refus ne coute rien et le tick suivant
    /// repart de zero (R-443).
    #[test]
    fn t281_the_tick_budget_is_respected_and_a_refusal_costs_nothing() {
        let world = World::with(&[chunk(0)]);
        let mut taker = SnapshotTaker::new(100);
        taker.begin_tick(1, &EpochTable::new());
        assert!(taker
            .take(SnapshotKind::ChunkMeta, &[chunk(0)], &[0; 60], &world)
            .is_ok());
        assert_eq!(taker.used_bytes(), 60);
        // 60 + 50 > 100 : refuse, et le budget n'a pas bouge.
        assert_eq!(
            taker.take(SnapshotKind::ChunkMeta, &[chunk(0)], &[0; 50], &world),
            Err(Refusal::BudgetExceeded)
        );
        assert_eq!(taker.used_bytes(), 60);
        // Pile a la limite : accepte.
        assert!(taker
            .take(SnapshotKind::ChunkMeta, &[chunk(0)], &[0; 40], &world)
            .is_ok());
        assert_eq!(taker.used_bytes(), 100);
        assert_eq!(taker.stats().rejected_for(Refusal::BudgetExceeded), 1);
        assert_eq!(taker.stats().bytes_of(SnapshotKind::ChunkMeta), 100);
        taker.begin_tick(2, &EpochTable::new());
        assert_eq!(taker.used_bytes(), 0);
        assert!(taker
            .take(SnapshotKind::ChunkMeta, &[chunk(0)], &[0; 100], &world)
            .is_ok());
    }

    /// T-282 : un snapshot est une valeur. Il se clone et se compare octet pour octet, sans
    /// rien qui pointe vers un objet du jeu (R-440) : la copie est independante de la source.
    #[test]
    fn t282_a_snapshot_is_a_value_with_no_reference_to_its_source() {
        let world = World::with(&[entity(5)]);
        let mut taker = taker(1);
        let source = vec![9_u8; 64];
        let snapshot = taker
            .take(SnapshotKind::EntitySet, &[entity(5)], &source, &world)
            .expect("pris");
        drop(source);
        let copy = snapshot.clone();
        assert_eq!(copy, snapshot);
        assert_eq!(copy.data(), &[9_u8; 64][..]);
        assert_ne!(copy.data().as_ptr(), snapshot.data().as_ptr());
    }

    /// T-283 : un snapshot est perime par une ecriture posterieure sur une region couverte,
    /// et par elle seule.
    #[test]
    fn t283_staleness_follows_writes_to_covered_regions_only() {
        let world = World::with(&[chunk(0), chunk(1), entity(3)]);
        let mut epochs = EpochTable::new();
        // Une ecriture anterieure a la capture : la capture la voit.
        epochs.record(chunk(0));
        let at_capture = epochs.clone();
        let mut taker = SnapshotTaker::default();
        taker.begin_tick(10, &epochs);
        let snapshot = taker
            .take(
                SnapshotKind::EntitySet,
                &[chunk(0), entity(3)],
                &[1; 8],
                &world,
            )
            .expect("pris");
        assert!(taker.validate(&snapshot, &epochs), "rien depuis la capture");
        // Ecriture ailleurs : pas perime.
        epochs.record(chunk(1));
        epochs.record(entity(4));
        assert!(taker.validate(&snapshot, &epochs));
        // Ecriture posterieure sur une region couverte : perime.
        epochs.record(entity(3));
        assert!(!taker.validate(&snapshot, &epochs));
        assert_eq!(taker.stats().stale_at_commit, 1);
        // Une ecriture sur tout le domaine des blocs perime aussi le chunk couvert.
        let mut wide = at_capture;
        wide.record(Region::Domain(Domain::WorldBlocks));
        assert!(snapshot.is_stale(&wide));
    }

    /// T-284 : un chunk non charge n'est jamais force ; le refus est total, jamais partiel
    /// (FM-27), et un type sans region (`ParamsOnly`) ne pose aucune question au monde.
    #[test]
    fn t284_an_unloaded_region_is_refused_and_never_forced() {
        let world = World::with(&[chunk(0)]);
        let mut taker = taker(1);
        assert_eq!(
            taker.take(
                SnapshotKind::ChunkMeta,
                &[chunk(0), chunk(1)],
                &[0; 8],
                &world
            ),
            Err(Refusal::RegionNotLoaded)
        );
        assert_eq!(taker.used_bytes(), 0, "aucun snapshot partiel");
        assert_eq!(taker.stats().taken, [0; SnapshotKind::COUNT]);
        let before = world.asked.get();
        assert!(taker
            .take(SnapshotKind::ParamsOnly, &[], &[1, 2, 3], &world)
            .is_ok());
        assert_eq!(world.asked.get(), before, "ParamsOnly ne lit pas le monde");
    }

    #[test]
    fn there_is_no_global_snapshot() {
        let world = World::with(&[chunk(0)]);
        let mut taker = taker(1);
        for regions in [
            vec![],
            vec![Region::Any],
            vec![chunk(0), Region::Domain(Domain::Unknown)],
        ] {
            assert_eq!(
                taker.take(SnapshotKind::EntitySet, &regions, &[0; 4], &world),
                Err(Refusal::UnboundedRegion),
                "{regions:?}"
            );
        }
        assert_eq!(taker.used_bytes(), 0);
    }

    #[test]
    fn a_block_region_is_capped_at_128_kib() {
        let world = World::with(&[chunk(0)]);
        let mut taker = taker(1);
        assert!(taker
            .take(
                SnapshotKind::BlockRegion,
                &[chunk(0)],
                &vec![0; BLOCK_REGION_MAX_BYTES],
                &world
            )
            .is_ok());
        assert_eq!(
            taker.take(
                SnapshotKind::BlockRegion,
                &[chunk(0)],
                &vec![0; BLOCK_REGION_MAX_BYTES + 1],
                &world
            ),
            Err(Refusal::TooLarge)
        );
    }

    /// Un refus de budget passe avant la question au monde : un workload replie sur Java
    /// ne coute pas une interrogation de residence par region.
    #[test]
    fn a_budget_refusal_asks_the_world_nothing() {
        let world = World::with(&[chunk(0)]);
        let mut taker = SnapshotTaker::new(4);
        taker.begin_tick(1, &EpochTable::new());
        assert_eq!(
            taker.take(SnapshotKind::ChunkMeta, &[chunk(0)], &[0; 8], &world),
            Err(Refusal::BudgetExceeded)
        );
        assert_eq!(world.asked.get(), 0);
    }
}
