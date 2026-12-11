//! C-27 : etat global du runtime natif et confinement des pannes.
//!
//! Cahier des charges : PARTIE 5.27. Exigences : R-520 (instance unique), R-521
//! (handle opaque valide), R-523 (comptage des panics), halt d'urgence.
//! Maturite : `STABLE`.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use rfx_memory::probe_buffer::DEFAULT_BUFFER_BYTES;
use rfx_memory::{MemoryBudget, Pool, ProbeBufferPool};
use rfx_model::{
    AnalysisStatus, ComponentStatus, DbOpen, HardwareClass, Maturity, ProbeCoverage, ProbeStatus,
    RuntimeConfig, RuntimeStatus, SchedulerStatus, Side, Subsystem, TickStatus, WorkDescriptor,
};
pub use rfx_profiler::store::{HotScan, TopScan};
use rfx_profiler::{Profiler, ProfilerConfig, TickCost};
use rfx_scheduler::{Scheduler, SchedulerConfig};

use crate::analysis::{Analysis, HotWorkload, StagedRoot, ROOTS_PER_REFILL};
use crate::background::SchedulerExecutor;
use crate::db::DbLink;
use crate::error::ErrorCode;
use crate::faults::FaultLedger;
use crate::hw::ThreadClock;
use crate::publication::{PublicationScan, PUBLICATION_SLICE};
use crate::state::RuntimeState;
use crate::tick::{EndWork, LockUse, TickPhase, TickWindow};

/// Unites vues par tranche du choix des racines, sous le verrou.
const ROOTS_SLICE: usize = 1_024;

/// Unites parcourues ou relevees par tranche du classement, sous le verrou.
const TOP_SLICE: usize = 512;

/// Un choix des racines a mener par [`Runtime::hot_workloads_step`].
#[must_use]
pub fn hot_scan() -> HotScan {
    HotScan::new(ROOTS_PER_REFILL)
}

/// Version de l'ABI implementee par ce binaire (IF-01, `RFX_ABI_VERSION`).
pub const ABI_VERSION: u32 = 1;

/// Fenetre glissante d'observation des panics pour le halt d'urgence.
const PANIC_WINDOW: Duration = Duration::from_secs(60);

/// Nombre de panics dans [`PANIC_WINDOW`] au-dela duquel le runtime s'arrete.
const PANICS_BEFORE_HALT: usize = 10;

/// Plafond de threads dotes d'un tampon de profilage.
///
/// Un modpack peut creer beaucoup de threads ; suivre chacun d'eux ferait croitre la
/// memoire native sans borne, ce qu'interdit R-533. Au-dela, les threads
/// supplementaires ne sont pas sondes et le refus est compte.
const MAX_PROBED_THREADS: usize = 64;

/// Etat global du runtime natif.
///
/// La base des unites de travail (`store` en PARTIE 5.27) est le champ `db`. Les champs
/// `scheduler`, `decision`, `telemetry` et `caches` apparaitront au jalon qui implemente
/// les composants correspondants.
/// Ils ne sont pas declares ici tant qu'ils n'existent pas : un champ vide serait une
/// fiction au sens du contrat agent 3.1.
#[derive(Debug)]
pub struct Runtime {
    config: RuntimeConfig,
    hardware: HardwareClass,
    coverage: ProbeCoverage,
    state: RuntimeState,
    panics: u64,
    recent_panics: Vec<Instant>,
    /// Panics par sous-systeme et desactivations (R-523, ADR-110).
    faults: FaultLedger,
    /// Panics des travaux confies aux workers, et celles deja imputees.
    worker_panics: Arc<AtomicU64>,
    worker_panics_seen: u64,
    tick_window: TickWindow,
    /// Temps processeur du fil appelant ; `None` tant qu'il n'est pas etalonne.
    thread_clock: Option<ThreadClock>,
    budget: MemoryBudget,
    probe_buffers: ProbeBufferPool,
    probe_records_consumed: u64,
    profiler: Profiler,
    /// Instant d'ouverture du tick precedent, pour mesurer la periode reelle.
    ///
    /// La periode n'est pas la duree du tick : entre deux ticks, le serveur dort. Le
    /// budget « part d'un cœur » du profiler se calcule sur la periode, celui de MSPT
    /// sur la duree utile (C-05).
    last_tick_begin: Option<Instant>,
    /// Duree ecoulee entre les deux dernieres ouvertures de tick, en nanosecondes.
    last_period_ns: u64,
    /// Temps passe dans le profilage pendant le tick courant, en nanosecondes.
    profiling_ns_this_tick: u64,
    /// Depassements du budget de profilage constates (`E-1201`).
    profiler_over_budget: u64,
    /// Table des niveaux prete a partir vers Java, en attente d'etre reclamee.
    ///
    /// Le protocole FFI se fait en deux temps — demander la taille, puis le contenu —
    /// et le profiler ne signale un changement qu'une fois. Sans cette file d'attente,
    /// la premiere etape consommerait le changement et la seconde ne rendrait rien.
    pending_levels: Option<Vec<u8>>,
    /// Charge externe relevee cote Java (R-421, ADR-046).
    scheduler: SchedulerStatus,
    /// Ordonnanceur des travaux internes (C-17, ADR-061) ; absent s'il n'a pas pu
    /// demarrer : la base tourne alors sur un fil dedie.
    pool: Option<Arc<Scheduler>>,
    /// Base des unites de travail (C-09, ADR-049).
    db: DbLink,
    /// Analyse statique (C-07, ADR-051), sous son propre verrou : un graphe se
    /// construit sans tenir celui que partage le tick.
    analysis: Arc<Mutex<Analysis>>,
    /// Methodes sondees depuis le dernier pas d'analyse, a lui confier.
    analysis_staging: Vec<StagedRoot>,
    /// Identite des unites sondees, pour les selecteurs de `[overrides]` (ADR-067).
    /// Bornee comme le registre du profileur : une entree par sonde accordee.
    identities: std::collections::HashMap<rfx_model::WorkId, WorkDescriptor>,
    /// Regles de l'utilisateur, lues de `[overrides]` au demarrage (C-33).
    user_rules: Vec<rfx_decision::UserRule>,
    /// Dernier etat publie par l'analyse.
    analysis_status: AnalysisStatus,
    /// Decompte des decisions calculees, refait a chaque publication de l'analyse.
    decision_status: rfx_model::DecisionStatus,
    /// Strategie tenue par chaque unite decrite (R-412, FM-21).
    tenures: std::collections::HashMap<rfx_model::WorkId, rfx_decision::Tenure>,
    /// Changements de strategie tenue depuis le demarrage.
    decision_changes: u64,
    /// Octets de l'analyse comptes dans le budget natif (`Pool::Runtime`).
    analysis_reserved: u64,
    /// Etalonnage A/A de la chaine de mesure (ADR-069).
    calibration: crate::calibration::AaCalibration,
    /// Tick du profileur au dernier choix des unites relevees.
    traced_at_tick: Option<u64>,
}

impl Runtime {
    /// Construit le runtime a partir d'une configuration deja validee.
    #[must_use]
    pub fn new(config: RuntimeConfig) -> Self {
        let user_rules = crate::explain::user_rules(&config);
        let faults = FaultLedger::new(config.panic_threshold);
        let max_native_mb = config.max_native_mb;
        // Le profiler etait construit sur ses defauts, ce qui rendait muettes deux
        // options que l'utilisateur croyait pouvoir regler. Elles sont desormais lues.
        let profiler_config = ProfilerConfig {
            max_workloads: config.profiler_max_workloads as usize,
            cpu_budget_pct: config.profiler_cpu_budget_pct as f32,
            baseline_period_ticks: u64::from(config.profiler_baseline_period_ticks),
            baseline_pause_ticks: config.profiler_baseline_pause_ticks,
            baseline_cycles: config.profiler_baseline_cycles,
        };
        let mut db = DbLink::new(&config);
        let mut budget = MemoryBudget::new(max_native_mb);
        let logical_cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        // ADR-062 : les arenes des workers sont taillees pour le budget, et leur pire cas
        // y est reserve avant le demarrage ; refusee, la base garde son fil de secours.
        let (pool_config, arena_bytes) = pool_config(budget.limit(), logical_cores);
        let pool = budget
            .reserve(Pool::Runtime, arena_bytes)
            .ok()
            .and_then(|()| Scheduler::start(pool_config).ok())
            .map(Arc::new);
        if pool.is_none() {
            budget.release(Pool::Runtime, arena_bytes);
        }
        let worker_panics = Arc::new(AtomicU64::new(0));
        db.count_panics(Arc::clone(&worker_panics));
        if let Some(pool) = &pool {
            db.use_executor(Arc::new(SchedulerExecutor::counting(
                pool,
                Arc::clone(&worker_panics),
            )));
        }
        let analysis = Arc::new(Mutex::new(Analysis::new(&config)));
        let analysis_status = AnalysisStatus {
            enabled: config.analysis_enabled,
            ..AnalysisStatus::default()
        };
        Self {
            config,
            hardware: HardwareClass::default(),
            coverage: ProbeCoverage::default(),
            state: RuntimeState::Running,
            panics: 0,
            recent_panics: Vec::new(),
            faults,
            worker_panics,
            worker_panics_seen: 0,
            tick_window: TickWindow::default(),
            thread_clock: None,
            budget,
            probe_buffers: ProbeBufferPool::new(DEFAULT_BUFFER_BYTES, MAX_PROBED_THREADS),
            probe_records_consumed: 0,
            profiler: Profiler::new(profiler_config),
            last_tick_begin: None,
            last_period_ns: 0,
            profiling_ns_this_tick: 0,
            profiler_over_budget: 0,
            pending_levels: None,
            scheduler: SchedulerStatus::default(),
            pool,
            db,
            analysis,
            analysis_staging: Vec::new(),
            identities: std::collections::HashMap::new(),
            user_rules,
            analysis_status,
            decision_status: rfx_model::DecisionStatus::default(),
            tenures: std::collections::HashMap::new(),
            decision_changes: 0,
            analysis_reserved: 0,
            calibration: crate::calibration::AaCalibration::default(),
            traced_at_tick: None,
        }
    }

    /// Acquiert le tampon de profilage d'un thread (IF-03).
    ///
    /// Le tampon est alloue au premier appel et reste la propriete du natif (R-708).
    /// Renvoie son adresse et sa capacite, ou `None` si le budget memoire ou le
    /// plafond de threads s'y oppose — auquel cas ce thread ne sera simplement pas
    /// sonde, ce qui degrade la mesure sans jamais gener le jeu.
    pub fn acquire_probe_buffer(&mut self, thread_id: i32) -> Option<(*mut u8, usize)> {
        let already_allocated = self.probe_buffers.get_mut(thread_id).is_some();
        if !already_allocated {
            if self
                .budget
                .reserve(Pool::Probes, DEFAULT_BUFFER_BYTES as u64)
                .is_err()
            {
                return None;
            }
            if self.probe_buffers.acquire(thread_id).is_none() {
                // Le plafond de threads a refuse : la reservation faite juste avant
                // n'a plus d'objet.
                self.budget
                    .release(Pool::Probes, DEFAULT_BUFFER_BYTES as u64);
                return None;
            }
        }
        let buffer = self.probe_buffers.get_mut(thread_id)?;
        Some((buffer.address(), buffer.capacity()))
    }

