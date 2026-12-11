//! C-09 cote runtime : ouvrir la base des unites de travail, lui confier ce que le
//! profileur decouvre et mesure, la fermer a l'arret.
//!
//! Cahier des charges : PARTIE 5.9 (R-360 a R-362), PARTIE 5.46 (R-690), DM-05.
//! Decision : ADR-049. Maturite : `STABLE`.
//!
//! # Rien de lourd sous le verrou
//!
//! Tout appel au runtime passe par le verrou que le tick partage. La base vit donc sur
//! son propre fil (`RFX-IO`) ; ici, on ne fait que lui confier des lots :
//!
//! - les descripteurs des unites de travail enregistrees depuis le lot precedent ;
//! - les dynamiques que le profileur a modifiees depuis le lot precedent, collectees par
//!   tranches de [`SYNC_SLICE`] entrees. L'appelant rend le verrou entre deux tranches :
//!   le tick n'attend jamais plus d'une tranche, quelle que soit la taille de la base ;
//! - les enregistrements neufs, prepares par les memes tranches : au premier lot, toutes
//!   les unites de la partie attendent a la fois.
//!
//! Le lot n'est confie que complet, en un seul envoi : tant qu'il se prepare, tout reste
//! dans [`DbLink`], et la fermeture le reprend. Le fichier, lui, est ecrit d'un bloc par
//! le fil de la base.
//!
//! # Avant l'ouverture
//!
//! Java ouvre la base quand il a calcule l'environnement — sur un fil a lui, car hacher
//! les jars prend du temps. Les unites enregistrees avant sont gardees en attente, au
//! plus `max_workloads`, puis confiees au premier lot.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use rfx_cache::{
    AnalysisUpdate, DbConfig, DbService, DynamicsUpdate, Executor, StdFileSystem, SyncBatch,
    WorkloadRecord,
};
use rfx_model::{
    DbOpen, DbStatus, Fingerprint, HardwareClass, PersistedAnalysis, RuntimeConfig, WorkDescriptor,
    WorkId,
};
use rfx_profiler::WorkloadStore;
use xxhash_rust::xxh3::xxh3_64;

/// Nom du fichier de la base, dans le repertoire fourni par Java (PARTIE 4.18).
pub const FILE_NAME: &str = "workload.db";

/// Entrees du profileur parcourues par tranche de collecte.
pub const SYNC_SLICE: u32 = 512;

/// Attente au plus de l'ecriture finale a l'arret.
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

/// Empreinte de l'environnement courant (DM-05, R-360).
///
/// Les chaines venues de Java sont hachees ici ; la liste des mods est triee avant,
/// pour que l'ordre de leur chargement ne change rien. La configuration entiere entre
/// dans l'empreinte : changer une option invalide la base, ce qui est plus prudent que
/// de deviner lesquelles comptent (UNKNOWN = CONSERVATIVE).
///
/// Les champs propres a une unite de travail (`owner_mod_hash`, `bytecode_hash`,
/// `deps_bytecode_hash`) restent nuls : rien ne les calcule encore. Une mise a jour de
/// mod change sa version, donc `mod_set_hash`, et invalide la base entiere.
#[must_use]
pub fn environment(open: &DbOpen, config: &RuntimeConfig, hardware: &HardwareClass) -> Fingerprint {
    let mut mods = open.mods.clone();
    mods.sort_unstable();
    mods.dedup();
    let config_hash = rfx_model::to_cbor(config).map_or(0, |bytes| xxh3_64(&bytes));
    Fingerprint {
        schema_version: u16::try_from(rfx_model::MODEL_SCHEMA_VERSION).unwrap_or(u16::MAX),
        rfx_version: rfx_version(),
        mc_version: xxh3_64(open.minecraft.as_bytes()),
        forge_version: xxh3_64(open.forge.as_bytes()),
        mod_set_hash: xxh3_64(mods.join("\n").as_bytes()),
        jvm_hash: xxh3_64(open.java.as_bytes()),
        hw_class_hash: hardware.class_hash(),
        config_hash,
        ..Fingerprint::default()
    }
}

