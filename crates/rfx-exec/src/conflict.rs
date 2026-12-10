//! C-23 : Conflict Detection — un buffer n'est applique que si ce qu'il a lu n'a pas
//! change.
//!
//! Cahier des charges : PARTIE 5.23 (R-480, R-481), R-441. Tests : T-320 a T-323.
//! Maturite : `STABLE`.
//!
//! Deux mecanismes :
//!
//! - **la peremption** : chaque region garde le rang de sa derniere ecriture, qu'elle
//!   vienne d'un commit ou de Java ; un buffer dont une region lue **ou ecrite** a ete
//!   ecrite apres son snapshot est perime (ADR-103) ;
//! - **le conflit dans le tick** : dans l'ordre du commit, un buffer qui lit ou ecrit ce
//!   qu'un buffer accepte avant lui a ecrit est rejete. Le premier en ordre gagne.
//!
//! La detection est prudente (R-480) : une ecriture d'un domaine entier, de
//! `Domain::Unknown` ou de `Any` recouvre toutes les regions qu'elle peut toucher.

use std::collections::HashMap;

use rfx_model::{Domain, Region};

use crate::buffer::CommandBuffer;
use crate::Epoch;

/// Verifications au plus par commit, par defaut (`commit.max_conflict_checks`, R-481).
pub const DEFAULT_MAX_CHECKS: u64 = 1_000_000;

/// Issue de la verification d'un buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Applicable.
    Accept,
    /// Une region lue ou ecrite par le buffer a ete ecrite apres le snapshot (R-441).
    Stale(Region),
    /// Une region lue ou ecrite l'a deja ete par un buffer accepte avant lui.
    Conflict(Region),
    /// Le plafond de verifications est atteint : rejet par prudence (R-481).
    CheckBudgetExceeded,
}

/// Rang de la derniere ecriture, par region et par domaine.
#[derive(Debug, Default, Clone)]
pub struct EpochTable {
    exact: HashMap<Region, Epoch>,
    /// Derniere ecriture d'une region quelconque de chaque domaine.
    by_domain: HashMap<Domain, Epoch>,
    /// Derniere ecriture qui recouvre tout (`Any`, `Domain::Unknown`).
    wide: Epoch,
    /// Derniere ecriture, toutes regions confondues : c'est aussi l'horloge des rangs.
    latest: Epoch,
}

fn is_wide(region: Region) -> bool {
    matches!(region, Region::Any | Region::Domain(Domain::Unknown))
}

impl EpochTable {
    /// Table vide : rien n'a jamais ete ecrit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Rang de la derniere ecriture : ce qu'une capture releve avant de copier.
    #[must_use]
    pub fn now(&self) -> Epoch {
        self.latest
    }

    /// Enregistre une ecriture, d'un commit ou de Java, et rend son rang. Chaque ecriture
    /// avance le rang : elle est posterieure a toute capture deja faite.
    pub fn record(&mut self, region: Region) -> Epoch {
        let epoch = Epoch(self.latest.0.saturating_add(1));
        self.latest = epoch;
        self.exact.insert(region, epoch);
        if is_wide(region) {
            self.wide = epoch;
        } else {
            for domain in region.domains() {
                self.by_domain.insert(*domain, epoch);
            }
        }
        epoch
    }

    /// Derniere ecriture qui a pu toucher `region`.
    #[must_use]
    pub fn last_write(&self, region: Region) -> Epoch {
        if is_wide(region) {
            return self.latest;
        }
        let mut last = self.wide;
        if let Some(epoch) = self.exact.get(&region) {
            last = last.max(*epoch);
        }
        match region {
            // Un domaine entier a pu etre touche par n'importe laquelle de ses regions.
            Region::Domain(domain) => {
                if let Some(epoch) = self.by_domain.get(&domain) {
                    last = last.max(*epoch);
                }
            }
            // Une region fine : par une ecriture d'elle-meme ou de son domaine entier.
            _ => {
                for domain in region.domains() {
                    if let Some(epoch) = self.exact.get(&Region::Domain(*domain)) {
                        last = last.max(*epoch);
                    }
                }
            }
        }
        last
    }
}

/// C-23 : verification des buffers d'un commit, dans l'ordre du commit.
#[derive(Debug)]
pub struct ConflictDetector<'a> {
    epochs: &'a EpochTable,
    written: Vec<Region>,
    checks: u64,
    max_checks: u64,
}