    /// Consomme les enregistrements ecrits par un thread (IF-03) et les agrege (C-05).
    ///
    /// Renvoie le nombre d'enregistrements lus. Le temps passe ici compte comme du
    /// temps de profilage : c'est precisement ce que l'auto-mesure de C-05 doit voir.
    pub fn flush_probe_buffer(&mut self, thread_id: i32, used: usize) -> usize {
        let started = Instant::now();
        // Emprunts disjoints de deux champs : le tampon est lu pendant que le profiler
        // agrege, sans collection intermediaire (R-709).
        let profiler = &mut self.profiler;
        let Some(buffer) = self.probe_buffers.get_mut(thread_id) else {
            return 0;
        };
        let count = buffer.flush_with(used, |record| profiler.ingest(&record));
        self.probe_records_consumed = self.probe_records_consumed.saturating_add(count as u64);
        self.profiling_ns_this_tick = self
            .profiling_ns_this_tick
            .saturating_add(duration_ns(started.elapsed()));
        count
    }

    /// Enregistre une unite de travail et rend son identifiant de sonde (C-05).
    ///
    /// Renvoie `None` si le plafond d'unites suivies est atteint sans qu'aucune unite
    /// froide ne soit evincable : la methode n'est alors pas sondee. Une unite sondee
    /// est aussi notee pour la base (C-09) : son descripteur partira au prochain lot.
    pub fn register_workload(
        &mut self,
        descriptor: &WorkDescriptor,
        work_id: rfx_model::WorkId,
    ) -> Option<u32> {
        let probe_id = self.profiler.register(work_id);
        if probe_id.is_some() {
            self.db.note(descriptor);
            self.identities.insert(work_id, descriptor.clone());
            if self.analysis_status.enabled
                && !self.faults.is_disabled(Subsystem::Analysis)
                && self.analysis_staging.len() < self.config.profiler_max_workloads as usize
            {
                self.analysis_staging.push((
                    work_id,
                    rfx_analyzer::MethodRef::new(
                        &descriptor.class_internal_name,
                        &descriptor.method_name,
                        &descriptor.method_descriptor,
                    ),
                    descriptor.side,
                ));
            }
        }
        probe_id
    }

    /// Analyse statique, a piloter hors du verrou du registre (ADR-051), et les methodes
    /// sondees depuis le dernier pas, a lui confier.
    pub fn analysis_handoff(&mut self) -> (Arc<Mutex<Analysis>>, Vec<StagedRoot>) {
        (
            Arc::clone(&self.analysis),
            std::mem::take(&mut self.analysis_staging),
        )
    }

    /// Unites les plus couteuses deja mesurees : racines des prochains graphes, avec
    /// leur chaleur et la qualite de leur observation (C-08).
    #[must_use]
    pub fn hot_workloads(&self) -> Vec<HotWorkload> {
        let mut scan = hot_scan();
        loop {
            if let Some(hot) = self.hot_workloads_step(&mut scan) {
                return hot;
            }
        }
    }

    /// Une tranche de [`Self::hot_workloads`] : `None` tant qu'il reste des unites a
    /// voir. L'appelant rend le verrou entre deux tranches.
    #[must_use]
    pub fn hot_workloads_step(&self, scan: &mut HotScan) -> Option<Vec<HotWorkload>> {
        let store = self.profiler.store();
        if !store.scan_hottest(scan, ROOTS_SLICE) {
            return None;
        }
        Some(
            store
                .hottest_of(scan)
                .into_iter()
                .filter(|entry| entry.cost_ns_per_tick() > 0)
                .map(|entry| HotWorkload {
                    work_id: entry.work_id,
                    heat: rfx_model::Heat::classify(entry.cost_ns_per_tick()),
                    observation_quality: entry.dynamics.observation_quality,
                })
                .collect(),
        )
    }