/// Version du paquet, `[majeure, mineure, correctif]`.
fn rfx_version() -> [u8; 3] {
    let mut parts = env!("CARGO_PKG_VERSION")
        .split('.')
        .map(|part| part.parse::<u8>().unwrap_or(u8::MAX));
    [
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ]
}

/// Pourquoi l'ouverture a ete refusee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRefused {
    /// La base est deja ouverte.
    AlreadyOpen,
    /// Le repertoire est vide.
    NoDirectory,
}

/// Collecte en cours.
#[derive(Debug)]
struct Cycle {
    /// Prochain identifiant de sonde a parcourir.
    next: u32,
    /// Tick du profileur au debut de la collecte.
    until: u64,
    /// Dynamiques collectees.
    updates: Vec<DynamicsUpdate>,
    /// Descripteurs preleves une fois la table parcourue, a preparer par tranches ;
    /// `None` tant qu'elle ne l'est pas. Ceux notes ensuite iront au lot suivant : leurs
    /// dynamiques ne sont pas dans celui-ci.
    staged: Option<VecDeque<WorkDescriptor>>,
    /// Enregistrements deja prepares.
    records: Vec<WorkloadRecord>,
    /// Faits d'analyse preleves avec les descripteurs.
    analyses: Vec<AnalysisUpdate>,
}

impl Cycle {
    /// Descripteurs preleves et pas encore confies.
    fn held(&self) -> usize {
        self.records.len() + self.staged.as_ref().map_or(0, VecDeque::len)
    }
}

/// Lien entre le runtime et la base.
#[derive(Debug)]
pub struct DbLink {
    enabled: bool,
    /// Coupee apres des panics repetees (ADR-110) : plus rien n'est note ni ecrit.
    suspended: bool,
    max_entries: usize,
    service: Option<DbService>,
    environment: Fingerprint,
    pending: Vec<WorkDescriptor>,
    /// Faits d'analyse a confier au prochain lot (ADR-064).
    analyses: Vec<AnalysisUpdate>,
    cycle: Option<Cycle>,
    /// Dynamiques du dernier lot prepare, pour reserver le suivant.
    last_updates: usize,
    /// Les dynamiques vues jusqu'a ce tick sont deja confiees.
    synced_through: u64,
    syncs: u64,
    handed_back: u64,
    pending_dropped: u64,
    open_failures: u64,
    /// Ou s'execute la base : l'ordonnanceur (ADR-061), a defaut un fil dedie.
    executor: Option<Arc<dyn Executor>>,
    /// Panics du fil dedie, a imputer par le runtime (R-523, ADR-110).
    panics: Arc<AtomicU64>,
}

impl DbLink {
    /// Executeur de secours, quand l'ordonnanceur n'a pas demarre.
    pub(crate) fn fallback_executor(&self) -> std::io::Result<Arc<dyn Executor>> {
        Ok(Arc::new(rfx_cache::ThreadExecutor::counting(
            rfx_cache::service::THREAD_NAME,
            Arc::clone(&self.panics),
        )?))
    }

    /// Compte dans `panics` les travaux en panic du fil dedie. A donner avant
    /// l'ouverture.
    pub fn count_panics(&mut self, panics: Arc<AtomicU64>) {
        self.panics = panics;
    }

    /// Fait executer la base par `executor` plutot que par un fil dedie (ADR-061). A
    /// donner avant l'ouverture.
    pub fn use_executor(&mut self, executor: Arc<dyn Executor>) {
        self.executor = Some(executor);
    }

    /// Lien ferme, d'apres la configuration.
    #[must_use]
    pub fn new(config: &RuntimeConfig) -> Self {
        Self {
            enabled: config.cache_enabled,
            suspended: false,
            max_entries: config.profiler_max_workloads as usize,
            service: None,
            environment: Fingerprint::default(),
            pending: Vec::new(),
            analyses: Vec::new(),
            cycle: None,
            last_updates: 0,
            synced_through: 0,
            syncs: 0,
            handed_back: 0,
            pending_dropped: 0,
            open_failures: 0,
            executor: None,
            panics: Arc::default(),
        }
    }

    /// Cesse de noter et d'ecrire jusqu'a la fin de la partie, fermeture comprise : apres
    /// des panics repetees, le fichier reste tel quel (UNKNOWN = CONSERVATIVE, ADR-110).
    pub fn suspend(&mut self) {
        self.suspended = true;
        self.pending.clear();
        self.analyses.clear();
        self.cycle = None;
    }