impl<'a> ConflictDetector<'a> {
    /// Detecteur d'un commit, sur l'etat des epochs avant ce commit.
    #[must_use]
    pub fn new(epochs: &'a EpochTable, max_checks: u64) -> Self {
        Self {
            epochs,
            written: Vec::new(),
            checks: 0,
            max_checks,
        }
    }

    /// Verifications faites jusqu'ici.
    #[must_use]
    pub fn checks(&self) -> u64 {
        self.checks
    }

    /// Regions ecrites pendant ce commit, dans l'ordre : celles des buffers acceptes et
    /// celles notees par [`Self::note_written`].
    #[must_use]
    pub fn written(&self) -> &[Region] {
        &self.written
    }

    /// Note une ecriture faite pendant ce commit hors des commandes declarees (code de
    /// mod appele par une application) : les buffers suivants qui la touchent sont en
    /// conflit.
    pub fn note_written(&mut self, region: Region) {
        self.written.push(region);
    }

    fn spend(&mut self, n: usize) -> bool {
        self.checks = self.checks.saturating_add(n as u64);
        self.checks <= self.max_checks
    }

    fn already_written(&self, region: Region) -> Option<Region> {
        self.written.iter().copied().find(|w| w.overlaps(region))
    }

    /// Verifie le buffer suivant dans l'ordre du commit ; s'il est accepte, ses ecritures
    /// comptent pour les suivants. Un buffer sans commande n'a aucun effet : accepte.
    pub fn check(&mut self, buffer: &CommandBuffer) -> Verdict {
        let writes = buffer.write_regions();
        if writes.is_empty() {
            return Verdict::Accept;
        }
        let reads = buffer.read_regions();
        let cost = (reads.len() + writes.len()) * (self.written.len() + 2);
        if !self.spend(cost) {
            return Verdict::CheckBudgetExceeded;
        }
        // Les ecritures aussi : un effet calcule sur le snapshot ne doit pas ecraser une
        // modification posterieure, meme d'une region que la tache n'a pas notee lue.
        for region in reads.iter().chain(&writes) {
            if self.epochs.last_write(*region) > buffer.epoch() {
                return Verdict::Stale(*region);
            }
        }
        for region in reads.iter().chain(&writes) {
            if let Some(written) = self.already_written(*region) {
                return Verdict::Conflict(written);
            }
        }
        self.written.extend(writes);
        Verdict::Accept
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::{OrderKey, DEFAULT_MAX_COMMANDS};
    use rfx_model::{BlobRef, Command, DimId, EntityKey, WorkId};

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

    /// Une commande qui ecrit exactement `region` ; sans commande bornee pour elle
    /// (entite, autre domaine), un rappel Java, qui ecrit tout.
    fn writing(region: Region) -> Command {
        match region {
            Region::Chunk { dim, cx, cz } => Command::MarkChunkDirty { dim, cx, cz },
            Region::Domain(Domain::Network) => Command::SendPacket {
                target: rfx_model::PacketTarget::All,
                payload: BlobRef { offset: 0, len: 0 },
            },
            _ => Command::CallbackJava {
                handle: rfx_model::JavaCallbackId(0),
                arg: BlobRef { offset: 0, len: 0 },
            },
        }
    }

    fn buffer(task: u32, epoch: u64, reads: &[Region], writes: &[Region]) -> CommandBuffer {
        let mut b = CommandBuffer::open(
            task,
            WorkId(u64::from(task)),
            Epoch(epoch),
            OrderKey {
                priority: 0,
                key: u64::from(task),
                index: 0,
            },
            DEFAULT_MAX_COMMANDS,
        );
        for r in reads {
            b.note_read(*r).unwrap();
        }
        for w in writes {
            b.push(writing(*w)).unwrap();
        }
        b.seal().unwrap();
        b
    }

    /// T-320 : deux ecritures de la meme region dans un commit : la seconde est rejetee.
    #[test]
    fn write_write_is_always_detected() {
        let epochs = EpochTable::new();
        let mut detector = ConflictDetector::new(&epochs, DEFAULT_MAX_CHECKS);
        assert_eq!(
            detector.check(&buffer(1, 5, &[], &[chunk(0)])),
            Verdict::Accept
        );
        assert_eq!(
            detector.check(&buffer(2, 5, &[], &[chunk(0)])),
            Verdict::Conflict(chunk(0))
        );
        assert_eq!(
            detector.check(&buffer(3, 5, &[], &[chunk(1)])),
            Verdict::Accept
        );
        // Un domaine entier recouvre ses regions, dans les deux sens.
        assert_eq!(
            detector.check(&buffer(4, 5, &[], &[Region::Domain(Domain::WorldBlocks)])),
            Verdict::Conflict(chunk(0))
        );
        assert_eq!(
            detector.check(&buffer(5, 5, &[], &[Region::Domain(Domain::Network)])),
            Verdict::Accept
        );
        // Une modification d'entite n'est pas bornee : elle ecrit tout (ADR-104).
        assert!(matches!(
            detector.check(&buffer(7, 5, &[], &[entity(3)])),
            Verdict::Conflict(_)
        ));
        assert!(matches!(
            detector.check(&buffer(6, 5, &[], &[Region::Any])),
            Verdict::Conflict(_)
        ));
    }

    /// T-321 : une region lue, ecrite apres le snapshot, rend le buffer perime.
    #[test]
    fn a_stale_read_is_detected() {
        let mut epochs = EpochTable::new();
        let first = epochs.record(entity(1));
        epochs.record(Region::Domain(Domain::WorldBlocks));
        let mut detector = ConflictDetector::new(&epochs, DEFAULT_MAX_CHECKS);
        assert_eq!(
            detector.check(&buffer(1, 0, &[entity(1)], &[entity(9)])),
            Verdict::Stale(entity(1))
        );
        assert_eq!(
            detector.check(&buffer(2, epochs.now().0, &[entity(1)], &[chunk(9)])),
            Verdict::Accept,
            "ecrite avant la capture : vue par elle"
        );
        assert_eq!(
            detector.check(&buffer(3, first.0, &[chunk(4)], &[entity(2)])),
            Verdict::Stale(chunk(4)),
            "le domaine entier a ete ecrit apres le snapshot"
        );
    }

    /// R-441, ADR-103 : dans un tick, une ecriture posterieure a la capture perime le
    /// buffer, et une ecriture sans lecture notee n'ecrase rien non plus.
    #[test]
    fn a_write_after_the_capture_is_stale_even_in_the_same_tick() {
        let mut epochs = EpochTable::new();
        epochs.record(entity(7));
        let captured = epochs.now().0;
        epochs.record(entity(7));
        let mut detector = ConflictDetector::new(&epochs, DEFAULT_MAX_CHECKS);
        assert_eq!(
            detector.check(&buffer(1, captured, &[entity(7)], &[entity(7)])),
            Verdict::Stale(entity(7))
        );
        epochs.record(chunk(3));
        let mut detector = ConflictDetector::new(&epochs, DEFAULT_MAX_CHECKS);
        assert_eq!(
            detector.check(&buffer(2, captured, &[], &[chunk(3)])),
            Verdict::Stale(chunk(3)),
            "ecriture aveugle"
        );
    }

    /// R-480, ADR-104 : une ecriture de chunk perime les lecteurs des domaines que le
    /// chunk porte, et inversement.
    #[test]
    fn a_chunk_write_stales_the_domains_it_stores() {
        for domain in [
            Domain::WorldFluids,
            Domain::WorldLighting,
            Domain::ChunkData,
            Domain::BlockEntityState,
        ] {
            let mut epochs = EpochTable::new();
            epochs.record(chunk(0));
            assert!(
                epochs.last_write(Region::Domain(domain)) > Epoch(0),
                "{domain:?}"
            );
            let mut epochs = EpochTable::new();
            epochs.record(Region::Domain(domain));
            assert!(epochs.last_write(chunk(0)) > Epoch(0), "{domain:?}");
        }
    }

    #[test]
    fn a_buffer_without_commands_is_harmless() {
        let mut epochs = EpochTable::new();
        epochs.record(Region::Any);
        let mut detector = ConflictDetector::new(&epochs, DEFAULT_MAX_CHECKS);
        assert_eq!(
            detector.check(&buffer(1, 1, &[Region::Any], &[])),
            Verdict::Accept
        );
    }

    /// T-323 : le cout est borne ; au-dela, le buffer est rejete, jamais accepte sans
    /// verification.
    #[test]
    fn the_check_cost_is_bounded() {
        let epochs = EpochTable::new();
        let mut detector = ConflictDetector::new(&epochs, 50);
        let mut accepted = 0;
        let mut refused = 0;
        for task in 0..100 {
            let b = buffer(
                task,
                1,
                &[entity(1000 + i32::try_from(task).unwrap())],
                &[chunk(i32::try_from(task).unwrap())],
            );
            match detector.check(&b) {
                Verdict::Accept => accepted += 1,
                Verdict::CheckBudgetExceeded => refused += 1,
                other => panic!("{other:?}"),
            }
        }
        assert!(accepted > 0 && refused > 0);
        assert!(detector.checks() > 50, "le depassement est constate");
        assert_eq!(
            detector.written().len(),
            accepted,
            "seuls les acceptes comptent"
        );
    }

    /// Generateur deterministe pour la suite synthetique.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn region(&mut self) -> Region {
            #[allow(clippy::cast_possible_truncation)]
            match self.below(12) {
                0..=3 => chunk(self.below(4) as i32),
                4..=7 => entity(self.below(4) as i32),
                8 => Region::Domain(Domain::WorldBlocks),
                9 => Region::Domain(Domain::EntityState),
                10 => Region::Domain(Domain::Network),
                _ => Region::Any,
            }
        }