    /// Publie l'etat de l'analyse d'une seule prise : [`Self::publish_analysis_step`]
    /// jusqu'au bout, pour qui tient deja le registre sans le partager avec le tick. Si
    /// l'analyse est occupee, le decompte des decisions precedent reste : rien n'est
    /// attendu.
    pub fn publish_analysis(&mut self, status: AnalysisStatus, bytes: u64) -> bool {
        let mut scan = match self.analysis.try_lock() {
            Ok(analysis) => PublicationScan::of(&analysis),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                PublicationScan::of(&poisoned.into_inner())
            }
            Err(std::sync::TryLockError::WouldBlock) => PublicationScan::abandoned(),
        };
        loop {
            if let Some(accepted) = self.publish_analysis_step(&mut scan, status, bytes) {
                return accepted;
            }
        }
    }

    /// Une tranche de la publication de l'analyse : `None` tant qu'il reste des unites a
    /// evaluer, et l'appelant rend alors le verrou avant de rappeler. A la derniere, publie
    /// l'etat et compte la memoire de l'analyse dans le budget natif (R-533) :
    /// `Some(false)` si le budget la refuse, et l'analyse doit alors s'arreter.
    pub fn publish_analysis_step(
        &mut self,
        scan: &mut PublicationScan,
        status: AnalysisStatus,
        bytes: u64,
    ) -> Option<bool> {
        if !self.refresh_decisions_slice(scan) {
            return None;
        }
        self.analysis_status = status;
        self.calibrate();
        self.budget.release(Pool::Runtime, self.analysis_reserved);
        self.analysis_reserved = 0;
        if bytes == 0 {
            return Some(true);
        }
        if self.budget.reserve(Pool::Runtime, bytes).is_err() {
            return Some(false);
        }
        self.analysis_reserved = bytes;
        Some(true)
    }

    /// Evalue une tranche des unites decrites (ADR-068), hors du tick, sur le fil
    /// d'analyse qui publie, et rend `true` quand il n'y a plus rien a evaluer. Le
    /// decompte n'est publie que complet.
    fn refresh_decisions_slice(&mut self, scan: &mut PublicationScan) -> bool {
        if scan.abandoned {
            return true;
        }
        let analysis = match self.analysis.try_lock() {
            Ok(analysis) => analysis,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                scan.abandoned = true;
                return true;
            }
        };
        let store = self.profiler.store();
        let now = *scan.now.get_or_insert(self.profiler.ticks());
        let stop = scan
            .next
            .saturating_add(PUBLICATION_SLICE)
            .min(scan.ids.len());
        for &id in &scan.ids[scan.next..stop] {
            // Une unite retiree depuis le releve (analyse arretee) n'est plus comptee.
            let Some(descriptor) = analysis.descriptor(id) else {
                continue;
            };
            let evaluation = crate::explain::evaluate(
                descriptor,
                store.entry_of(id).as_ref(),
                &crate::explain::Context {
                    mode: self.config.mode,
                    logical_cores: self.hardware.logical_cores,
                    identity: self.identities.get(&id),
                    user_rules: &self.user_rules,
                    foreign_transformer: analysis.root_bytecode_unknown(id),
                },
            );
            // R-412, FM-21 : chaque unite tient sa strategie d'une evaluation a l'autre.
            let previous = self.tenures.get(&id).copied();
            let (tenure, stability) = rfx_decision::advance(previous, &evaluation.decision, now);
            match stability {
                rfx_decision::Stability::Changed if previous.is_some() => {
                    self.decision_changes = self.decision_changes.saturating_add(1);
                }
                rfx_decision::Stability::Locked => scan.status.locked += 1,
                _ => {}
            }
            self.tenures.insert(id, tenure);
            crate::explain::count(&mut scan.status, &evaluation);
        }
        scan.next = stop;
        if stop < scan.ids.len() {
            return false;
        }
        scan.status.changes = self.decision_changes;
        self.decision_status = std::mem::take(&mut scan.status);
        true
    }

    /// Vide le releve tick par tick dans l'etalonnage A/A, et renouvelle une fois par
    /// fenetre de classement le choix des unites relevees : les plus couteuses parmi
    /// celles que mesure une sonde (ADR-069). Hors du tick.
    fn calibrate(&mut self) {
        let calibration = &mut self.calibration;
        self.profiler
            .drain_traces(|work_id, ticks| calibration.feed(work_id, ticks));
        let now = self.profiler.ticks();
        let due = self
            .traced_at_tick
            .is_none_or(|at| now.saturating_sub(at) >= rfx_profiler::store::RANKING_WINDOW_TICKS);
        if !due {
            return;
        }
        self.traced_at_tick = Some(now);
        // Une unite deja relevee le reste tant qu'une sonde la mesure : une comparaison
        // demande un millier de ticks chronometres, et un classement qui bouge d'une
        // fenetre a l'autre n'en laisserait jamais assez a personne. Seules les places
        // libres vont aux plus couteuses.
        let store = self.profiler.store();
        let probed = |id: rfx_model::WorkId| {
            store
                .by_work_id(id)
                .is_some_and(|entry| entry.cost_source() == rfx_model::CostSource::Probe)
        };
        let mut chosen: Vec<rfx_model::WorkId> = self
            .profiler
            .traced_ids()
            .into_iter()
            .filter(|id| probed(*id))
            .collect();
        for entry in store.hottest(rfx_profiler::trace::TRACE_SLOTS * 4) {
            if chosen.len() >= rfx_profiler::trace::TRACE_SLOTS {
                break;
            }
            if entry.cost_source() == rfx_model::CostSource::Probe
                && !chosen.contains(&entry.work_id)
            {
                chosen.push(entry.work_id);
            }
        }
        self.profiler.select_traced(&chosen);
        self.calibration.retain(&chosen);
    }

    /// Ouvre la base des unites de travail (C-09). Le fichier est relu en arriere-plan :
    /// l'appel rend la main aussitot.
    ///
    /// # Erreurs
    ///
    /// [`ErrorCode::InvalidArgument`] si le blob porte un schema inconnu, si le
    /// repertoire est vide ou si la base est deja ouverte.
    pub fn open_db(&mut self, open: &DbOpen) -> Result<(), ErrorCode> {
        if open.schema != rfx_model::MODEL_SCHEMA_VERSION {
            return Err(ErrorCode::InvalidArgument);
        }
        let environment = crate::db::environment(open, &self.config, &self.hardware);
        let max_bytes = self.cache_cap_bytes();
        self.db
            .open(open, environment, max_bytes)
            .map_err(|_| ErrorCode::InvalidArgument)
    }

    /// Analyses relues de la base au demarrage, rendues une seule fois (ADR-064).
    pub fn db_take_restored(
        &mut self,
    ) -> Option<Vec<(rfx_model::WorkId, rfx_model::PersistedAnalysis)>> {
        self.db.take_restored()
    }

    /// Faits d'analyse a ecrire dans la base au prochain cycle (ADR-064).
    pub fn db_note_analyses(
        &mut self,
        analyses: Vec<(rfx_model::WorkId, rfx_model::PersistedAnalysis)>,
    ) {
        if !analyses.is_empty() {
            self.db.note_analyses(analyses);
        }
    }

    /// Avance d'une tranche la collecte des dynamiques pour la base. Renvoie `true` quand
    /// le cycle est termine et son lot confie ; `false` s'il faut rappeler, apres avoir
    /// rendu le verrou.
    pub fn db_sync_step(&mut self) -> bool {
        self.absorb_worker_panics(Instant::now());
        let max_bytes = self.cache_cap_bytes();
        self.db
            .sync_step(self.profiler.store(), self.profiler.ticks(), max_bytes)
    }

    /// Statut de l'ordonnanceur : releves de charge et compteurs du pool.
    fn scheduler_status(&self) -> SchedulerStatus {
        let mut status = self.scheduler;
        if let Some(pool) = &self.pool {
            let stats = pool.stats();
            status.running = true;
            status.workers = u32::try_from(pool.workers()).unwrap_or(u32::MAX);
            status.workers_active = u32::try_from(stats.active_workers).unwrap_or(u32::MAX);
            status.queue_depth = pool.queue_depth() as u64;
            status.executed = stats.executed;
            status.steals = stats.steals;
            status.rejected = stats.rejected_submissions;
            status.panics = stats.panics;
            status.deadline_misses = stats.deadline_misses;
            status.serial = stats.serial_fallback;
        }
        status
    }

    /// Abandonne l'ordonnanceur sans rejoindre ses workers : quand la base n'a pas pu
    /// finir d'ecrire, un worker est peut-etre bloque sur le disque, et l'arret du jeu
    /// ne doit pas l'attendre (comme le fil `RFX-IO` laisse a lui-meme, ADR-061).
    fn abandon_pool(&mut self) {
        if let Some(pool) = self.pool.take() {
            std::mem::forget(pool);
        }
    }

    /// Ferme la base : dernier lot complet, puis attente de son ecriture, au plus
    /// `timeout`. A appeler hors du verrou du registre.
    pub fn close_db(&mut self, timeout: Duration) -> bool {
        // Le runtime ferme : aucun `tick_end` n'est plus attendu. Un tick reste ouvert ne
        // doit pas retenir la derniere ecriture, tache `BACKGROUND` (R-423).
        if let Some(pool) = &self.pool {
            pool.set_critical_window(false);
        }
        self.absorb_worker_panics(Instant::now());
        let max_bytes = self.cache_cap_bytes();
        self.db.close(
            self.profiler.store(),
            self.profiler.ticks(),
            max_bytes,
            timeout,
        )
    }

    /// Plafond d'octets de la base : `cache.max_memory_mb`, borne par ce que le budget
    /// natif laisse libre (R-533). La memoire de la base y est comptee (`Pool::Cache`).
    fn cache_cap_bytes(&mut self) -> usize {
        const MIB: u64 = 1024 * 1024;
        let used = self.db.estimated_bytes();
        self.budget.release_all(Pool::Cache);
        let headroom = self.budget.limit().saturating_sub(self.budget.in_use());
        let cap = (u64::from(self.config.cache_max_memory_mb) * MIB).min(headroom);
        // Comptage seulement : la base elle-meme se ramene sous `cap` au lot suivant.
        let _ = self.budget.reserve(Pool::Cache, used.min(cap));
        usize::try_from(cap).unwrap_or(usize::MAX)
    }

    /// Signale une collision de `WorkId` (R-202, `E-2101`).
    pub fn report_workload_collision(&mut self, work_id: rfx_model::WorkId) {
        self.profiler.report_collision(work_id);
    }

    /// Table des niveaux de sonde en attente, si elle a change (ADR-016).
    ///
    /// Appelable plusieurs fois : tant que la table n'a pas ete reclamee par
    /// [`Self::clear_pending_probe_levels`], elle reste disponible.
    pub fn pending_probe_levels(&mut self) -> Option<&[u8]> {
        if self.pending_levels.is_none() {
            self.pending_levels = self.profiler.take_levels();
        }
        // Une table vide n'a rien a transmettre, et la GARDER en attente serait fatal :
        // la table n'est reprise que lorsque l'attente est vide, et un appelant qui
        // recoit une taille nulle n'a aucune raison d'accuser reception. Le cache
        // resterait donc `Some(vide)` a jamais, et plus aucune table ne serait prise.
        //
        // C'est arrive : interroger la taille avant qu'une seule unite ne soit
        // enregistree suffisait a eteindre le sondage pour toute la partie, sans le
        // moindre signe — le mod annoncait 2 647 methodes sondees et zero sonde armee.
        if self.pending_levels.as_ref().is_some_and(Vec::is_empty) {
            self.pending_levels = None;
            return None;
        }
        self.pending_levels.as_deref()
    }

    /// Declare la table des niveaux transmise a Java.
    pub fn clear_pending_probe_levels(&mut self) {
        self.pending_levels = None;
    }

    /// Profiler (C-05), pour inspection.
    #[must_use]
    pub fn profiler(&self) -> &Profiler {
        &self.profiler
    }

    /// Demarre le profilage (`OFF -> LIGHT`).
    pub fn start_profiler(&mut self) {
        self.profiler.start();
    }

    /// Depassements du budget de profilage constates depuis le demarrage (`E-1201`).
    #[must_use]
    pub fn profiler_over_budget(&self) -> u64 {
        self.profiler_over_budget
    }

    /// Enregistrements de sonde consommes depuis le demarrage.
    #[must_use]
    pub fn probe_records_consumed(&self) -> u64 {
        self.probe_records_consumed
    }

    /// Enregistrements perdus par saturation des tampons (R-709).
    #[must_use]
    pub fn probe_records_lost(&self) -> u64 {
        self.probe_buffers.records_lost()
    }

    /// Budget memoire natif, pour les diagnostics (R-534).
    #[must_use]
    pub fn budget(&self) -> &MemoryBudget {
        &self.budget
    }

    /// Ouvre la fenetre de tick (IF-02, `rfx_tick_begin`).
    pub fn tick_begin(&mut self, tick: u64, side: Side, now: Instant) {
        // R-423 : aucune tache BACKGROUND ne demarre pendant le tick.
        // ADR-110 : un appel qui attendait le verrou pendant la desactivation de la mesure ne
        // referme pas la fenetre, qu'aucun `tick_end` ne rouvrirait.
        if let Some(pool) = &self.pool {
            pool.set_critical_window(!self.faults.is_disabled(Subsystem::Profiling));
        }
        self.tick_window.begin(tick, side, now);
        self.last_period_ns = self
            .last_tick_begin
            .map_or(0, |previous| duration_ns(now.duration_since(previous)));
        self.last_tick_begin = Some(now);
        self.profiling_ns_this_tick = 0;
    }

    /// Declare une transition de phase (IF-02, `rfx_phase`).
    ///
    /// Renvoie `false` si la transition ne suit pas SM-04 : elle est alors comptee et
    /// ignoree, jamais appliquee.
    pub fn tick_phase(&mut self, phase: TickPhase) -> bool {
        self.tick_window.phase(phase)
    }

    /// Ferme la fenetre de tick (IF-02, `rfx_tick_end`).
    ///
    /// Renvoie `false` si aucun tick n'etait ouvert.
    pub fn tick_end(&mut self, now: Instant) -> bool {
        if let Some(pool) = &self.pool {
            pool.set_critical_window(false);
        }
        if !self.tick_window.end(now) {
            // Aucun tick n'etait ouvert : il n'y a pas de cout de tick a attribuer, et
            // cloturer une fenetre de profilage inexistante fausserait la mesure.
            return false;
        }
        let report = self.profiler.end_tick(TickCost {
            profiling_ns: self.profiling_ns_this_tick,
            tick_ns: self.tick_window.metrics().last_window_ns,
            period_ns: self.last_period_ns,
        });
        self.tick_window.note_end_work(EndWork {
            units: report.units_consolidated,
            all_reviewed: report.all_units_reviewed,
            consolidate: Duration::from_nanos(report.consolidate_ns),
            adapt: Duration::from_nanos(report.adapt_ns),
        });
        if report.over_budget {
            self.profiler_over_budget = self.profiler_over_budget.saturating_add(1);
        }
        true
    }

    /// Comptabilise la duree d'un appel `rfx_tick_*` (R-707).
    ///
    /// Renvoie `false` si la deadline est depassee. Le depassement est compte, jamais
    /// transforme en erreur : c'est le signal qui fera reduire l'activite du runtime.
    pub fn record_hook(
        &mut self,
        kind: crate::HookKind,
        duration: std::time::Duration,
        wait: std::time::Duration,
        holder: LockUse,
        cpu_from: Option<u64>,
    ) -> bool {
        let clock = self.thread_clock;
        self.tick_window
            .record_waited_hook(kind, duration, wait, holder, || {
                let clock = clock?;
                Some(clock.between(cpu_from?, clock.read()?))
            })
    }

    /// Position du temps processeur du fil appelant, a rendre a [`Self::record_hook`].
    #[must_use]
    pub fn cpu_position(&self) -> Option<u64> {
        self.thread_clock.and_then(ThreadClock::read)
    }

    /// Installe l'horloge processeur etalonnee, hors du verrou, a l'ouverture.
    pub fn set_thread_clock(&mut self, clock: Option<ThreadClock>) {
        self.thread_clock = clock;
    }

    /// Fenetre de tick courante, pour inspection.
    #[must_use]
    pub fn tick_window(&self) -> &TickWindow {
        &self.tick_window
    }

    /// Configuration effective de cette execution.
    #[must_use]
    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    /// Etat courant.
    #[must_use]
    pub fn state(&self) -> RuntimeState {
        self.state
    }

    /// Classe materielle mesuree par C-45, et les champs reellement mesures.
    #[must_use]
    pub fn hardware(&self) -> (HardwareClass, ProbeCoverage) {
        (self.hardware, self.coverage)
    }

    /// Enregistre le resultat de la sonde materielle (C-45).
    pub fn set_hardware(&mut self, hardware: HardwareClass, coverage: ProbeCoverage) {
        self.hardware = hardware;
        self.coverage = coverage;
    }

    /// Enregistre les couts de franchissement de frontiere mesures **depuis Java**.
    ///
    /// Ces deux couts ne peuvent pas etre mesures depuis le natif : ils incluent le
    /// trajet aller-retour complet depuis la JVM. C'est donc l'appelant Java qui les
    /// mesure (C-45) et les publie ici, ou ils alimenteront le modele de cout de
    /// C-15 (R-660).
    pub fn set_ffi_costs(&mut self, jni_call_ns: u32, ffi_batch_ns_per_kb: u32) {
        self.hardware.jni_call_ns = jni_call_ns;
        self.hardware.ffi_batch_ns_per_kb = ffi_batch_ns_per_kb;
        self.coverage.ffi_call = jni_call_ns > 0;
        self.coverage.ffi_transfer = ffi_batch_ns_per_kb > 0;
    }

    /// Releve de la charge externe : fils tiers qui ont consomme au moins 10 % d'un coeur
    /// depuis le releve precedent, comptes cote Java (R-421, ADR-046).
    ///
    /// Conserve, publie dans le statut, et transmis a l'ordonnanceur
    /// (`Scheduler::report_external_load`, ADR-045, ADR-061).
    pub fn report_external_load(&mut self, runnable_threads: u32) {
        if let Some(pool) = &self.pool {
            pool.report_external_load(runnable_threads as usize);
        }
        self.scheduler.external_runnable = runnable_threads;
        self.scheduler.external_runnable_max =
            self.scheduler.external_runnable_max.max(runnable_threads);
        self.scheduler.external_load_reports += 1;
    }

    /// Fait passer le runtime en mode degrade. Sans effet si l'etat est terminal.
    pub fn degrade(&mut self) {
        if !self.state.is_terminal() {
            self.state = RuntimeState::Degraded;
        }
    }

    /// Declenche le halt d'urgence : le jeu continue en Java pur (PARTIE 5.27).
    pub fn emergency_halt(&mut self) {
        self.state = RuntimeState::Halted;
    }

    /// Comptabilise une panic du sous-systeme `subsystem` (R-523, ADR-110), venue du
    /// point d'entree `entry`. Au seuil, ce sous-systeme seul est desactive ; le halt
    /// d'urgence reste le filet de tout le runtime.
    pub fn record_panic_in(
        &mut self,
        subsystem: Subsystem,
        entry: &'static str,
        message: &str,
        now: Instant,
    ) -> RuntimeState {
        if self.faults.record(subsystem, entry, message) {
            self.disable(subsystem);
        }
        self.record_panic(now)
    }

    /// Retire au sous-systeme ce qu'il ferait encore sans passer par ses points
    /// d'entree, que l'ABI refuse deja.
    fn disable(&mut self, subsystem: Subsystem) {
        match subsystem {
            // Plus aucun `tick_end` ne viendra : les travaux de fond doivent pouvoir
            // demarrer (R-423).
            Subsystem::Profiling => {
                if let Some(pool) = &self.pool {
                    pool.set_critical_window(false);
                }
            }
            Subsystem::Analysis => self.analysis_staging.clear(),
            Subsystem::Database => self.db.suspend(),
            Subsystem::Core | Subsystem::LoadReport | Subsystem::Reports => {}
        }
    }

    /// Impute a la base, seul travail confie aux workers, les panics qu'ils ont connues
    /// depuis le dernier appel (R-523, R-524).
    pub fn absorb_worker_panics(&mut self, now: Instant) {
        let total = self.worker_panics.load(Ordering::Relaxed);
        while self.worker_panics_seen < total {
            self.worker_panics_seen += 1;
            self.record_panic_in(Subsystem::Database, "background_task", "", now);
        }
    }

    /// `true` si le sous-systeme est desactive pour le reste de la partie.
    #[must_use]
    pub fn is_disabled(&self, subsystem: Subsystem) -> bool {
        self.faults.is_disabled(subsystem)
    }

    /// Comptabilise une panic capturee a la frontiere FFI (R-523).
    ///
    /// Renvoie l'etat du runtime apres traitement. Au-dela de
    /// [`PANICS_BEFORE_HALT`] panics dans une fenetre de 60 secondes, le runtime
    /// passe en `HALTED`.
    pub fn record_panic(&mut self, now: Instant) -> RuntimeState {
        self.panics = self.panics.saturating_add(1);
        self.recent_panics
            .retain(|t| now.duration_since(*t) < PANIC_WINDOW);
        self.recent_panics.push(now);

        if self.recent_panics.len() >= PANICS_BEFORE_HALT {
            self.emergency_halt();
        }
        self.state
    }

    /// Nombre total de panics capturees depuis le demarrage.
    #[must_use]
    pub fn panics(&self) -> u64 {
        self.panics
    }

    /// Ouvre une session de diagnostic a la demande de l'operateur (C-35, C-38).
    ///
    /// @param level_code code de profondeur, tel que `ProbeLevel::code`
    /// @param ticks duree de la session, en ticks
    /// @return `true` si le code de profondeur est reconnu
    pub fn request_probe_depth(&mut self, level_code: u8, ticks: u64) -> bool {
        match rfx_profiler::level::ProbeLevel::from_code(level_code) {
            Some(level) => {
                self.profiler.request_depth(level, ticks);
                true
            }
            None => false,
        }
    }

    /// Classement des unites de travail les plus couteuses (C-35, `/rfx top`).
    ///
    /// Lecture pure : ne modifie rien, ne remet aucun compteur a zero. Deux appels
    /// consecutifs rendent la meme chose si aucun tick ne s'est ecoule entre eux,
    /// faute de quoi une commande de diagnostic changerait ce qu'elle observe.
    ///
    /// `limit` est borne par l'appelant ; zero rend un classement vide mais renseigne
    /// tout de meme `tracked` et `measured`, ce qui suffit a savoir s'il y avait
    /// quelque chose a voir.
    ///
    /// Une tranche a la fois : rend `None` tant qu'il faut rappeler, apres avoir rendu
    /// le verrou, puis la duree du dernier tick. [`TopScan::finish`] se fait ensuite hors
    /// du verrou.
    #[must_use]
    pub fn top_workloads_step(&self, scan: &mut TopScan) -> Option<u64> {
        self.profiler
            .store()
            .scan_top(scan, TOP_SLICE)
            .then(|| self.profiler.last_tick_ns())
    }

    /// Fiche d'une unite (`/rfx why`, `/rfx workload`, ADR-063) : sa mesure, ce que
    /// l'analyse en sait, et la decision calculee, non appliquee (M3, ADR-068).
    /// L'analyse n'est jamais attendue : si elle construit un graphe, la fiche le dit,
    /// et la commande, qui tourne sur le fil du serveur, ne bloque pas.
    #[must_use]
    pub fn explain(&self, work_id: rfx_model::WorkId) -> rfx_model::WorkloadCard {
        let measured = self.profiler.store().entry_of(work_id);
        let describe = |analysis: &Analysis| {
            analysis.descriptor(work_id).map(|d| {
                (
                    d.card(),
                    crate::explain::decision_card(
                        d,
                        measured.as_ref(),
                        &crate::explain::Context {
                            mode: self.config.mode,
                            logical_cores: self.hardware.logical_cores,
                            identity: self.identities.get(&work_id),
                            user_rules: &self.user_rules,
                            foreign_transformer: analysis.root_bytecode_unknown(work_id),
                        },
                    ),
                )
            })
        };
        let (described, analysis_busy) = match self.analysis.try_lock() {
            Ok(analysis) => (describe(&analysis), false),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                (describe(&poisoned.into_inner()), false)
            }
            Err(std::sync::TryLockError::WouldBlock) => (None, true),
        };
        let (analysis, decision) = described.unzip();
        rfx_model::WorkloadCard {
            schema: rfx_model::WorkloadCard::SCHEMA,
            work_id_hex: format!("{:016x}", work_id.0),
            tick_ns: self.profiler.last_tick_ns(),
            measured,
            analysis,
            analysis_busy,
            decision,
        }
    }

    /// Construit le blob de statut publie vers Java (`/rfx status`).
    #[must_use]
    pub fn status(&self) -> RuntimeStatus {
        RuntimeStatus {
            schema: rfx_model::MODEL_SCHEMA_VERSION,
            abi_version: ABI_VERSION,
            native_version: env!("CARGO_PKG_VERSION").to_owned(),
            state: self.state.label().to_owned(),
            panics: self.panics,
            subsystems: self.faults.statuses(),
            hardware: self.hardware,
            probe_coverage: self.coverage,
            components: vec![
                ComponentStatus {
                    id: "C-27".to_owned(),
                    name: "Rust Runtime Core".to_owned(),
                    maturity: Maturity::Stable,
                    active: self.state.accepts_work(),
                },
                ComponentStatus {
                    id: "C-45".to_owned(),
                    name: "Hardware Probe".to_owned(),
                    maturity: Maturity::Stable,
                    active: self.coverage.cores,
                },
                ComponentStatus {
                    id: "C-07".to_owned(),
                    name: "Call Graph".to_owned(),
                    maturity: Maturity::Stable,
                    active: self.analysis_status.enabled
                        && self.analysis_status.hierarchy_classes > 0
                        && !self.faults.is_disabled(Subsystem::Analysis),
                },
                ComponentStatus {
                    id: "C-08".to_owned(),
                    name: "Workload Profiler".to_owned(),
                    maturity: Maturity::Stable,
                    active: self.analysis_status.enabled
                        && self.analysis_status.hierarchy_classes > 0
                        && !self.faults.is_disabled(Subsystem::Analysis),
                },
                ComponentStatus {
                    id: "C-09".to_owned(),
                    name: "Workload Database".to_owned(),
                    maturity: Maturity::Stable,
                    active: self.db.is_open() && !self.faults.is_disabled(Subsystem::Database),
                },
            ],
            probes: ProbeStatus {
                records_consumed: self.probe_records_consumed,
                records_lost: self.probe_buffers.records_lost(),
                native_bytes: self.budget.in_use(),
                native_limit_bytes: self.budget.limit(),
            },
            profiler: self.profiler.status(),
            scheduler: self.scheduler_status(),
            db: self.db.status(),
            analysis: self.analysis_status,
            decision: rfx_model::DecisionStatus {
                aa_runs: self.calibration.runs(),
                aa_false_gains: self.calibration.false_gains(),
                aa_ticks: self.calibration.ticks(),
                traced: self.profiler.traced_count(),
                trace_dropped: self.profiler.trace_dropped(),
                ..self.decision_status
            },
            tick: {
                let m = self.tick_window.metrics();
                TickStatus {
                    ticks: m.ticks,
                    unbalanced: m.unbalanced,
                    invalid_transitions: m.invalid_transitions,
                    hook_budget_exceeded: m.hook_budget_exceeded,
                    hook_exceeded_begin: m.hook_exceeded_begin,
                    hook_exceeded_phase: m.hook_exceeded_phase,
                    hook_exceeded_end: m.hook_exceeded_end,
                    hook_exceeded_by_wait: m.hook_exceeded_by_wait,
                    work_overrun_on_cpu: m.work_overrun_on_cpu,
                    work_overrun_off_cpu: m.work_overrun_off_cpu,
                    wait_exceeded_holders: by_use(|u| m.wait_exceeded_holders[u as usize]),
                    end_units_total: m.end_units_total,
                    end_overrun_units: m.end_overrun_units,
                    end_overrun_full_reviews: m.end_overrun_full_reviews,
                    end_ns_total: m.end_ns_total,
                    end_consolidate_ns_total: m.end_consolidate_ns_total,
                    end_adapt_ns_total: m.end_adapt_ns_total,
                    end_overrun_ns: m.end_overrun_ns,
                    end_overrun_consolidate_ns: m.end_overrun_consolidate_ns,
                    end_overrun_adapt_ns: m.end_overrun_adapt_ns,
                    worst_hook_ns: m.worst_hook_ns,
                    worst_hook: m
                        .worst_hook
                        .map_or_else(String::new, |k| k.name().to_owned()),
                    last_window_ns: m.last_window_ns,
                    long_lock_holds: by_use(|u| hold_stats(u).long),
                    worst_lock_hold_ns: by_use(|u| hold_stats(u).worst_ns),
                }
            },
        }
    }
}