    /// `true` une fois la base ouverte.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.service.is_some()
    }

    /// Note une unite de travail enregistree, pour le prochain lot.
    pub fn note(&mut self, descriptor: &WorkDescriptor) {
        if !self.enabled || self.suspended {
            return;
        }
        if self.waiting() >= self.max_entries {
            self.pending_dropped = self.pending_dropped.saturating_add(1);
            return;
        }
        self.pending.push(descriptor.clone());
    }

    /// Descripteurs pas encore confies au fil de la base, cycle en cours compris.
    fn waiting(&self) -> usize {
        self.pending.len() + self.cycle.as_ref().map_or(0, Cycle::held)
    }

    /// Abandonne la collecte en cours et remet en attente, a leur place, ce qu'elle
    /// avait preleve. Les dynamiques seront collectees de nouveau, `synced_through`
    /// n'ayant pas avance.
    fn abandon_cycle(&mut self) {
        let Some(cycle) = self.cycle.take() else {
            return;
        };
        let mut pending: Vec<WorkDescriptor> = cycle
            .records
            .into_iter()
            .map(|record| record.descriptor)
            .chain(cycle.staged.into_iter().flatten())
            .collect();
        pending.append(&mut self.pending);
        self.pending = pending;
        let mut analyses = cycle.analyses;
        analyses.append(&mut self.analyses);
        self.analyses = analyses;
    }

    /// Note des faits d'analyse a ecrire au prochain lot (ADR-064). Au-dela de
    /// `max_workloads` en attente, les plus recents sont perdus : l'unite sera
    /// analysee de nouveau a la partie suivante.
    pub fn note_analyses(&mut self, analyses: Vec<(WorkId, PersistedAnalysis)>) {
        if !self.enabled || self.suspended {
            return;
        }
        for (id, analysis) in analyses {
            if self.analyses.len() >= self.max_entries {
                self.pending_dropped = self.pending_dropped.saturating_add(1);
                continue;
            }
            self.analyses.push(AnalysisUpdate {
                id,
                analysis: Some(analysis),
            });
        }
    }

    /// Analyses relues au demarrage, rendues une seule fois (ADR-064).
    pub fn take_restored(&mut self) -> Option<Vec<(WorkId, PersistedAnalysis)>> {
        self.service.as_ref().and_then(DbService::take_restored)
    }

    /// Ouvre la base : demarre le fil, qui la relit en arriere-plan. Sans effet si
    /// `cache.enabled` vaut `false`.
    ///
    /// # Errors
    ///
    /// [`OpenRefused`] si la base est deja ouverte ou si le repertoire est vide. Un fil
    /// impossible a creer n'est pas une erreur de l'appelant : la base reste fermee et
    /// l'echec est compte (`open_failures`).
    pub fn open(
        &mut self,
        open: &DbOpen,
        environment: Fingerprint,
        max_bytes: usize,
    ) -> Result<(), OpenRefused> {
        if !self.enabled || self.suspended {
            return Ok(());
        }
        if self.service.is_some() {
            return Err(OpenRefused::AlreadyOpen);
        }
        if open.dir.is_empty() {
            return Err(OpenRefused::NoDirectory);
        }
        let config = DbConfig {
            path: PathBuf::from(&open.dir).join(FILE_NAME),
            environment,
            max_entries: self.max_entries,
            max_bytes,
        };
        let executor = match &self.executor {
            Some(executor) => Ok(Arc::clone(executor)),
            None => self.fallback_executor(),
        };
        let started =
            executor.map(|executor| DbService::start_on(Arc::new(StdFileSystem), config, executor));
        match started {
            Ok(service) => {
                self.environment = environment;
                self.service = Some(service);
            }
            Err(_) => self.open_failures = self.open_failures.saturating_add(1),
        }
        Ok(())
    }

    /// Avance la collecte d'une tranche. Quand elle est complete, confie le lot.
    ///
    /// Renvoie `true` si le cycle est termine (ou s'il n'y a rien a faire), `false`
    /// s'il reste des tranches : l'appelant rend le verrou puis rappelle.
    pub fn sync_step(&mut self, store: &WorkloadStore, tick: u64, max_bytes: usize) -> bool {
        self.sync_slice(store, tick, max_bytes, SYNC_SLICE)
    }

    fn sync_slice(
        &mut self,
        store: &WorkloadStore,
        tick: u64,
        max_bytes: usize,
        slice: u32,
    ) -> bool {
        if self.service.is_none() || self.suspended {
            return true;
        }
        let Some((until, batch)) = self.collect_slice(store, tick, max_bytes, slice) else {
            return false;
        };
        let Some(service) = &self.service else {
            return true;
        };
        match service.sync(batch) {
            Ok(()) => {
                self.synced_through = until;
                self.syncs = self.syncs.saturating_add(1);
            }
            Err(rejected) => {
                // Les descripteurs reviennent en attente ; les dynamiques seront
                // collectees de nouveau, `synced_through` n'ayant pas avance.
                self.handed_back = self.handed_back.saturating_add(1);
                self.pending.extend(
                    rejected
                        .batch
                        .new_records
                        .into_iter()
                        .map(|record| record.descriptor),
                );
                // Avant celles notees depuis : la plus recente reste la derniere appliquee.
                let newer = std::mem::replace(&mut self.analyses, rejected.batch.analyses);
                self.analyses.extend(newer);
            }
        }
        true
    }

    /// Avance la collecte d'au plus `slice` unites, parcourues ou preparees. Complete,
    /// elle rend le lot et le tick jusqu'auquel il couvre ; `None` s'il reste des
    /// tranches.
    fn collect_slice(
        &mut self,
        store: &WorkloadStore,
        tick: u64,
        max_bytes: usize,
        slice: u32,
    ) -> Option<(u64, SyncBatch)> {
        // Reserve d'un coup : une dynamique pese plus d'un kibioctet, et agrandir le
        // tampon en cours de route le recopierait sous le verrou. La taille attendue est
        // celle du lot precedent, a une tranche pres ; toute la table au premier.
        let expected = if self.syncs == 0 {
            store.allocated_count()
        } else {
            store
                .allocated_count()
                .min(self.last_updates.saturating_add(SYNC_SLICE as usize))
        };
        let cycle = self.cycle.get_or_insert_with(|| Cycle {
            next: 0,
            until: tick,
            updates: Vec::with_capacity(expected),
            staged: None,
            records: Vec::new(),
            analyses: Vec::new(),
        });
        let mut budget = slice;
        if cycle.staged.is_none() {
            let end = u32::try_from(store.allocated_count()).unwrap_or(u32::MAX);
            let stop = cycle.next.saturating_add(budget).min(end);
            for probe_id in cycle.next..stop {
                if let Some(entry) = store.get(probe_id) {
                    if entry.dynamics.last_seen_tick > self.synced_through {
                        cycle.updates.push(DynamicsUpdate {
                            id: entry.work_id,
                            dynamics: entry.dynamics,
                        });
                    }
                }
            }
            budget -= stop.saturating_sub(cycle.next);
            cycle.next = stop;
            if stop < end {
                return None;
            }
            // Preleves apres le parcours : toute unite dont les dynamiques viennent
            // d'etre collectees a son descripteur dans ce lot ou dans un precedent.
            let staged = VecDeque::from(std::mem::take(&mut self.pending));
            cycle.records.reserve_exact(staged.len());
            cycle.staged = Some(staged);
            cycle.analyses = std::mem::take(&mut self.analyses);
        }

        let environment = self.environment;
        let staged = cycle.staged.as_mut()?;
        let count = staged.len().min(budget as usize);
        cycle.records.extend(
            staged
                .drain(..count)
                .map(|descriptor| WorkloadRecord::new(descriptor, environment)),
        );
        if !staged.is_empty() {
            return None;
        }

        let cycle = self.cycle.take()?;
        self.last_updates = cycle.updates.len();
        let batch = SyncBatch {
            new_records: cycle.records,
            updates: cycle.updates,
            analyses: cycle.analyses,
            max_bytes: Some(max_bytes),
        };
        Some((cycle.until, batch))
    }

    /// Ferme la base : confie un dernier lot complet, puis attend son ecriture, le tout
    /// au plus `timeout`. A appeler hors du verrou du runtime. Renvoie `false` si le
    /// delai est depasse.
    pub fn close(
        &mut self,
        store: &WorkloadStore,
        tick: u64,
        max_bytes: usize,
        timeout: Duration,
    ) -> bool {
        let Some(service) = self.service.take() else {
            return true;
        };
        if self.suspended {
            // La fermeture d'un `DbService`, `Drop` compris, ecrit : il est abandonne.
            std::mem::forget(service);
            return true;
        }
        // Une collecte en cours est reprise du debut ; le dernier lot n'est pas soumis
        // comme les autres, une file pleine le rendrait sans cycle suivant.
        self.abandon_cycle();
        match self.collect_slice(store, tick, max_bytes, u32::MAX) {
            Some((_, last)) => service.close_with(last, timeout),
            None => service.close(timeout),
        }
    }

    /// Memoire estimee de la base, en octets.
    #[must_use]
    pub fn estimated_bytes(&self) -> u64 {
        self.service
            .as_ref()
            .map_or(0, |service| service.stats().estimated_bytes)
    }

    /// Etat publie (`rfx.db.*`).
    #[must_use]
    pub fn status(&self) -> DbStatus {
        let mut status = DbStatus {
            enabled: self.enabled,
            open: self.service.is_some(),
            open_failures: self.open_failures,
            syncs: self.syncs,
            handed_back: self.handed_back,
            pending: self.waiting() as u64,
            pending_dropped: self.pending_dropped,
            disabled: self.suspended,
            ..DbStatus::default()
        };
        if let Some(service) = &self.service {
            let stats = service.stats();
            status.load = stats.load.code();
            status.loaded_entries = stats.loaded_entries;
            status.rejected_entries = stats.rejected_entries;
            status.entries = stats.entries;
            status.estimated_bytes = stats.estimated_bytes;
            status.evictions = stats.evictions;
            status.writes = stats.writes;
            status.write_failures = stats.write_failures;
            status.persist_ms = stats.last_persist_ms;
            status.disabled = stats.disabled || self.suspended;
        }
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> DbOpen {
        DbOpen {
            schema: rfx_model::MODEL_SCHEMA_VERSION,
            dir: "cache".to_owned(),
            minecraft: "1.20.1".to_owned(),
            forge: "47.4.0".to_owned(),
            java: "17.0.12 (Test)".to_owned(),
            mods: vec!["alpha@1.0@aa".to_owned(), "beta@2.0@bb".to_owned()],
        }
    }

    fn fingerprint(open: &DbOpen, config: &RuntimeConfig) -> Fingerprint {
        environment(open, config, &HardwareClass::default())
    }

    /// R-360 : l'ordre de chargement des mods ne change pas l'empreinte ; chaque entree
    /// de l'environnement, si.
    #[test]
    fn the_environment_follows_every_input_but_not_the_mod_order() {
        let config = RuntimeConfig::default();
        let base = fingerprint(&open(), &config);

        let mut reordered = open();
        reordered.mods.reverse();
        assert_eq!(fingerprint(&reordered, &config), base, "ordre des mods");

        type Change = fn(&mut DbOpen);
        let variants: [(&str, Change); 4] = [
            ("minecraft", |o| o.minecraft.push('x')),
            ("forge", |o| o.forge.push('x')),
            ("java", |o| o.java.push('x')),
            ("mods", |o| o.mods[0] = "alpha@1.1@aa".to_owned()),
        ];
        for (name, change) in variants {
            let mut changed = open();
            change(&mut changed);
            assert!(
                !fingerprint(&changed, &config).same_environment(&base),
                "{name}"
            );
        }

        let other_config = RuntimeConfig {
            cache_max_memory_mb: 64,
            ..RuntimeConfig::default()
        };
        assert!(
            !fingerprint(&open(), &other_config).same_environment(&base),
            "configuration"
        );
        let other_hardware = HardwareClass {
            physical_cores: 64,
            ..HardwareClass::default()
        };
        assert!(
            !environment(&open(), &config, &other_hardware).same_environment(&base),
            "materiel"
        );
    }

    /// R-692 : une relecture refusee par le systeme — ici un repertoire a la place du
    /// fichier — se lit dans le statut publie : relecture refusee, ecriture desactivee.
    #[test]
    fn a_refused_load_is_published_as_a_disabled_write() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rfx-core-refused-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(dir.join(FILE_NAME)).expect("repertoire");
        let mut link = DbLink::new(&RuntimeConfig::default());
        let mut opened = open();
        opened.dir = dir.to_string_lossy().into_owned();
        link.open(&opened, Fingerprint::default(), usize::MAX)
            .expect("ouverte");
        let service = link.service.as_ref().expect("service");
        assert!(service.flush(Duration::from_secs(30)));
        let status = link.status();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            (status.load, status.disabled, status.writes),
            (5, true, 0),
            "{status:?}"
        );
    }

    /// Executeur qui refuse tout, comme le pool en serie (ADR-061).
    #[derive(Debug)]
    struct Refusing;

    impl Executor for Refusing {
        fn execute(&self, work: rfx_cache::Work) -> Result<(), rfx_cache::Work> {
            Err(work)
        }
    }

    /// Un lot refuse revient avant ce qui a ete note pendant sa preparation : la plus
    /// recente analyse d'une unite reste la derniere appliquee.
    #[test]
    fn a_rejected_batch_goes_back_before_newer_analyses() {
        let store = rfx_profiler::Profiler::new(rfx_profiler::ProfilerConfig::default());
        let mut link = DbLink::new(&RuntimeConfig::default());
        link.use_executor(Arc::new(Refusing));
        let mut opened = open();
        opened.dir = std::env::temp_dir()
            .join(format!("rfx-core-order-{}", std::process::id()))
            .to_string_lossy()
            .into_owned();
        link.open(&opened, Fingerprint::default(), usize::MAX)
            .expect("ouverte");
        let note = |link: &mut DbLink, name: &str| {
            link.note(&WorkDescriptor {
                method_name: name.to_owned(),
                ..WorkDescriptor::default()
            });
        };
        let analysis = |stamp: u64| PersistedAnalysis {
            stamp,
            bytecode_hash: None,
            nodes: 0,
            resolved_calls: 0,
            unresolved_calls: 0,
            graph_truncated: false,
            reflection: false,
            recursive_root: false,
            rounds: 0,
            calls: Vec::new(),
            depth: 0,
            truncated: false,
            external_locks: None,
            reads: rfx_model::AccessSet::default(),
            writes: rfx_model::AccessSet::default(),
            side_effects: rfx_model::SideEffectSet::default(),
            locks: false,
            thread: rfx_model::ThreadFacts::default(),
            determinism: rfx_model::DeterminismFacts::default(),
            may_be_dispatched: false,
        };
        for unit in 0..rfx_cache::service::QUEUE_CAPACITY {
            note(&mut link, &format!("filler{unit}"));
            assert!(link.sync_step(store.store(), 1, usize::MAX));
        }
        note(&mut link, "first");
        note(&mut link, "second");
        link.note_analyses(vec![(WorkId(1), analysis(1))]);
        assert!(
            !link.sync_slice(store.store(), 1, usize::MAX, 1),
            "il reste des descripteurs a preparer"
        );
        link.note_analyses(vec![(WorkId(2), analysis(2))]);
        while !link.sync_slice(store.store(), 1, usize::MAX, 1) {}

        assert_eq!(link.status().handed_back, 1);
        let order: Vec<u128> = link
            .analyses
            .iter()
            .map(|update| u128::from(update.id.0))
            .collect();
        assert_eq!(order, [1, 2]);
    }

    /// ADR-061 : pool en serie et file pleine a la fermeture, le dernier lot est quand
    /// meme ecrit ; une fermeture qui annonce un succes n'a rien perdu.
    #[test]
    fn closing_with_a_full_queue_still_writes_the_last_batch() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rfx-core-full-{}-{unique}", std::process::id()));
        let store = rfx_profiler::Profiler::new(rfx_profiler::ProfilerConfig::default());
        let mut link = DbLink::new(&RuntimeConfig::default());
        link.use_executor(Arc::new(Refusing));
        let mut opened = open();
        opened.dir = dir.to_string_lossy().into_owned();
        link.open(&opened, Fingerprint::default(), usize::MAX)
            .expect("ouverte");

        let units = rfx_cache::service::QUEUE_CAPACITY + 1;
        for unit in 0..units {
            link.note(&WorkDescriptor {
                method_name: format!("method{unit}"),
                ..WorkDescriptor::default()
            });
            if unit + 1 < units {
                assert!(link.sync_step(store.store(), 1, usize::MAX));
            }
        }
        assert_eq!(link.status().handed_back, 0, "la file est juste pleine");

        let closed = link.close(store.store(), 1, usize::MAX, Duration::from_secs(5));
        let written = std::fs::read(dir.join(FILE_NAME));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(closed, "fermeture reussie");
        let decoded = rfx_cache::file::decode(&written.expect("fichier")).expect("lisible");
        assert_eq!(decoded.records.len(), units, "le dernier lot compris");
    }

    /// Base ouverte dans un repertoire neuf, `units` descripteurs en attente.
    fn opened_with_pending(tag: &str, units: usize) -> (std::path::PathBuf, DbLink) {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rfx-core-{tag}-{}-{unique}", std::process::id()));
        let mut link = DbLink::new(&RuntimeConfig::default());
        let mut opened = open();
        opened.dir = dir.to_string_lossy().into_owned();
        link.open(&opened, Fingerprint::default(), usize::MAX)
            .expect("ouverte");
        for unit in 0..units {
            link.note(&WorkDescriptor {
                method_name: format!("method{unit}"),
                ..WorkDescriptor::default()
            });
        }
        (dir, link)
    }

    fn written_records(dir: &std::path::Path) -> usize {
        let bytes = std::fs::read(dir.join(FILE_NAME)).expect("fichier");
        let _ = std::fs::remove_dir_all(dir);
        rfx_cache::file::decode(&bytes)
            .expect("lisible")
            .records
            .len()
    }

    /// R-707 : un appel prepare au plus une tranche d'enregistrements neufs, meme quand
    /// toutes les unites de la partie attendent leur premier lot.
    #[test]
    fn new_records_are_prepared_by_slices() {
        let (dir, mut link) = opened_with_pending("slices", 10);
        let store = rfx_profiler::Profiler::new(rfx_profiler::ProfilerConfig::default());
        let steps: Vec<bool> = (0..3)
            .map(|_| link.sync_slice(store.store(), 1, usize::MAX, 4))
            .collect();
        assert_eq!(steps, [false, false, true]);
        assert_eq!(link.status().syncs, 1, "un seul lot");
        assert!(link.close(store.store(), 1, usize::MAX, Duration::from_secs(30)));
        assert_eq!(written_records(&dir), 10);
    }

    /// Fermeture au milieu de la preparation : rien de ce qui etait en cours n'est perdu.
    #[test]
    fn closing_in_the_middle_of_a_cycle_writes_everything() {
        let (dir, mut link) = opened_with_pending("midcycle", 10);
        let store = rfx_profiler::Profiler::new(rfx_profiler::ProfilerConfig::default());
        assert!(!link.sync_slice(store.store(), 1, usize::MAX, 4));
        assert_eq!(
            link.status().pending,
            10,
            "preparees ou non, elles attendent"
        );
        link.note(&WorkDescriptor {
            method_name: "late".to_owned(),
            ..WorkDescriptor::default()
        });
        assert!(link.close(store.store(), 1, usize::MAX, Duration::from_secs(30)));
        assert_eq!(written_records(&dir), 11);
    }

    /// Avant l'ouverture, l'attente est bornee ; base desactivee, rien n'est garde.
    #[test]
    fn pending_descriptors_are_bounded() {
        let mut link = DbLink::new(&RuntimeConfig {
            profiler_max_workloads: 2,
            ..RuntimeConfig::default()
        });
        for _ in 0..5 {
            link.note(&WorkDescriptor::default());
        }
        let status = link.status();
        assert_eq!((status.pending, status.pending_dropped), (2, 3));

        let mut disabled = DbLink::new(&RuntimeConfig {
            cache_enabled: false,
            ..RuntimeConfig::default()
        });
        disabled.note(&WorkDescriptor::default());
        assert_eq!(disabled.status().pending, 0);
        assert_eq!(disabled.open(&open(), Fingerprint::default(), 1), Ok(()));
        assert!(!disabled.is_open());
    }
}