        fn regions(&mut self, max: u64) -> Vec<Region> {
            (0..self.below(max + 1)).map(|_| self.region()).collect()
        }
    }

    /// Oracle naif, ecrit a part : un buffer est sain si aucune ecriture passee posterieure
    /// a son snapshot ne recouvre une region qu'il lit ou ecrit, et si aucun buffer accepte
    /// avant lui dans le commit n'ecrit une region qu'il lit ou ecrit.
    fn oracle_sound(
        history: &[(Region, u64)],
        accepted: &[CommandBuffer],
        candidate: &CommandBuffer,
    ) -> bool {
        if candidate.commands().is_empty() {
            return true;
        }
        let epoch = candidate.epoch().0;
        let touched: Vec<Region> = candidate
            .read_regions()
            .iter()
            .copied()
            .chain(candidate.commands().iter().map(Command::written))
            .collect();
        let stale = touched.iter().any(|region| {
            history
                .iter()
                .any(|(written, at)| *at > epoch && written.overlaps(*region))
        });
        let conflict = accepted.iter().any(|earlier| {
            earlier
                .commands()
                .iter()
                .any(|c| touched.iter().any(|t| c.written().overlaps(*t)))
        });
        !stale && !conflict
    }

    /// T-322 : aucun faux negatif sur 10 000 cas synthetiques. Chaque cas : un passe
    /// d'ecritures datees, puis un commit de plusieurs buffers. Tout buffer accepte par le
    /// detecteur doit etre sain selon l'oracle ; et l'oracle ne doit refuser aucun buffer
    /// que le detecteur accepte. Les faux positifs sont comptes.
    #[test]
    fn no_false_negative_on_ten_thousand_synthetic_cases() {
        let mut rng = Rng(0x5DEE_CE66_D1CE_4E5B);
        let mut false_positives = 0_u32;
        let mut decisions = 0_u32;
        for _ in 0..10_000 {
            let mut epochs = EpochTable::new();
            let mut history = Vec::new();
            for _ in 0..rng.below(4) {
                let region = rng.region();
                let at = epochs.record(region).0;
                history.push((region, at));
            }
            let mut detector = ConflictDetector::new(&epochs, DEFAULT_MAX_CHECKS);
            let mut accepted: Vec<CommandBuffer> = Vec::new();
            for task in 0..(1 + rng.below(5)) {
                let reads = rng.regions(3);
                let writes = rng.regions(3);
                #[allow(clippy::cast_possible_truncation)]
                let candidate = buffer(task as u32, rng.below(5), &reads, &writes);
                let sound = oracle_sound(&history, &accepted, &candidate);
                decisions += 1;
                match detector.check(&candidate) {
                    Verdict::Accept => {
                        assert!(sound, "faux negatif : {candidate:?}");
                        accepted.push(candidate);
                    }
                    Verdict::CheckBudgetExceeded => panic!("plafond atteint"),
                    _ => {
                        if sound {
                            false_positives += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(false_positives, 0, "sur {decisions} decisions");
    }
}