/// Une valeur par famille d'appels au verrou, sous son nom publie.
fn by_use(value: impl Fn(LockUse) -> u64) -> std::collections::BTreeMap<String, u64> {
    LockUse::ALL
        .iter()
        .map(|u| (u.name().to_owned(), value(*u)))
        .collect()
}

/// Duree en nanosecondes, saturee a `u64::MAX`.
fn duration_ns(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

// ---------------------------------------------------------------------------
// Instance unique du processus (R-520) et handles opaques (R-521)
// ---------------------------------------------------------------------------

/// Etat partage : l'instance unique et la generation du handle courant.
struct Registry {
    runtime: Option<Runtime>,
    generation: u64,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(Registry {
            runtime: None,
            generation: 0,
        })
    })
}

/// Verrouille le registre en ignorant un eventuel empoisonnement.
///
/// Un `Mutex` empoisonne signifie qu'une panic est survenue alors que le verrou etait
/// tenu. Cette panic a deja ete capturee et comptabilisee a la frontiere FFI (R-523) ;
/// refuser le verrou ensuite rendrait le runtime definitivement inutilisable et
/// empecherait meme son arret propre. On reprend donc la main sur l'etat interieur.
fn lock_registry() -> MutexGuard<'static, Registry> {
    registry().lock().unwrap_or_else(|e| e.into_inner())
}

/// Compteur de generations, garantissant qu'un handle libere n'est jamais revalide.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Motif de poids fort d'un handle, pour qu'un entier arbitraire (0, 1, -1) fourni par
/// erreur ne puisse pas passer pour un handle valide.
const HANDLE_PATTERN: u64 = 0x5246_5800_0000_0000;

/// Initialise l'instance unique du runtime et renvoie son handle opaque.
///
/// # Erreurs
///
/// Renvoie [`ErrorCode::DoubleInit`] (`E-1004`) si une instance existe deja (R-520).
pub fn initialize(config: RuntimeConfig) -> Result<u64, ErrorCode> {
    let mut reg = lock_registry();
    if reg.runtime.is_some() {
        return Err(ErrorCode::DoubleInit);
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    for slot in LONG_HOLDS.iter().chain(&WORST_HOLD_NS) {
        slot.store(0, Ordering::Relaxed);
    }
    reg.runtime = Some(Runtime::new(config));
    reg.generation = generation;
    DISABLED.store(0, Ordering::Release);
    Ok(HANDLE_PATTERN | generation)
}

/// Part du budget natif accordee aux arenes des workers (ADR-062).
pub const ARENA_BUDGET_SHARE: u64 = 4;

/// Plafond d'une arene au plus bas, quel que soit le budget (ADR-062).
pub const MIN_ARENA_BYTES: usize = 256 << 10;

/// Reglages de l'ordonnanceur pour `logical_cores` coeurs et un budget natif de
/// `budget_bytes` octets, et le pire cas borne de ses arenes, a reserver (ADR-062) :
/// `workers x (max_nesting + 1)` arenes, chacune plafonnee pour que le tout tienne dans
/// `budget / ARENA_BUDGET_SHARE`, entre [`MIN_ARENA_BYTES`] et le defaut du cahier.
#[must_use]
pub fn pool_config(budget_bytes: u64, logical_cores: usize) -> (SchedulerConfig, u64) {
    let mut config = SchedulerConfig::for_machine(logical_cores);
    let arenas = config.effective_workers() as u64 * (u64::from(config.max_nesting) + 1);
    let share = budget_bytes / ARENA_BUDGET_SHARE / arenas.max(1);
    let max = usize::try_from(share)
        .unwrap_or(usize::MAX)
        .clamp(MIN_ARENA_BYTES, rfx_memory::DEFAULT_ARENA_MAX_BYTES);
    config.arena_max_bytes = max;
    config.arena_initial_bytes = rfx_memory::DEFAULT_ARENA_INITIAL_BYTES.min(max);
    (config, arenas * max as u64)
}

/// Execute `f` sur l'instance, apres validation du handle (R-521).
///
/// # Erreurs
///
/// Renvoie [`ErrorCode::InvalidArgument`] si le handle ne correspond pas a
/// l'instance courante : handle d'une generation liberee, entier arbitraire, ou
/// runtime non initialise.
pub fn with<R>(handle: u64, f: impl FnOnce(&mut Runtime) -> R) -> Result<R, ErrorCode> {
    with_as(handle, LockUse::Other, f)
}

/// Ce qui tient le verrou en ce moment, tel que declare a [`with_as`].
static HOLDER: AtomicU8 = AtomicU8::new(LockUse::Free as u8);

/// Prises du verrou plus longues que le budget d'une accroche, par famille d'appels.
static LONG_HOLDS: [AtomicU64; LockUse::ALL.len()] =
    [const { AtomicU64::new(0) }; LockUse::ALL.len()];
/// Plus longue prise du verrou, en nanosecondes, par famille d'appels.
static WORST_HOLD_NS: [AtomicU64; LockUse::ALL.len()] =
    [const { AtomicU64::new(0) }; LockUse::ALL.len()];

/// Durees de prise d'une famille d'appels depuis l'initialisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HoldStats {
    /// Prises plus longues que le budget d'une accroche (R-707).
    pub long: u64,
    /// Plus longue prise, en nanosecondes.
    pub worst_ns: u64,
}

/// Durees de prise du verrou par `use_`. Une prise comprend le temps ou le fil qui la
/// tient a ete preempte : c'est ce qu'attend le fil de jeu.
#[must_use]
pub fn hold_stats(use_: LockUse) -> HoldStats {
    HoldStats {
        long: LONG_HOLDS[use_ as usize].load(Ordering::Relaxed),
        worst_ns: WORST_HOLD_NS[use_ as usize].load(Ordering::Relaxed),
    }
}

/// Rend le verrou « libre » a la sortie, panic comprise, et releve la duree de la prise.
struct HolderGuard {
    use_: LockUse,
    since: Instant,
}

impl Drop for HolderGuard {
    fn drop(&mut self) {
        let held = duration_ns(self.since.elapsed());
        if held > crate::tick::DEFAULT_MAX_HOOK_NS {
            LONG_HOLDS[self.use_ as usize].fetch_add(1, Ordering::Relaxed);
        }
        WORST_HOLD_NS[self.use_ as usize].fetch_max(held, Ordering::Relaxed);
        HOLDER.store(LockUse::Free as u8, Ordering::Relaxed);
    }
}

/// Detenteur du verrou a cet instant, sans le prendre. Releve de diagnostic : il peut
/// avoir change avant que l'appelant n'ait le verrou.
#[must_use]
pub fn lock_holder() -> LockUse {
    LockUse::from_code(HOLDER.load(Ordering::Relaxed))
}

/// [`with`], en declarant la famille de l'appel tant que le verrou est tenu.
///
/// # Erreurs
///
/// Celles de [`with`].
pub fn with_as<R>(
    handle: u64,
    use_: LockUse,
    f: impl FnOnce(&mut Runtime) -> R,
) -> Result<R, ErrorCode> {
    let mut reg = lock_registry();
    if handle != (HANDLE_PATTERN | reg.generation) || reg.generation == 0 {
        return Err(ErrorCode::InvalidArgument);
    }
    let rt = reg.runtime.as_mut().ok_or(ErrorCode::InvalidArgument)?;
    HOLDER.store(use_ as u8, Ordering::Relaxed);
    // Declare apres `reg`, donc detruit avant lui : le verrou est encore tenu.
    let _holding = HolderGuard {
        use_,
        since: Instant::now(),
    };
    let value = f(rt);
    // Publie sous le verrou : les points d'entree le lisent sans le prendre.
    DISABLED.store(rt.faults.mask(), Ordering::Release);
    Ok(value)
}

/// Sous-systemes desactives de l'instance courante, un bit chacun.
static DISABLED: AtomicU8 = AtomicU8::new(0);

/// `true` si le sous-systeme de l'instance designee par `handle` est desactive. Lu sans
/// le verrou : un point d'entree desactive ne doit plus l'attendre.
#[must_use]
pub fn is_disabled(handle: u64, subsystem: Subsystem) -> bool {
    DISABLED.load(Ordering::Acquire) & (1 << subsystem as u8) != 0
        && handle == (HANDLE_PATTERN | GENERATION.load(Ordering::SeqCst))
}

/// Comptabilise la panic d'un point d'entree (R-523). Sans effet si le handle n'est pas
/// celui de l'instance courante.
pub fn record_panic(handle: u64, subsystem: Subsystem, entry: &'static str, message: &str) {
    let _ = with(handle, |rt| {
        rt.record_panic_in(subsystem, entry, message, Instant::now())
    });
}

/// Detruit l'instance. Le handle devient definitivement invalide.
///
/// L'instance est retiree du registre, puis fermee **apres** que le verrou est rendu :
/// la fermeture attend l'ecriture finale de la base (au plus
/// [`CLOSE_TIMEOUT`](crate::db::CLOSE_TIMEOUT)), et rien ne doit attendre le disque
/// en tenant le verrou.
///
/// # Erreurs
///
/// Renvoie [`ErrorCode::InvalidArgument`] si le handle n'est pas celui de
/// l'instance courante.
pub fn shutdown(handle: u64) -> Result<(), ErrorCode> {
    let mut reg = lock_registry();
    if handle != (HANDLE_PATTERN | reg.generation) || reg.generation == 0 {
        return Err(ErrorCode::InvalidArgument);
    }
    let runtime = reg.runtime.take();
    reg.generation = 0;
    DISABLED.store(0, Ordering::Release);
    drop(reg);
    if let Some(mut runtime) = runtime {
        // La base d'abord, l'ordonnanceur ensuite : ses workers executent encore la
        // derniere ecriture (ADR-061).
        if !runtime.close_db(crate::db::CLOSE_TIMEOUT) {
            runtime.abandon_pool();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les tests partagent l'instance unique du processus : ils sont serialises.
    fn test_lock() -> MutexGuard<'static, ()> {
        static V: Mutex<()> = Mutex::new(());
        V.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn the_lock_holder_is_named_while_held_and_free_afterwards() {
        let _serial = test_lock();
        let handle = initialize(RuntimeConfig::default()).expect("initialisation");
        let inside = with_as(handle, LockUse::Probes, |_| lock_holder()).expect("handle valide");
        assert_eq!(inside, LockUse::Probes);
        assert_eq!(lock_holder(), LockUse::Free);
        let panicked = std::panic::catch_unwind(|| {
            let _ = with_as(handle, LockUse::Report, |_| panic!("panic volontaire"));
        });
        assert!(panicked.is_err());
        assert_eq!(lock_holder(), LockUse::Free, "rendu libre malgre la panic");
        shutdown(handle).expect("arret");
    }

    #[test]
    fn a_hold_longer_than_the_hook_budget_is_counted_for_its_use() {
        let _serial = test_lock();
        let handle = initialize(RuntimeConfig::default()).expect("initialisation");
        assert_eq!(hold_stats(LockUse::Database), HoldStats::default());
        with_as(handle, LockUse::Database, |_| {
            std::thread::sleep(Duration::from_millis(2));
        })
        .expect("handle valide");
        let stats = hold_stats(LockUse::Database);
        assert_eq!(stats.long, 1);
        assert!(stats.worst_ns >= 2_000_000, "{} ns", stats.worst_ns);
        assert_eq!(hold_stats(LockUse::Registration), HoldStats::default());
        let status = with(handle, |rt| rt.status()).expect("handle valide");
        assert_eq!(status.tick.long_lock_holds["database"], 1);
        assert_eq!(status.tick.worst_lock_hold_ns["database"], stats.worst_ns);
        shutdown(handle).expect("arret");
    }

    /// ADR-062 : les arenes tiennent dans un quart du budget, entre le plancher et le
    /// defaut du cahier ; le pire cas rendu est celui qui sera reserve.
    #[test]
    fn worker_arenas_are_sized_for_the_native_budget() {
        const MIB: u64 = 1 << 20;
        for cores in [1, 4, 14, 64] {
            let (config, reserved) = pool_config(512 * MIB, cores);
            let arenas = config.effective_workers() as u64 * (u64::from(config.max_nesting) + 1);
            assert_eq!(
                reserved,
                arenas * config.arena_max_bytes as u64,
                "{cores} coeurs"
            );
            assert!(config.arena_initial_bytes <= config.arena_max_bytes);
            assert!(config.arena_max_bytes <= rfx_memory::DEFAULT_ARENA_MAX_BYTES);
            if config.arena_max_bytes > MIN_ARENA_BYTES {
                assert!(reserved <= 512 * MIB / ARENA_BUDGET_SHARE, "{cores} coeurs");
            }
        }
        let (roomy, _) = pool_config(64 * 1024 * MIB, 4);
        assert_eq!(
            roomy.arena_max_bytes,
            rfx_memory::DEFAULT_ARENA_MAX_BYTES,
            "defaut du cahier"
        );
        assert_eq!(
            roomy.arena_initial_bytes,
            rfx_memory::DEFAULT_ARENA_INITIAL_BYTES
        );
        let (tight, _) = pool_config(MIB, 14);
        assert_eq!(tight.arena_max_bytes, MIN_ARENA_BYTES, "plancher");
        assert_eq!(tight.arena_initial_bytes, MIN_ARENA_BYTES);
    }

    /// ADR-062 : le pire cas des arenes est reserve dans le budget ; un budget trop petit
    /// pour lui laisse l'ordonnanceur eteint, et rien n'est reserve.
    #[test]
    fn the_arena_reservation_starts_or_withholds_the_pool() {
        let runtime = Runtime::new(RuntimeConfig::default());
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (_, reserved) = pool_config(runtime.budget.limit(), cores);
        assert!(runtime.status().scheduler.running);
        assert_eq!(runtime.budget.in_use_by(Pool::Runtime), reserved);

        let tiny = Runtime::new(RuntimeConfig {
            max_native_mb: 1,
            ..RuntimeConfig::default()
        });
        assert!(!tiny.status().scheduler.running, "reservation refusee");
        assert_eq!(tiny.budget.in_use_by(Pool::Runtime), 0);
    }

    /// Les deux options de profilage du fichier de configuration doivent atteindre le
    /// profiler. Elles etaient declarees et lues cote Java, puis perdues : le profiler
    /// se construisait sur ses defauts. Une option qui ne pilote rien trompe
    /// l'utilisateur (contrat agent 3.1).
    #[test]
    fn les_options_de_profilage_atteignent_le_profiler() {
        let config = RuntimeConfig {
            profiler_max_workloads: 4_096,
            profiler_cpu_budget_pct: 7,
            ..RuntimeConfig::default()
        };
        let runtime = Runtime::new(config);

        assert_eq!(runtime.profiler().config().max_workloads, 4_096);
        assert!(
            (runtime.profiler().overhead().cpu_budget_pct() - 7.0).abs() < f32::EPSILON,
            "le budget doit etre celui de la configuration, pas le defaut"
        );
    }

    /// T-363 : double initialisation refusee (R-520, `E-1004`).
    #[test]
    fn double_initialization_is_refused() {
        let _guard = test_lock();
        let h = initialize(RuntimeConfig::default()).expect("premiere init");
        assert_eq!(
            initialize(RuntimeConfig::default()).unwrap_err(),
            ErrorCode::DoubleInit
        );
        shutdown(h).expect("arret");
    }

    /// T-364 : handle invalide rejete (R-521).
    #[test]
    fn invalid_handle_is_rejected() {
        let _guard = test_lock();
        let h = initialize(RuntimeConfig::default()).expect("init");

        for fake in [0_u64, 1, u64::MAX, h ^ 1, h + 1] {
            assert_eq!(
                with(fake, |_| ()).unwrap_err(),
                ErrorCode::InvalidArgument,
                "le handle {fake:#x} n'aurait pas du etre accepte"
            );
        }
        assert!(with(h, |rt| rt.state()).is_ok());
        shutdown(h).expect("arret");
    }

    #[test]
    fn a_released_handle_is_never_revalidated() {
        let _guard = test_lock();
        let first = initialize(RuntimeConfig::default()).expect("init");
        shutdown(first).expect("arret");
        assert_eq!(with(first, |_| ()).unwrap_err(), ErrorCode::InvalidArgument);

        let second = initialize(RuntimeConfig::default()).expect("re-init");
        assert_ne!(first, second, "la generation doit avoir change");
        assert_eq!(with(first, |_| ()).unwrap_err(), ErrorCode::InvalidArgument);
        shutdown(second).expect("arret");
    }

    #[test]
    fn shutdown_with_a_wrong_handle_destroys_nothing() {
        let _guard = test_lock();
        let h = initialize(RuntimeConfig::default()).expect("init");
        assert_eq!(shutdown(h ^ 0xff).unwrap_err(), ErrorCode::InvalidArgument);
        assert!(with(h, |rt| rt.state()).is_ok(), "l'instance doit survivre");
        shutdown(h).expect("arret");
    }

    /// Halt d'urgence : plus de 10 panics en 60 s (PARTIE 5.27).
    #[test]
    fn emergency_halt_triggers_beyond_the_threshold() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        let t0 = Instant::now();
        for i in 1..PANICS_BEFORE_HALT {
            let state = rt.record_panic(t0);
            assert_eq!(
                state,
                RuntimeState::Running,
                "panic {i} ne doit pas arreter"
            );
        }
        assert_eq!(rt.record_panic(t0), RuntimeState::Halted);
        assert_eq!(rt.panics(), PANICS_BEFORE_HALT as u64);
    }

    #[test]
    fn panics_outside_the_window_do_not_trigger_the_halt() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        let t0 = Instant::now();
        for i in 0..(PANICS_BEFORE_HALT * 3) {
            // Une panic toutes les 61 secondes : la fenetre glissante ne retient
            // jamais plus d'un evenement.
            let t = t0 + PANIC_WINDOW * (i as u32 + 1) + Duration::from_secs(i as u64);
            assert_eq!(rt.record_panic(t), RuntimeState::Running);
        }
        assert_eq!(rt.panics(), (PANICS_BEFORE_HALT * 3) as u64);
    }

    #[test]
    fn halt_is_terminal() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.emergency_halt();
        rt.degrade();
        assert_eq!(rt.state(), RuntimeState::Halted);
    }

    /// Une table vide ne doit jamais rester en attente.
    ///
    /// Defaut reel, et silencieux : l'attente n'est rechargee que lorsqu'elle est
    /// vide, et un appelant qui recoit une taille nulle n'accuse pas reception. Une
    /// seule interrogation faite avant qu'une unite ne soit enregistree suffisait donc
    /// a bloquer la livraison des niveaux pour toute la partie. Le mod annoncait
    /// 2 647 methodes sondees, zero sonde armee, et ne mesurait plus que par
    /// echantillonnage de piles — sans le moindre message.
    #[test]
    fn an_empty_level_table_never_stays_pending() {
        let _guard = test_lock();
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();

        // Aucune unite enregistree : la table existe mais elle est vide.
        assert!(
            rt.pending_probe_levels().is_none(),
            "une table vide n'a rien a transmettre"
        );

        // Une unite apparait : la table suivante doit pouvoir etre prise.
        rt.register_workload(&WorkDescriptor::default(), rfx_model::WorkId(1));
        rt.tick_begin(1, Side::Server, Instant::now());
        rt.tick_end(Instant::now());

        let levels = rt
            .pending_probe_levels()
            .expect("la table doit etre livrable");
        assert_eq!(levels.len(), 1, "une unite enregistree, un niveau");
        assert_ne!(
            levels[0], 0,
            "sous le plafond LIGHT une unite froide doit etre armee en COUNTER,              faute de quoi le sondage ne mesure rien"
        );
    }

    /// Le statut doit rester lisible par Java, champ signe compris.
    ///
    /// Troisieme defaut de cette famille en une journee. Celui-ci : trois differences
    /// signees ajoutees a `ProfilerStatus` pour diagnostiquer le bruit de la ligne de
    /// base. `CborReader` n'avait aucun `case 1` — les entiers negatifs n'etaient pas
    /// supportes du tout — et le blob ENTIER devenait illisible. Le fichier de campagne
    /// perdait d'un coup le niveau du profileur et la ligne de base, sans message.
    ///
    /// Le statut porte des valeurs qui n'existent qu'a l'execution : ce test le
    /// remplit avec une mesure de ligne de base et une unite de travail, sinon il ne
    /// verifierait que la carcasse.
    /// R-533 : la base ne depasse ni `cache.max_memory_mb`, ni ce que le budget natif
    /// laisse libre.
    #[test]
    fn the_database_cap_respects_the_native_budget() {
        const MIB: usize = 1024 * 1024;
        let mut rt = Runtime::new(RuntimeConfig::default());
        assert_eq!(rt.cache_cap_bytes(), 128 * MIB, "cache.max_memory_mb");

        let mut tight = Runtime::new(RuntimeConfig {
            max_native_mb: 16,
            ..RuntimeConfig::default()
        });
        assert!(tight.acquire_probe_buffer(1).is_some());
        let cap = tight.cache_cap_bytes();
        assert!(cap < 16 * MIB, "borne par le budget natif : {cap}");
        assert_eq!(
            cap as u64,
            tight.budget.limit() - tight.budget.in_use(),
            "ce que les tampons de sonde laissent"
        );
    }

    /// C-09 (ADR-049) : les mesures du profileur atteignent le fichier. Le serveur de
    /// test du jeu s'arrete apres un tick, trop tot pour le montrer : ce test fait
    /// tourner quarante ticks avec de vrais enregistrements de sonde.
    /// C-07 (ADR-051) : une unite sondee qui tourne devient chaude, son graphe est
    /// construit hors du verrou du registre, et le statut le publie.
    #[test]
    fn a_hot_probed_workload_gets_its_call_graph() {
        use crate::analysis::tests::{drive, fixtures, hierarchy};
        use crate::analysis::StepState;
        use rfx_memory::probe_buffer::{ProbeRecord, RecordKind, PROBE_RECORD_SIZE};

        let classes = fixtures();
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();
        let descriptor = WorkDescriptor {
            owner_id: "fixtures".to_owned(),
            class_internal_name: "fixtures/Calls".to_owned(),
            method_name: "vehicle".to_owned(),
            method_descriptor: "(Lfixtures/Vehicle;)I".to_owned(),
            ..WorkDescriptor::default()
        };
        let work_id = rfx_model::WorkId::compute(&descriptor);
        let probe_id = rt.register_workload(&descriptor, work_id).expect("sondee");
        assert!(rt.acquire_probe_buffer(3).is_some());
        let record = ProbeRecord {
            probe_id,
            value: 50_000,
            kind: RecordKind::Exit.to_byte(),
            ..ProbeRecord::default()
        };
        for tick in 1..=40 {
            rt.tick_begin(tick, Side::Server, Instant::now());
            let buffer = rt.probe_buffers.get_mut(3).expect("tampon");
            assert!(buffer.write_at(0, &record.encode()));
            rt.flush_probe_buffer(3, PROBE_RECORD_SIZE);
            rt.tick_end(Instant::now());
        }

        let (shared, staged) = rt.analysis_handoff();
        assert_eq!(staged.len(), 1, "la methode sondee attend l'analyse");
        let hot = rt.hot_workloads();
        assert_eq!(
            hot.iter().map(|h| h.work_id).collect::<Vec<_>>(),
            vec![work_id],
            "mesuree, donc chaude"
        );
        assert!(hot[0].observation_quality > 0.0);
        let (status, bytes) = {
            let mut analysis = shared.lock().unwrap();
            for (id, method, side) in staged {
                analysis.note(id, method, side);
            }
            analysis.declare(hierarchy(&classes));
            assert_eq!(drive(&mut analysis, &hot, &classes), StepState::Finished);
            (analysis.status(), analysis.estimated_bytes())
        };
        assert!(rt.publish_analysis(status, bytes));
        let published = rt.status();
        assert_eq!(published.analysis.graphs, 1);
        assert_eq!(published.analysis.resolved_calls, 1);
        assert!(published.probes.native_bytes >= bytes, "memoire comptee");
        assert!(published
            .components
            .iter()
            .any(|component| component.id == "C-07" && component.active));
        assert!(published
            .components
            .iter()
            .any(|component| component.id == "C-08" && component.active));
        assert_eq!(published.analysis.descriptors, 1, "C-08 : un descripteur");
        // ADR-068 : la publication recompte les decisions calculees ; sans mesure de
        // speedup, l'unite reste JAVA_ONLY, et chacun de ses compteurs est rempli.
        let decision = published.decision;
        assert_eq!(decision.evaluated, 1);
        assert_eq!(
            decision.strategies[rfx_model::StrategyKind::JavaOnly as usize],
            1
        );
        assert_eq!(decision.verdicts.iter().sum::<u64>(), 1);
        assert_eq!(decision.blasts.iter().sum::<u64>(), 1);
        assert_eq!(decision.correctness.iter().sum::<u64>(), 1);
        assert!(decision.risk_rules.iter().sum::<u64>() >= 1);
        // R-412 : une premiere decision est une adoption, pas un changement ; une
        // seconde publication identique ne change rien.
        assert_eq!((decision.changes, decision.locked), (0, 0));
        assert!(rt.publish_analysis(status, bytes));
        assert_eq!(rt.status().decision.changes, 0);
        assert_eq!(rt.tenures.len(), 1, "une tenue par unite decrite");

        // Un budget trop petit pour cette memoire est refuse.
        let mut tight = Runtime::new(RuntimeConfig {
            max_native_mb: 16,
            ..RuntimeConfig::default()
        });
        assert!(!tight.publish_analysis(status, 64 * 1024 * 1024));
    }

    #[test]
    fn profiler_measurements_reach_the_workload_database() {
        use rfx_memory::probe_buffer::{ProbeRecord, RecordKind, PROBE_RECORD_SIZE};

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rfx-core-db-{}-{unique}", std::process::id()));
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();
        let descriptor = WorkDescriptor {
            owner_id: "minecraft".to_owned(),
            class_internal_name: "net/minecraft/world/entity/Mob".to_owned(),
            method_name: "tick".to_owned(),
            method_descriptor: "()V".to_owned(),
            ..WorkDescriptor::default()
        };
        let work_id = rfx_model::WorkId::compute(&descriptor);
        let probe_id = rt.register_workload(&descriptor, work_id).expect("sondee");
        let open = DbOpen {
            schema: rfx_model::MODEL_SCHEMA_VERSION,
            dir: dir.to_string_lossy().into_owned(),
            minecraft: "1.20.1".to_owned(),
            ..DbOpen::default()
        };
        rt.open_db(&open).expect("ouverte");
        assert!(rt.acquire_probe_buffer(7).is_some());

        let records = [
            ProbeRecord {
                probe_id,
                value: 3,
                kind: RecordKind::Enter.to_byte(),
                ..ProbeRecord::default()
            },
            ProbeRecord {
                probe_id,
                value: 40_000,
                kind: RecordKind::Exit.to_byte(),
                ..ProbeRecord::default()
            },
        ];
        for tick in 1..=40 {
            rt.tick_begin(tick, Side::Server, Instant::now());
            let buffer = rt.probe_buffers.get_mut(7).expect("tampon");
            for (index, record) in records.iter().enumerate() {
                assert!(buffer.write_at(index * PROBE_RECORD_SIZE, &record.encode()));
            }
            rt.flush_probe_buffer(7, records.len() * PROBE_RECORD_SIZE);
            rt.tick_end(Instant::now());
        }
        while !rt.db_sync_step() {}
        assert!(rt.close_db(Duration::from_secs(30)), "ecrite a temps");
        // ADR-061 : la relecture et l'ecriture ont tourne sur le pool de l'ordonnanceur
        // (une seule tache de vidage peut servir les deux).
        // Le compteur `executed` monte apres la fin du corps de la tache, que `close_db` a
        // deja vue : on lui laisse un instant plutot que de lire un etat a mi-course.
        let started = Instant::now();
        let mut scheduler = rt.status().scheduler;
        while scheduler.executed == 0 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
            scheduler = rt.status().scheduler;
        }
        assert!(scheduler.running);
        assert!(scheduler.workers >= 1);
        assert!(scheduler.executed >= 1, "{scheduler:?}");

        let bytes = std::fs::read(dir.join(crate::db::FILE_NAME)).expect("fichier");
        let _ = std::fs::remove_dir_all(&dir);
        let decoded = rfx_cache::file::decode(&bytes).expect("lisible");
        let record = decoded
            .records
            .iter()
            .find(|record| record.id == work_id)
            .expect("unite presente");
        assert_eq!(record.descriptor, descriptor);
        assert_eq!(
            record.dynamics.total_calls,
            40 * 4,
            "trois passages et une sortie"
        );
        assert_eq!(record.dynamics.last_seen_tick, 40);
    }

    /// Un tick ouvert et jamais ferme (arret du jeu au milieu d'un tick) ne retient ni la
    /// fermeture de la base ni la destruction du runtime. Le tout tourne sur un fil a
    /// part, sous un delai de garde inferieur au delai de fermeture : un defaut fait
    /// echouer le test au lieu de le bloquer.
    #[test]
    fn closing_inside_an_open_tick_does_not_wait_for_a_tick_end() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rfx-core-window-{}-{unique}", std::process::id()));
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.tick_begin(1, Side::Server, Instant::now());
        rt.open_db(&DbOpen {
            schema: rfx_model::MODEL_SCHEMA_VERSION,
            dir: dir.to_string_lossy().into_owned(),
            ..DbOpen::default()
        })
        .expect("ouverte");
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let closed = rt.close_db(Duration::from_secs(120));
            drop(rt);
            let _ = done.send(closed);
        });
        let closed = wait.recv_timeout(Duration::from_secs(30));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            closed,
            Ok(true),
            "fermeture retenue par la fenetre critique"
        );
    }

    /// ADR-069, de bout en bout : une unite sondee est relevee tick par tick, ses ticks
    /// sont vides hors du tick dans l'etalonnage A/A, et le statut le dit.
    #[test]
    fn a_probed_unit_feeds_the_a_a_calibration() {
        use rfx_memory::probe_buffer::{ProbeRecord, RecordKind, PROBE_RECORD_SIZE};

        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();
        let descriptor = WorkDescriptor {
            owner_id: "minecraft".to_owned(),
            class_internal_name: "net/minecraft/world/entity/Mob".to_owned(),
            method_name: "aiStep".to_owned(),
            method_descriptor: "()V".to_owned(),
            ..WorkDescriptor::default()
        };
        let work_id = rfx_model::WorkId::compute(&descriptor);
        let probe_id = rt.register_workload(&descriptor, work_id).expect("sondee");
        assert!(rt.acquire_probe_buffer(3).is_some());
        let exit = ProbeRecord {
            probe_id,
            value: 25_000,
            kind: RecordKind::Exit.to_byte(),
            ..ProbeRecord::default()
        };
        let run_ticks = |rt: &mut Runtime, from: u64, count: u64| {
            for tick in from..from + count {
                rt.tick_begin(tick, Side::Server, Instant::now());
                let buffer = rt.probe_buffers.get_mut(3).expect("tampon");
                assert!(buffer.write_at(0, &exit.encode()));
                assert!(buffer.write_at(PROBE_RECORD_SIZE, &exit.encode()));
                rt.flush_probe_buffer(3, 2 * PROBE_RECORD_SIZE);
                rt.tick_end(Instant::now());
            }
        };

        run_ticks(&mut rt, 1, 20);
        assert_eq!(rt.status().decision.traced, 0, "aucun choix avant le pas");
        assert!(rt.publish_analysis(AnalysisStatus::default(), 0));
        assert_eq!(rt.status().decision.traced, 1, "l'unite sondee est relevee");

        // Des vidages plus frequents que la capacite du releve : rien ne se perd.
        for round in 0..8 {
            run_ticks(&mut rt, 21 + round * 400, 400);
            assert!(rt.publish_analysis(AnalysisStatus::default(), 0));
        }
        let decision = rt.status().decision;
        assert!(decision.aa_ticks > 2_000, "{decision:?}");
        assert!(decision.aa_runs >= 1, "{decision:?}");
        assert_eq!(decision.aa_false_gains, 0, "cout constant : aucun gain");
        assert_eq!(decision.trace_dropped, 0);
    }

    /// ADR-069 : une unite relevee le reste tant qu'une sonde la mesure, meme si une
    /// autre la depasse au classement ; la place libre va a la nouvelle venue.
    #[test]
    fn a_traced_unit_keeps_its_slot_while_it_is_probed() {
        use rfx_memory::probe_buffer::{ProbeRecord, RecordKind, PROBE_RECORD_SIZE};

        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();
        let unit = |method: &str| WorkDescriptor {
            owner_id: "minecraft".to_owned(),
            class_internal_name: "net/minecraft/world/level/Level".to_owned(),
            method_name: method.to_owned(),
            method_descriptor: "()V".to_owned(),
            ..WorkDescriptor::default()
        };
        let mut ids = Vec::new();
        let mut probes = Vec::new();
        for method in ["tickA", "tickB", "tickC", "tickD", "tickE"] {
            let descriptor = unit(method);
            let id = rfx_model::WorkId::compute(&descriptor);
            probes.push(rt.register_workload(&descriptor, id).expect("sondee"));
            ids.push(id);
        }
        assert!(rt.acquire_probe_buffer(4).is_some());
        let exit = |probe_id, value| ProbeRecord {
            probe_id,
            value,
            kind: RecordKind::Exit.to_byte(),
            ..ProbeRecord::default()
        };
        let run = |rt: &mut Runtime, from: u64, count: u64, records: &[ProbeRecord]| {
            for tick in from..from + count {
                rt.tick_begin(tick, Side::Server, Instant::now());
                let buffer = rt.probe_buffers.get_mut(4).expect("tampon");
                for (index, record) in records.iter().enumerate() {
                    assert!(buffer.write_at(index * PROBE_RECORD_SIZE, &record.encode()));
                }
                rt.flush_probe_buffer(4, records.len() * PROBE_RECORD_SIZE);
                rt.tick_end(Instant::now());
            }
        };

        run(&mut rt, 1, 20, &[exit(probes[0], 1_000)]);
        assert!(rt.publish_analysis(AnalysisStatus::default(), 0));
        assert_eq!(rt.profiler.traced_ids(), vec![ids[0]]);

        // Les quatre autres coutent chacune cent fois plus : le classement seul ne
        // garderait pas la premiere. Une fenetre de classement passe.
        let all: Vec<ProbeRecord> = probes
            .iter()
            .enumerate()
            .map(|(i, probe)| exit(*probe, if i == 0 { 1_000 } else { 100_000 }))
            .collect();
        for round in 0..4 {
            run(&mut rt, 21 + round * 400, 400, &all);
            assert!(rt.publish_analysis(AnalysisStatus::default(), 0));
        }
        let traced = rt.profiler.traced_ids();
        assert_eq!(traced.len(), 4);
        assert_eq!(traced[0], ids[0], "la premiere garde sa place");
    }

    /// ADR-064, de bout en bout : un descripteur calcule a une partie est ecrit dans
    /// `workload.db`, relu a la partie suivante par un autre runtime, et repris par son
    /// analyse avec les memes faits.
    #[test]
    fn a_descriptor_survives_a_restart_through_the_database() {
        use crate::analysis::tests::{drive, fixtures, hierarchy};
        use crate::analysis::{Analysis, StepState};
        use rfx_memory::probe_buffer::{ProbeRecord, RecordKind, PROBE_RECORD_SIZE};

        let classes = fixtures();
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rfx-core-adr064-{}-{unique}", std::process::id()));
        let descriptor = WorkDescriptor {
            owner_id: "fixtures".to_owned(),
            class_internal_name: "fixtures/Calls".to_owned(),
            method_name: "vehicle".to_owned(),
            method_descriptor: "(Lfixtures/Vehicle;)I".to_owned(),
            ..WorkDescriptor::default()
        };
        let work_id = rfx_model::WorkId::compute(&descriptor);
        let open = DbOpen {
            schema: rfx_model::MODEL_SCHEMA_VERSION,
            dir: dir.to_string_lossy().into_owned(),
            minecraft: "1.20.1".to_owned(),
            ..DbOpen::default()
        };

        // Premiere partie : mesure, analyse, ecriture.
        let saved = {
            let mut rt = Runtime::new(RuntimeConfig::default());
            rt.start_profiler();
            let probe_id = rt.register_workload(&descriptor, work_id).expect("sondee");
            rt.open_db(&open).expect("ouverte");
            assert!(rt.acquire_probe_buffer(3).is_some());
            let record = ProbeRecord {
                probe_id,
                value: 50_000,
                kind: RecordKind::Exit.to_byte(),
                ..ProbeRecord::default()
            };
            for tick in 1..=40 {
                rt.tick_begin(tick, Side::Server, Instant::now());
                let buffer = rt.probe_buffers.get_mut(3).expect("tampon");
                assert!(buffer.write_at(0, &record.encode()));
                rt.flush_probe_buffer(3, PROBE_RECORD_SIZE);
                rt.tick_end(Instant::now());
            }
            let (shared, staged) = rt.analysis_handoff();
            let hot = rt.hot_workloads();
            let unsaved = {
                let mut analysis = shared.lock().unwrap();
                for (id, method, side) in staged {
                    analysis.note(id, method, side);
                }
                analysis.declare(hierarchy(&classes));
                assert_eq!(drive(&mut analysis, &hot, &classes), StepState::Finished);
                analysis.take_unsaved()
            };
            assert_eq!(unsaved.len(), 1);
            rt.db_note_analyses(unsaved.clone());
            while !rt.db_sync_step() {}
            assert!(rt.close_db(Duration::from_secs(30)), "ecrite a temps");
            unsaved
        };

        // Partie suivante : un autre runtime relit la base et reprend le descripteur.
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.register_workload(&descriptor, work_id).expect("sondee");
        rt.open_db(&open).expect("rouverte");
        let deadline = Instant::now() + Duration::from_secs(30);
        let restored = loop {
            if let Some(restored) = rt.db_take_restored() {
                break restored;
            }
            assert!(Instant::now() < deadline, "relecture trop longue");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(rt.close_db(Duration::from_secs(30)));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(restored, saved, "relues telles qu'ecrites");

        let mut analysis = Analysis::new(&RuntimeConfig::default());
        assert_eq!(analysis.restore(restored), 1);
        assert_eq!(
            analysis.descriptor(work_id).expect("repris").persisted(),
            saved[0].1
        );
    }

    /// R-707 : la publication rend le verrou entre deux tranches d'unites decrites ; le
    /// decompte publie ne change qu'une fois complet, et il l'est.
    #[test]
    fn the_publication_evaluates_the_units_by_slices() {
        use crate::analysis::tests::{drive, fixtures, hierarchy};
        use crate::analysis::Analysis;

        let classes = fixtures();
        let base = WorkDescriptor {
            owner_id: "fixtures".to_owned(),
            class_internal_name: "fixtures/Calls".to_owned(),
            method_name: "vehicle".to_owned(),
            method_descriptor: "(Lfixtures/Vehicle;)I".to_owned(),
            ..WorkDescriptor::default()
        };
        let work_id = rfx_model::WorkId::compute(&base);
        let saved = {
            let mut analysis = Analysis::new(&RuntimeConfig::default());
            analysis.note(
                work_id,
                rfx_analyzer::MethodRef::new(
                    &base.class_internal_name,
                    &base.method_name,
                    &base.method_descriptor,
                ),
                base.side,
            );
            analysis.declare(hierarchy(&classes));
            let hot = [HotWorkload {
                work_id,
                heat: rfx_model::Heat::Hot,
                observation_quality: 1.0,
            }];
            drive(&mut analysis, &hot, &classes);
            analysis.take_unsaved().remove(0).1
        };
        let mut rt = Runtime::new(RuntimeConfig::default());
        let units = 2 * PUBLICATION_SLICE + 1;
        let restored = (0..units)
            .map(|i| (rfx_model::WorkId(i as u64 + 1), saved.clone()))
            .collect();
        assert_eq!(rt.analysis.lock().unwrap().restore(restored), units);

        let mut scan = PublicationScan::of(&rt.analysis.lock().unwrap());
        let status = AnalysisStatus::default();
        for _ in 0..2 {
            assert_eq!(rt.publish_analysis_step(&mut scan, status, 0), None);
            assert_eq!(rt.status().decision.evaluated, 0, "rien de partiel");
        }
        assert_eq!(rt.publish_analysis_step(&mut scan, status, 0), Some(true));
        let decision = rt.status().decision;
        assert_eq!(decision.evaluated, units as u64);
        assert_eq!(
            decision.strategies[rfx_model::StrategyKind::JavaOnly as usize],
            units as u64
        );
        assert_eq!(decision.verdicts.iter().sum::<u64>(), units as u64);
    }

    fn panic_three_times(rt: &mut Runtime, subsystem: Subsystem) {
        for _ in 0..3 {
            rt.record_panic_in(subsystem, "rfx_test", "panic de test", Instant::now());
        }
    }

    /// R-523 : au seuil, le sous-systeme fautif seul est desactive ; le runtime
    /// continue et le statut le dit.
    #[test]
    fn the_threshold_disables_the_faulty_subsystem_alone() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        for _ in 0..2 {
            rt.record_panic_in(
                Subsystem::Analysis,
                "rfx_analysis_step",
                "a",
                Instant::now(),
            );
        }
        assert!(!rt.is_disabled(Subsystem::Analysis), "sous le seuil");
        rt.record_panic_in(
            Subsystem::Analysis,
            "rfx_analysis_class",
            "b",
            Instant::now(),
        );
        for subsystem in Subsystem::ALL {
            assert_eq!(
                rt.is_disabled(subsystem),
                subsystem == Subsystem::Analysis,
                "{subsystem:?}"
            );
        }
        assert_eq!(rt.state(), RuntimeState::Running);
        let status = rt.status();
        assert_eq!(status.panics, 3);
        assert_eq!(status.subsystems.len(), 1);
        let fault = &status.subsystems[0];
        assert_eq!(
            (fault.name.as_str(), fault.panics, fault.disabled),
            ("analysis", 3, true)
        );
        assert_eq!(fault.last_entry, "rfx_analysis_class");
        assert_eq!(fault.last_message, "b");
        let active = |id: &str| status.components.iter().any(|c| c.id == id && c.active);
        assert!(!active("C-07") && !active("C-08"), "analyse coupee");
    }

    /// Le seuil vient de la configuration ; le cycle de vie n'est jamais coupe seul.
    #[test]
    fn the_threshold_is_configurable_and_the_core_stays() {
        let mut rt = Runtime::new(RuntimeConfig {
            panic_threshold: 1,
            ..RuntimeConfig::default()
        });
        rt.record_panic(Instant::now());
        assert!(!rt.is_disabled(Subsystem::Core));
        rt.record_panic_in(Subsystem::Reports, "rfx_profiler_top", "", Instant::now());
        assert!(rt.is_disabled(Subsystem::Reports));
    }

    /// Le halt d'urgence reste le filet : des panics reparties sur plusieurs
    /// sous-systemes arretent tout le runtime.
    #[test]
    fn panics_spread_over_subsystems_still_halt() {
        let mut rt = Runtime::new(RuntimeConfig {
            panic_threshold: 100,
            ..RuntimeConfig::default()
        });
        let now = Instant::now();
        for n in 0..10 {
            let subsystem = Subsystem::ALL[n % Subsystem::ALL.len()];
            rt.record_panic_in(subsystem, "rfx_test", "", now);
        }
        assert_eq!(rt.state(), RuntimeState::Halted);
        assert!(!rt.is_disabled(Subsystem::Database));
    }

    /// Une mesure coupee en plein tick ne doit pas laisser la fenetre critique ouverte :
    /// les travaux de fond ne demarreraient plus jamais (R-423).
    #[test]
    fn disabling_the_profiling_releases_the_critical_window() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.tick_begin(1, Side::Server, Instant::now());
        panic_three_times(&mut rt, Subsystem::Profiling);
        let pool = rt.pool.as_ref().expect("pool demarre");
        let (sender, receiver) = std::sync::mpsc::channel();
        pool.submit_detached(
            &rfx_scheduler::TaskGroup::new(),
            rfx_scheduler::JobOptions::new(rfx_taskgraph::Priority::Background),
            move |_: &mut rfx_scheduler::TaskContext<'_>| {
                let _ = sender.send(());
                rfx_scheduler::TaskOutcome::Success
            },
        )
        .expect("soumise");
        assert!(receiver.recv_timeout(Duration::from_secs(30)).is_ok());
    }

    /// Un `tick_begin` qui attendait le verrou pendant la desactivation ne referme pas la
    /// fenetre critique : plus aucun `tick_end` ne la rouvrirait.
    #[test]
    fn a_late_tick_begin_leaves_the_critical_window_open() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        panic_three_times(&mut rt, Subsystem::Profiling);
        rt.tick_begin(1, Side::Server, Instant::now());
        let pool = rt.pool.as_ref().expect("pool demarre");
        let (sender, receiver) = std::sync::mpsc::channel();
        pool.submit_detached(
            &rfx_scheduler::TaskGroup::new(),
            rfx_scheduler::JobOptions::new(rfx_taskgraph::Priority::Background),
            move |_: &mut rfx_scheduler::TaskContext<'_>| {
                let _ = sender.send(());
                rfx_scheduler::TaskOutcome::Success
            },
        )
        .expect("soumise");
        assert!(receiver.recv_timeout(Duration::from_secs(30)).is_ok());
    }

    /// ADR-110, R-523 : sans ordonnanceur, la base ecrit sur un fil dedie ; ses panics
    /// sont comptees et imputees a la base comme celles des workers.
    #[test]
    fn panics_of_the_dedicated_database_thread_are_counted() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        let executor = rt.db.fallback_executor().expect("fil");
        for _ in 0..3 {
            assert!(executor
                .execute(Box::new(|_: &dyn rfx_cache::Fork| panic!(
                    "panic volontaire du fil dedie"
                )))
                .is_ok());
        }
        // Un dernier travail, execute apres les trois : le fil les a finis.
        let (sender, receiver) = std::sync::mpsc::channel();
        assert!(executor
            .execute(Box::new(move |_: &dyn rfx_cache::Fork| {
                let _ = sender.send(());
            }))
            .is_ok());
        assert!(receiver.recv_timeout(Duration::from_secs(30)).is_ok());
        rt.absorb_worker_panics(Instant::now());
        assert!(
            rt.is_disabled(Subsystem::Database),
            "{:?}",
            rt.status().subsystems
        );
    }

    /// Une base coupee ne note plus rien et n'ecrit plus, fermeture comprise : le
    /// fichier reste tel quel.
    #[test]
    fn a_disabled_database_writes_nothing_more() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .expect("horloge")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rfx-core-adr110-{}-{unique}", std::process::id()));
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();
        rt.register_workload(&WorkDescriptor::default(), rfx_model::WorkId(1));
        rt.open_db(&DbOpen {
            schema: rfx_model::MODEL_SCHEMA_VERSION,
            dir: dir.to_string_lossy().into_owned(),
            ..DbOpen::default()
        })
        .expect("ouverte");
        panic_three_times(&mut rt, Subsystem::Database);
        rt.register_workload(&WorkDescriptor::default(), rfx_model::WorkId(2));
        while !rt.db_sync_step() {}
        assert!(rt.status().db.disabled);
        assert_eq!(rt.status().db.pending, 0);
        assert!(rt.close_db(Duration::from_secs(30)));
        let written = dir.join("workload.db").exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!written, "rien d'ecrit apres la desactivation");
    }

    #[test]
    fn the_status_stays_readable_by_java() {
        let _guard = test_lock();
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.start_profiler();
        rt.register_workload(&WorkDescriptor::default(), rfx_model::WorkId(1));
        rt.record_panic(Instant::now());
        for tick in 1..=400 {
            rt.tick_begin(tick, Side::Server, Instant::now());
            rt.tick_end(Instant::now());
        }

        let blob = rfx_model::to_cbor(&rt.status()).expect("serialisation");

        if let Err(reason) = rfx_model::assert_java_readable(&blob) {
            panic!("le statut n'est pas lisible par Java : {reason}");
        }
    }

    #[test]
    fn status_reflects_state_and_panics() {
        let mut rt = Runtime::new(RuntimeConfig::default());
        rt.record_panic(Instant::now());
        let s = rt.status();
        assert_eq!(s.abi_version, ABI_VERSION);
        assert_eq!(s.state, "RUNNING");
        assert_eq!(s.panics, 1);
        assert!(s.components.iter().any(|c| c.id == "C-27"));
    }
}
