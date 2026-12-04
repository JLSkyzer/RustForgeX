//! C-05 : profiler — agregation des mesures et adaptation de la profondeur.
//!
//! Cahier des charges : PARTIE 5.5. Exigences : R-320 (aucune allocation dans le
//! chemin chaud), R-321 (eviction LRU au-dela du plafond), R-322 (fonctionne sans
//! aucune sonde). Invariant : INV-10 (l'overhead est mesure et borne).
//! Tests : T-140 a T-144. Maturite : `STABLE`.
//!
//! Ce crate ne mesure rien lui-meme : il recoit les enregistrements que Java a ecrits
//! dans les tampons de C-31, les agrege par unite de travail, et decide de la
//! profondeur de sondage a appliquer au tick suivant. Il ne connait ni la JVM, ni
//! Forge, ni le moindre nom de mod (INV-12).
//!
//! # Le profiler se mesure lui-meme, de deux facons
//!
//! Un profiler qui ignore son propre cout attribue aux autres un temps qu'il consomme.
//! Chaque tick, le runtime lui remet le temps qu'il a passe a profiler ; au-dela du
//! budget, la profondeur descend d'un cran, jusqu'a l'arret complet. Voir
//! [`overhead`].
//!
//! Ces compteurs ne voient que le code natif. Le cout des appels injectes dans le
//! bytecode Java leur echappe, et c'est probablement la depense dominante. Une fois
//! toutes les [`baseline::BASELINE_PERIOD_TICKS`], le profilage s'eteint donc pendant
//! vingt ticks : la difference entre les durees de tick avec et sans mesure est le
//! cout de RUSTFORGE-X, observe de l'exterieur. Voir [`baseline`] et la PARTIE 12.4.
//!
//! # Sens des dependances
//!
//! `rfx-profiler` depend de `rfx-model` et `rfx-memory`, et de rien d'autre (INV-13).
//! Il ne connait pas `rfx-core` : c'est `rfx-core` qui l'appelle, journalise `E-1201`
//! quand la profondeur descend, et transmet a Java la table des niveaux.

#![doc(html_root_url = "https://example.invalid/rustforgex")]

pub mod baseline;
pub mod level;
pub mod overhead;
pub mod store;
pub mod trace;

use std::time::Instant;

use rfx_memory::probe_buffer::{ProbeRecord, RecordKind};
use rfx_model::{Heat, ProfilerStatus};

pub use baseline::{
    BaselineEvent, BaselineMeasurement, BaselineSampler, BASELINE_PAUSE_TICKS,
    BASELINE_PERIOD_TICKS,
};
pub use level::{wants_call_context, ProbeLevel, ProfilerLevel};
pub use overhead::{OverheadMeter, OverheadVerdict, TickCost, DEFAULT_CPU_BUDGET_PCT};
pub use store::{WorkloadEntry, WorkloadStore};

/// Nombre d'unites de travail suivies par defaut (PARTIE 5.5).
pub const DEFAULT_MAX_WORKLOADS: usize = 20_000;

/// Ticks consecutifs sous la moitie du budget avant de remonter d'un cran.
///
/// Cinq secondes de jeu. Remonter plus vite ferait osciller la profondeur au rythme
/// des variations normales de charge, et chaque oscillation coute une retransmission
/// de la table des niveaux a Java.
const COMFORTABLE_TICKS_BEFORE_RAISE: u32 = 100;

/// En deca de cette valeur, une moyenne mobile est tenue pour nulle (ADR-076) : une unite
/// muette dont toutes les moyennes y sont retombees sort de la consolidation du tick.
const SETTLED_EWMA_EPSILON: f64 = 1e-3;

/// Nombre de ticks sur lesquels toutes les entrees sont examinees pour decouvrir une
/// unite active que `ingest` n'aurait pas inscrite (ADR-076).
const SCAN_SPAN_TICKS: u64 = 64;

/// Plafond d'appels par tick au-dela duquel une sonde est eteinte (ADR-038).
///
/// Sous `heavy`, six methodes vanilla faisaient de 1 055 a 8 187 appels par tick, et les
/// sondes de la plateforme portaient l'essentiel du cout du profilage (ADR-037). A mille
/// appels, une sonde coute de l'ordre de 50 us par tick si l'estimation de 50 ns par
/// appel tient — une estimation, pas une mesure (T-131). Valeur de depart, a juger par
/// campagne.
pub const MAX_CALLS_PER_TICK: f64 = 1_000.0;

/// Duree pendant laquelle une sonde plafonnee reste eteinte, en ticks (ADR-038).
///
/// Une fenetre de classement : le temps que l'echantillonnage rende le cout de la
/// methode. Au terme, la sonde se rallume pour remesurer, et se replafonne en un tick ou
/// deux si l'appel reste aussi frequent.
pub const CALL_CAP_TICKS: u64 = store::RANKING_WINDOW_TICKS;

/// Reglages du profiler effectivement lus par le code implemente.
///
/// Les budgets d'echantillonnage et de profondeur de contexte de la PARTIE 5.5 ne
/// figurent pas ici : aucun code ne les lit encore, et une option qui ne pilote rien
/// trompe l'utilisateur.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfilerConfig {
    /// Plafond d'unites de travail suivies simultanement (R-321).
    pub max_workloads: usize,
    /// Part d'un cœur accordee au profilage, en pourcentage.
    pub cpu_budget_pct: f32,
    /// Ticks entre deux mises en pause de mesure (PARTIE 12.4).
    pub baseline_period_ticks: u64,
    /// Duree d'une pause de mesure, en ticks, qui fixe aussi la taille des fenetres.
    ///
    /// C'est le reglage qui decide si la ligne de base mesure quelque chose. A vingt
    /// ticks, l'erreur type de la difference vaut environ 1,6 ms pour un signal de
    /// 250 us : la mediane resume alors du bruit, et quatorze cycles sur trente rendent
    /// une valeur negative, physiquement impossible. Le prix d'une fenetre large est
    /// que le profilage est eteint d'autant plus longtemps.
    pub baseline_pause_ticks: u32,
    /// Cycles agreges avant qu'une mesure soit rendue.
    pub baseline_cycles: u32,
}

impl Default for ProfilerConfig {
    fn default() -> Self {
        Self {
            max_workloads: DEFAULT_MAX_WORKLOADS,
            cpu_budget_pct: DEFAULT_CPU_BUDGET_PCT,
            baseline_period_ticks: baseline::BASELINE_PERIOD_TICKS,
            baseline_pause_ticks: baseline::BASELINE_PAUSE_TICKS,
            baseline_cycles: baseline::BASELINE_CYCLES,
        }
    }
}

/// Nanosecondes ecoulees depuis `from`.
fn elapsed_ns(from: Instant) -> u64 {
    u64::try_from(from.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// Ce que la cloture d'un tick a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickReport {
    /// Etat du profiler apres cloture.
    pub level: ProfilerLevel,
    /// `true` si l'etat du profiler a change pendant cette cloture.
    pub level_changed: bool,
    /// `true` si le budget d'overhead a ete depasse (`E-1201`).
    pub over_budget: bool,
    /// `true` si la table des niveaux doit etre retransmise a Java.
    pub levels_dirty: bool,
    /// `true` si le profilage est eteint pour mesurer une ligne de base (PARTIE 12.4).
    pub baseline_paused: bool,
    /// Mesure de ligne de base achevee pendant ce tick, si une a abouti.
    pub baseline: Option<BaselineMeasurement>,
    /// Unites relues par la consolidation de ce tick ; zero pendant une pause.
    pub units_consolidated: u32,
    /// `true` si un nouveau plafond a fait revoir le niveau de toutes les unites.
    pub all_units_reviewed: bool,
    /// Temps passe a consolider les mesures du tick, en nanosecondes ; zero pendant une pause.
    pub consolidate_ns: u64,
    /// Temps passe a ajuster les niveaux de sonde, en nanosecondes.
    pub adapt_ns: u64,
}

/// Code de la table des niveaux (ADR-016, ADR-084) : aucune sonde ne mesure, mais
/// l'echantillonnage de piles continue. Doit rester aligne sur `RfxProbes.SAMPLE_ONLY`.
pub const SAMPLE_ONLY_CODE: u8 = 4;

/// C-05 : agregation des mesures et adaptation de la profondeur.
#[derive(Debug)]
pub struct Profiler {
    config: ProfilerConfig,
    store: WorkloadStore,
    level: ProfilerLevel,
    overhead: OverheadMeter,
    baseline: BaselineSampler,
    records_dropped_paused: u64,
    /// Duree du dernier tick cloture, transmise avec le classement (C-35).
    last_tick_ns: u64,
    /// Profondeur demandee par l'operateur pendant une session de diagnostic.
    requested_cap: ProbeLevel,
    /// Tick auquel la session de diagnostic expire ; `0` s'il n'y en a pas.
    requested_until_tick: u64,
    /// Duree demandee pour la session en cours, en ticks.
    requested_ticks: u64,
    /// Tick auquel la session en cours a commence.
    requested_start_tick: u64,
    /// Duree demandee par la derniere session achevee, en ticks.
    last_session_requested_ticks: u64,
    /// Duree REELLEMENT obtenue par la derniere session achevee, en ticks.
    ///
    /// Sans elle, un operateur a qui l'on promet soixante secondes de chronometrage n'a
    /// aucun moyen d'apprendre que le gouverneur l'a coupe au bout de trois ticks : le
    /// classement qu'il lira ensuite sera simplement vide, ce qui ressemble a une
    /// absence de couverture (ADR-030).
    last_session_granted_ticks: u64,
    /// `true` si la derniere session a ete coupee par le gouverneur, non expiree.
    last_session_cancelled: bool,
    /// Sessions de diagnostic coupees par le gouverneur depuis le demarrage.
    sessions_cancelled: u64,
    tick: u64,
    comfortable_streak: u32,
    records_ingested: u64,
    records_unknown: u64,
    records_ignored: u64,
    samples_ingested: u64,
    zero_duration_exits: u64,
    level_changes: u64,
    levels_dirty: bool,
    /// Releve tick par tick de quelques unites, pour la chaine de mesure (ADR-069).
    tracer: trace::TickTracer,
    /// Unites a consolider a chaque tick : celles qui ont recu une mesure, celles qui ne
    /// sont pas froides, celles dont une moyenne n'est pas retombee a zero (ADR-076).
    active: Vec<u32>,
    /// Tampon de reserve de `active`, echange a chaque tick pour ne rien allouer (R-320).
    scratch: Vec<u32>,
    /// Unites consolidees au tick qui vient de se clore : la liste que parcourt
    /// l'adaptation des sondes, y compris celles qui viennent de sortir de `active`.
    processed: Vec<u32>,
    /// Prochaine entree a examiner pour la decouverte des unites actives non inscrites.
    scan_cursor: usize,
    /// Plafond de sonde du dernier passage de l'adaptation : s'il change, toutes les
    /// unites sont relues, car chacune peut devoir changer de niveau.
    last_probe_cap: Option<ProbeLevel>,
}

impl Profiler {
    /// Construit un profiler a l'arret.
    ///
    /// Rien n'est mesure tant que [`Self::start`] n'a pas ete appelee : le profiler
    /// existe bien avant que le jeu ne soit en etat d'etre observe.
    #[must_use]
    pub fn new(config: ProfilerConfig) -> Self {
        Self {
            store: WorkloadStore::new(config.max_workloads),
            overhead: OverheadMeter::new(config.cpu_budget_pct),
            baseline: BaselineSampler::with_cadence(
                config.baseline_period_ticks,
                config.baseline_pause_ticks,
                config.baseline_cycles,
            ),
            records_dropped_paused: 0,
            last_tick_ns: 0,
            requested_cap: ProbeLevel::Off,
            requested_until_tick: 0,
            requested_ticks: 0,
            requested_start_tick: 0,
            last_session_requested_ticks: 0,
            last_session_granted_ticks: 0,
            last_session_cancelled: false,
            sessions_cancelled: 0,
            config,
            level: ProfilerLevel::Off,
            tick: 0,
            comfortable_streak: 0,
            records_ingested: 0,
            records_unknown: 0,
            records_ignored: 0,
            samples_ingested: 0,
            zero_duration_exits: 0,
            level_changes: 0,
            levels_dirty: false,
            tracer: trace::TickTracer::default(),
            active: Vec::new(),
            scratch: Vec::new(),
            processed: Vec::new(),
            scan_cursor: 0,
            last_probe_cap: None,
        }
    }

    /// Demarre le profilage au niveau le moins cher (`OFF -> LIGHT`).
    ///
    /// On ne demarre pas a `NORMAL` : le cout du profilage n'a pas encore ete mesure
    /// sur cette machine, et rien n'autorise a supposer qu'il tient le budget. La
    /// remontee vers `NORMAL` puis `DEEP` se merite, tick apres tick.
    pub fn start(&mut self) {
        if self.level == ProfilerLevel::Off {
            self.set_level(ProfilerLevel::Light);
        }
    }

    /// Arrete le profilage et eteint toutes les sondes.
    pub fn stop(&mut self) {
        self.set_level(ProfilerLevel::Off);
    }

    /// Enregistre une unite de travail et rend son identifiant de sonde.
    ///
    /// Renvoie `None` si le plafond est atteint et qu'aucune unite froide n'est
    /// evincable : la methode n'est alors pas sondee, ce qui degrade la mesure sans
    /// affecter le jeu.
    pub fn register(&mut self, work_id: rfx_model::WorkId) -> Option<u32> {
        let probe_id = self.store.register(work_id)?;
        // Les listes d'unites actives ne doivent jamais grandir pendant le jeu (R-320) :
        // la capacite se prend ici, au chargement des classes. Deux fois le nombre
        // d'entrees, car une eviction suivie d'une reprise peut inscrire une unite deux
        // fois avant que la cloture du tick ne dedoublonne.
        let wanted_capacity = self.store.allocated_count().saturating_mul(2);
        for list in [&mut self.active, &mut self.scratch, &mut self.processed] {
            if list.capacity() < wanted_capacity {
                list.reserve(wanted_capacity - list.len());
            }
        }
        // Une unite dont rien n'est connu est traitee comme froide : le compteur, et
        // rien de plus, sous le plafond de l'etat courant. Attendre la fin du tick
        // pour armer la sonde perdrait les mesures du tick en cours.
        //
        // Pendant une pause de mesure, le plafond est `OFF` : armer une sonde neuve
        // ajouterait au tick pause un cout que le tick actif n'avait pas, et la ligne
        // de base mesurerait alors n'importe quoi.
        let wanted = ProbeLevel::for_heat(Heat::Cold).min(self.probe_cap());
        if let Some(entry) = self.store.get_mut(probe_id) {
            entry.level = wanted;
            if !entry.in_active {
                entry.in_active = true;
                self.active.push(probe_id);
            }
        }
        self.levels_dirty = true;
        Some(probe_id)
    }

    /// Signale une collision de `WorkId` (R-202, `E-2101`).
    pub fn report_collision(&mut self, work_id: rfx_model::WorkId) {
        self.store.report_collision(work_id);
        self.levels_dirty = true;
    }

    /// Agrege un enregistrement de sonde.
    ///
    /// Chemin chaud au sens de R-320 : cette fonction n'alloue pas. Elle est appelee
    /// une fois par enregistrement, donc potentiellement des milliers de fois par
    /// tick, mais toujours depuis le vidage de fin de tick — jamais depuis le code du
    /// jeu.
    pub fn ingest(&mut self, record: &ProbeRecord) {
        if self.baseline.is_paused() {
            // Une pause de mesure doit etre invisible pour l'etat du profiler. Les
            // rares enregistrements encore en vol decriraient une fenetre ou les
            // sondes s'eteignent : les agreger deformerait les moyennes glissantes au
            // moment precis ou l'on cherche a mesurer proprement.
            self.records_dropped_paused = self.records_dropped_paused.saturating_add(1);
            return;
        }
        let Some(entry) = self.store.get_mut(record.probe_id) else {
            self.records_unknown = self.records_unknown.saturating_add(1);
            return;
        };
        if !entry.in_active {
            // Une mesure arrive : la cloture du tick doit relire cette unite (ADR-076).
            entry.in_active = true;
            self.active.push(record.probe_id);
        }

        match record.kind() {
            RecordKind::Enter => {
                // Niveau COUNTER : ni horloge, ni un enregistrement par appel. Java
                // compte les passages dans un tableau par fil et les reverse une fois
                // par tick, chaque enregistrement portant son total dans `value`
                // (R-700). Un « plus un » ne vaut pas une traversee de frontiere.
                //
                // Zero est traite comme un : un producteur qui ne renseignerait pas la
                // valeur decrit tout de meme un passage, et le perdre serait pire que
                // le compter une fois.
                let passes = record.value.max(1);
                entry.calls_this_tick = entry.calls_this_tick.saturating_add(passes);
            }
            RecordKind::Exit => {
                entry.calls_this_tick = entry.calls_this_tick.saturating_add(1);
                entry.timed_ns_this_tick = entry.timed_ns_this_tick.saturating_add(record.value);
                entry.timed_exits_this_tick = entry.timed_exits_this_tick.saturating_add(1);
                entry.dynamics.cpu_ns.record(record.value);
                entry.dynamics.wall_ns.record(record.value);
                if record.value == 0 {
                    // Java remet zero quand l'horloge a recule (FM-12). Une horloge
                    // trop grossiere produit la meme valeur : les deux cas se comptent
                    // ensemble, et l'observation est conservee telle quelle.
                    self.zero_duration_exits = self.zero_duration_exits.saturating_add(1);
                }
            }
            RecordKind::Alloc => {
                entry.alloc_bytes_this_tick =
                    entry.alloc_bytes_this_tick.saturating_add(record.value);
            }
            RecordKind::Sample => {
                entry.sampled_hits = entry.sampled_hits.saturating_add(1);
                entry.sampled_ns_this_tick =
                    entry.sampled_ns_this_tick.saturating_add(record.value);
                self.samples_ingested = self.samples_ingested.saturating_add(1);
            }
            RecordKind::Event | RecordKind::Unknown(_) => {
                // Les evenements Forge relevent de C-06, et une nature inconnue ne se
                // devine pas : l'enregistrement est compte, jamais interprete.
                self.records_ignored = self.records_ignored.saturating_add(1);
            }
        }

        self.records_ingested = self.records_ingested.saturating_add(1);
    }

    /// Cloture le tick : consolide les mesures, adapte la profondeur.
    ///
    /// Ce n'est pas le chemin chaud : les quantiles y sont recalcules, ce qui coute
    /// bien plus qu'un enregistrement.
    pub fn end_tick(&mut self, cost: TickCost) -> TickReport {
        self.tick = self.tick.saturating_add(1);
        let tick = self.tick;
        // Retenue pour le classement : sans elle, `/rfx top` ne peut rendre que des
        // microsecondes, la ou une part du tick dit quoi faire.
        self.last_tick_ns = cost.tick_ns;

        // Pendant une pause de mesure, le profiler ne fait rien : ni consolidation, ni
        // integration au budget. C'est le sens meme d'une ligne de base — le tick doit
        // couter ce qu'il couterait sans nous. Consolider ici ajouterait au tick pause
        // une depense que la comparaison attribuerait ensuite au jeu, et refroidirait
        // vingt ticks durant des unites de travail qui n'ont rien cesse de faire.
        let paused = self.baseline.is_paused();
        let mut consolidate_ns = 0;
        if !paused {
            let from = Instant::now();
            self.consolidate(tick);
            consolidate_ns = elapsed_ns(from);
        }

        // Avant le verdict : une session arrivee a son terme s'est bien deroulee, et la
        // cloturer ici evite qu'un depassement du meme tick la compte annulee.
        self.expire_session_if_due();

        let event = self.baseline.record_tick(tick, cost);

        let mut verdict = if paused {
            OverheadVerdict::WithinBudget
        } else {
            self.overhead.record_tick(cost)
        };

        let mut measurement = None;
        match event {
            BaselineEvent::PauseBegan => {
                // `adapt_probe_levels` lira le nouveau plafond ; a `THROTTLED` aucun
                // niveau ne change, mais l'echantillonnage doit cesser (ADR-084).
                self.levels_dirty = true;
            }
            BaselineEvent::PauseEnded(result) => {
                self.levels_dirty = true;
                measurement = result;
                if let Some(measured) = result {
                    // Une mesure prime sur une estimation (R-770) : elle voit le cout
                    // des appels injectes dans le bytecode, que les compteurs natifs
                    // ne peuvent pas voir.
                    if self.overhead.record_baseline(measured) == OverheadVerdict::OverBudget {
                        verdict = OverheadVerdict::OverBudget;
                    }
                }
            }
            BaselineEvent::None => {}
        }

        let before = self.level;
        self.apply_verdict(verdict);
        let level_changed = before != self.level;

        // La profondeur des sondes se recalcule apres l'eventuel changement d'etat :
        // le plafond global vient d'etre revu, et il prime sur la chaleur.
        let from = Instant::now();
        let all_units_reviewed = self.adapt_probe_levels();
        let adapt_ns = elapsed_ns(from);
        let units_consolidated = if paused { 0 } else { self.processed.len() };

        TickReport {
            units_consolidated: u32::try_from(units_consolidated).unwrap_or(u32::MAX),
            all_units_reviewed,
            consolidate_ns,
            adapt_ns,
            level: self.level,
            level_changed,
            over_budget: verdict == OverheadVerdict::OverBudget,
            levels_dirty: self.levels_dirty,
            baseline_paused: self.baseline.is_paused(),
            baseline: measurement,
        }
    }

    /// Integre les compteurs du tick dans les mesures glissantes.
    fn consolidate(&mut self, tick: u64) {
        let window = self.store.window_ticks();
        // Avant la remise a zero : le releve garde le cout de ce tick-ci, et seulement
        // les ticks ou l'unite a ete chronometree. Au plus quatre lectures directes.
        for slot in 0..trace::TRACE_SLOTS {
            let Some((work_id, probe_id)) = self.tracer.traced().nth(slot) else {
                break;
            };
            let Some(entry) = self.store.get(probe_id) else {
                continue;
            };
            if entry.work_id == work_id && entry.timed_exits_this_tick > 0 {
                let traced = trace::TickTrace {
                    tick,
                    timed_ns: entry.timed_ns_this_tick,
                    timed_exits: entry.timed_exits_this_tick,
                };
                self.tracer.push(probe_id, work_id, traced);
            }
        }
        self.discover_active_units();
        let mut processed = std::mem::take(&mut self.processed);
        processed.clear();
        let mut pending = std::mem::take(&mut self.active);
        let mut kept = std::mem::take(&mut self.scratch);
        kept.clear();
        for probe_id in pending.drain(..) {
            let Some(entry) = self.store.get_mut(probe_id) else {
                continue;
            };
            if entry.consolidated_tick == tick {
                continue;
            }
            entry.consolidated_tick = tick;
            processed.push(probe_id);
            let calls = entry.calls_this_tick;
            let sampled = entry.sampled_ns_this_tick;

            entry.dynamics.calls_per_tick.update(calls as f64);
            entry.dynamics.total_calls = entry.dynamics.total_calls.saturating_add(calls);
            entry
                .sampled_ns_per_tick
                .update(entry.sampled_ns_this_tick as f64);
            entry.window_sampled_ns = entry.window_sampled_ns.saturating_add(sampled);
            entry
                .dynamics
                .alloc_bytes
                .update(entry.alloc_bytes_this_tick as f64);

            if calls > 0 || sampled > 0 {
                entry.dynamics.last_seen_tick = tick;
            }

            // Une unite muette et deja froide ne changera pas de classe : recalculer
            // ses quantiles a chaque tick couterait, sur vingt mille unites, bien plus
            // que ce que le profilage lui-meme s'autorise.
            if calls > 0 || sampled > 0 || entry.dynamics.heat != Heat::Cold {
                entry.dynamics.refresh();
                // ADR-075 : la chaleur suit le cout de la fenetre de classement, pas la
                // moyenne mobile a cinq ticks, qui laisse `COLD` une unite prelevee de loin
                // en loin.
                entry.dynamics.heat = Heat::classify(entry.heat_cost_ns_per_tick(window));
            }

            entry.calls_this_tick = 0;
            entry.sampled_ns_this_tick = 0;
            entry.alloc_bytes_this_tick = 0;
            entry.timed_ns_this_tick = 0;
            entry.timed_exits_this_tick = 0;

            if Self::is_settled(entry, tick) {
                entry.in_active = false;
            } else {
                kept.push(probe_id);
            }
        }
        // Les deux tampons gardent leur capacite : le chemin chaud n'alloue pas (R-320).
        self.active = kept;
        self.processed = processed;
        pending.clear();
        self.scratch = pending;
        self.store.close_ranking_tick(&mut self.active);
    }

    /// `true` si la cloture du tick n'a plus rien a faire de cette unite (ADR-076).
    ///
    /// Une unite muette et froide dont les moyennes sont retombees a zero ne change plus
    /// d'etat : la relire a chaque tick ne ferait que parcourir de la memoire. Elle
    /// reste inscrite tant qu'une mesure, une chaleur ou un plafond d'appels la concerne.
    fn is_settled(entry: &store::WorkloadEntry, tick: u64) -> bool {
        entry.dynamics.heat == Heat::Cold
            && entry.calls_this_tick == 0
            && entry.sampled_ns_this_tick == 0
            && entry.alloc_bytes_this_tick == 0
            && entry.call_capped_until_tick <= tick
            && entry.dynamics.calls_per_tick.value() < SETTLED_EWMA_EPSILON
            && entry.sampled_ns_per_tick.value() < SETTLED_EWMA_EPSILON
            && entry.dynamics.alloc_bytes.value() < SETTLED_EWMA_EPSILON
    }

    /// Inscrit les unites actives que rien n'a signalees : un filet, pas le chemin normal.
    ///
    /// Les mesures arrivent par `ingest`, qui inscrit l'unite. Mais une entree modifiee
    /// par un autre chemin ne serait jamais relue. Chaque tick examine donc une tranche
    /// des entrees, de sorte que toutes le sont en `SCAN_SPAN_TICKS` ticks.
    fn discover_active_units(&mut self) {
        let total = self.store.allocated_count();
        if total == 0 {
            return;
        }
        let slice = total.div_ceil(SCAN_SPAN_TICKS as usize).max(1);
        for _ in 0..slice {
            if self.scan_cursor >= total {
                self.scan_cursor = 0;
            }
            let index = self.scan_cursor;
            self.scan_cursor += 1;
            let Ok(probe_id) = u32::try_from(index) else {
                continue;
            };
            let tick = self.tick;
            if let Some(entry) = self.store.get_mut(probe_id) {
                if !entry.in_active && !Self::is_settled(entry, tick) {
                    entry.in_active = true;
                    self.active.push(probe_id);
                }
            }
        }
    }

    /// Applique le verdict de l'auto-mesure a l'etat du profiler.
    fn apply_verdict(&mut self, verdict: OverheadVerdict) {
        match verdict {
            OverheadVerdict::OverBudget => {
                self.comfortable_streak = 0;
                // Une session de diagnostic ne survit pas a un depassement de budget :
                // l'operateur a demande de la profondeur, pas de degrader le jeu.
                // L'annuler est alors LA reduction (ADR-083) : le niveau de base
                // n'est juge que sur des ticks ou la session ne coute plus rien.
                if self.requested_until_tick != 0 {
                    self.clear_requested_depth();
                } else if self.level != ProfilerLevel::Off {
                    self.set_level(self.level.reduce());
                }
                self.overhead.restart_window();
            }
            OverheadVerdict::Comfortable => {
                self.comfortable_streak = self.comfortable_streak.saturating_add(1);
                // La permission de monter vient de la derniere ligne de base, jamais
                // des compteurs seuls : ils ne voient pas les appels injectes dans le
                // bytecode. Constate deux fois en production — le profiler atteignait
                // DEEP en vingt-cinq secondes alors que son cout reel etait de 32 %,
                // puis y revenait en quinze secondes apres chaque reduction. C'est
                // l'argument de `start`, prolonge a toute la vie du profiler.
                if !self.overhead.baseline_allows_raise() {
                    return;
                }
                if self.comfortable_streak >= COMFORTABLE_TICKS_BEFORE_RAISE {
                    self.comfortable_streak = 0;
                    let raised = self.level.raise();
                    if raised != self.level {
                        self.set_level(raised);
                    }
                }
            }
            OverheadVerdict::WithinBudget => {
                self.comfortable_streak = 0;
            }
        }
    }

    /// Plafond de profondeur applicable a l'instant present.
    ///
    /// Pendant une pause de mesure, il vaut `OFF` quel que soit l'etat du profiler :
    /// la pause n'est pas un changement d'etat, c'est une extinction temporaire des
    /// sondes. L'etat, lui, ne bouge pas, et la profondeur revient d'elle-meme a la
    /// fin de la pause puisqu'elle se deduit de la chaleur.
    fn probe_cap(&self) -> ProbeLevel {
        if self.baseline.is_paused() {
            return ProbeLevel::Off;
        }
        let automatic = self.level.max_probe_level();
        // Une demande d'operateur releve le plafond, elle ne l'abaisse jamais : le
        // gouverneur reste maitre a la baisse, et une session de diagnostic ne peut pas
        // empecher le profileur de se proteger.
        if self.tick < self.requested_until_tick {
            return automatic.max(self.requested_cap);
        }
        automatic
    }

    /// Ouvre une session de diagnostic a la demande de l'operateur (C-35, C-38).
    ///
    /// # Pourquoi cette porte existe
    ///
    /// Le plafond automatique vaut `COUNTER` tant que le profileur est a `LIGHT`, et il
    /// n'en sort qu'apres une ligne de base — laquelle demande soixante-quatre minutes a
    /// la cadence par defaut (ADR-024). Aucune sonde n'est donc chronometree pendant la
    /// premiere heure, et `/rfx top` ne peut rendre que de l'echantillonnage.
    ///
    /// Lever le garde-fou automatique serait une faute : ADR-020 l'a pose parce que les
    /// compteurs ne voient pas le cout des appels injectes, et le profileur atteignait
    /// `DEEP` en vingt-cinq secondes alors qu'il coutait 32 %. Mais un operateur qui
    /// demande un diagnostic **sait** qu'il paie, et pour une duree qu'il choisit.
    ///
    /// La demande expire seule, et le gouverneur l'annule si le budget est depasse : on
    /// ne peut pas s'en servir pour desarmer la protection.
    ///
    /// @param level profondeur demandee
    /// @param ticks duree de la session, en ticks
    pub fn request_depth(&mut self, level: ProbeLevel, ticks: u64) {
        self.requested_cap = level;
        self.requested_until_tick = self.tick.saturating_add(ticks);
        self.requested_ticks = ticks;
        self.requested_start_tick = self.tick;
        // Les niveaux sont recalcules au prochain `end_tick` ; les marquer sales ici
        // fait partir la table sans attendre qu'une chaleur change.
        self.levels_dirty = true;
    }

    /// Annule la session de diagnostic en cours, s'il y en a une.
    ///
    /// Consigne ce qu'elle a reellement dure. Une session coupee en silence se lit comme
    /// un classement vide, donc comme une absence de couverture — c'est exactement ce
    /// qu'une campagne a conclu a tort (ADR-030).
    pub fn clear_requested_depth(&mut self) {
        if self.requested_until_tick != 0 {
            self.close_session(true);
            self.requested_until_tick = 0;
            self.levels_dirty = true;
        }
    }

    /// Consigne la fin d'une session de diagnostic.
    fn close_session(&mut self, cancelled: bool) {
        self.last_session_requested_ticks = self.requested_ticks;
        self.last_session_granted_ticks = self.tick.saturating_sub(self.requested_start_tick);
        self.last_session_cancelled = cancelled;
        if cancelled {
            self.sessions_cancelled = self.sessions_cancelled.saturating_add(1);
        }
    }

    /// Cloture une session arrivee a son terme, pour qu'elle se rapporte comme les autres.
    fn expire_session_if_due(&mut self) {
        if self.requested_until_tick != 0 && self.tick >= self.requested_until_tick {
            self.close_session(false);
            self.requested_until_tick = 0;
            self.levels_dirty = true;
        }
    }

    /// Duree demandee par la derniere session de diagnostic achevee, en ticks.
    #[must_use]
    pub fn last_session_requested_ticks(&self) -> u64 {
        self.last_session_requested_ticks
    }

    /// Duree reellement obtenue par la derniere session achevee, en ticks.
    #[must_use]
    pub fn last_session_granted_ticks(&self) -> u64 {
        self.last_session_granted_ticks
    }

    /// `true` si la derniere session achevee a ete coupee par le gouverneur.
    #[must_use]
    pub fn last_session_cancelled(&self) -> bool {
        self.last_session_cancelled
    }

    /// Sessions de diagnostic coupees par le gouverneur depuis le demarrage.
    #[must_use]
    pub fn sessions_cancelled(&self) -> u64 {
        self.sessions_cancelled
    }

    /// Ticks restants a la session de diagnostic, ou `0` s'il n'y en a pas.
    #[must_use]
    pub fn requested_depth_ticks_left(&self) -> u64 {
        self.requested_until_tick.saturating_sub(self.tick)
    }

    /// Aligne la profondeur de chaque sonde sur la chaleur, sous le plafond global.
    ///
    /// Rend `true` si toutes les unites ont ete revues.
    fn adapt_probe_levels(&mut self) -> bool {
        let cap = self.probe_cap();
        let now = self.tick;
        let mut dirty = false;
        let all = self.last_probe_cap != Some(cap);
        if !all {
            // Le plafond n'a pas bouge : seules les unites consolidees ce tick ont pu
            // changer de chaleur ou de plafond d'appels, donc de niveau (ADR-076).
            for &probe_id in &self.processed {
                if let Some(entry) = self.store.get_mut(probe_id) {
                    dirty |= Self::adapt_level(entry, cap, now);
                }
            }
        } else {
            // Nouveau plafond : chaque unite peut devoir changer de niveau.
            self.last_probe_cap = Some(cap);
            for entry in self.store.iter_mut() {
                dirty |= Self::adapt_level(entry, cap, now);
            }
        }
        self.levels_dirty |= dirty;
        all
    }

    /// Aligne le niveau d'une sonde sur sa chaleur ; `true` si le niveau a change.
    fn adapt_level(entry: &mut store::WorkloadEntry, cap: ProbeLevel, now: u64) -> bool {
        let wanted = if entry.call_capped_until_tick > now {
            ProbeLevel::Off
        } else if entry.level != ProbeLevel::Off
            && entry.dynamics.calls_per_tick.value() > MAX_CALLS_PER_TICK
        {
            // Plafond par sonde (ADR-038) : une methode appelee des milliers de fois
            // par tick paie sa sonde a chaque appel. On l'eteint, elle seule, pour
            // une fenetre ; l'echantillonnage continue d'en rendre le cout. Le
            // delai est indispensable : eteinte, la sonde ne compte plus ses appels,
            // et sans lui elle se rallumerait au tick suivant.
            entry.call_capped_until_tick = now.saturating_add(CALL_CAP_TICKS);
            ProbeLevel::Off
        } else {
            ProbeLevel::for_heat(entry.dynamics.heat).min(cap)
        };
        if entry.level == wanted {
            return false;
        }
        entry.level = wanted;
        true
    }

    /// Sondes eteintes en ce moment par le plafond d'appels par tick (ADR-038).
    fn call_capped_count(&self) -> u64 {
        let now = self.tick;
        self.store
            .iter()
            .filter(|e| e.live && e.call_capped_until_tick > now)
            .count() as u64
    }

    /// Change l'etat du profiler et marque la table des niveaux a retransmettre.
    fn set_level(&mut self, level: ProfilerLevel) {
        if self.level == level {
            return;
        }
        self.level = level;
        self.level_changes = self.level_changes.saturating_add(1);
        self.levels_dirty = true;
    }

    /// Rend la table des niveaux si elle a change depuis le dernier appel.
    ///
    /// Renvoyer `None` evite de retraverser la frontiere pour retransmettre une table
    /// identique a la precedente : le cas le plus frequent, de loin.
    pub fn take_levels(&mut self) -> Option<Vec<u8>> {
        if !self.levels_dirty {
            return None;
        }
        self.levels_dirty = false;
        let mut table = self.store.levels();
        // `THROTTLED` eteint les sondes mais echantillonne encore (R-322, ADR-084) ; une
        // pause de mesure et `OFF` eteignent tout, echantillonnage compris.
        if self.level == ProfilerLevel::Throttled && !self.baseline.is_paused() {
            for code in &mut table {
                if *code == ProbeLevel::Off.code() {
                    *code = SAMPLE_ONLY_CODE;
                }
            }
        }
        Some(table)
    }

    /// Etat courant du profiler.
    #[must_use]
    pub fn level(&self) -> ProfilerLevel {
        self.level
    }

    /// Duree du dernier tick cloture, en nanosecondes ; `0` avant le premier.
    #[must_use]
    pub fn last_tick_ns(&self) -> u64 {
        self.last_tick_ns
    }

    /// Classement des unites les plus couteuses, duree de tick comprise (C-35).
    ///
    /// Passe par le profiler et non directement par la table : lui seul connait la
    /// duree du dernier tick, sans laquelle l'afficheur ne peut rendre qu'un nombre de
    /// microsecondes — inexploitable pour qui administre un serveur.
    #[must_use]
    pub fn top(&self, limit: usize) -> rfx_model::TopWorkloads {
        let mut top = self.store.top(limit);
        top.tick_ns = self.last_tick_ns;
        top
    }

    /// Table des unites de travail, en modification.
    ///
    /// Reservee aux tests et au reglage interne : le profiler est seul juge de la
    /// profondeur des sondes, et la modifier de l'exterieur contournerait le plafond.
    #[cfg(test)]
    fn store_mut(&mut self) -> &mut WorkloadStore {
        &mut self.store
    }

    /// Choisit les unites relevees tick par tick (ADR-069), au plus
    /// [`trace::TRACE_SLOTS`] ; les unites inconnues sont ignorees. Hors du tick.
    pub fn select_traced(&mut self, work_ids: &[rfx_model::WorkId]) {
        let chosen: Vec<(rfx_model::WorkId, u32)> = work_ids
            .iter()
            .filter_map(|id| self.store.probe_id_of(*id).map(|probe| (*id, probe)))
            .collect();
        self.tracer.select(&chosen);
    }

    /// Rend puis oublie les ticks releves de chaque unite. Hors du tick.
    pub fn drain_traces(&mut self, f: impl FnMut(rfx_model::WorkId, &[trace::TickTrace])) {
        self.tracer.drain(f);
    }

    /// Ticks perdus parce qu'un releve etait plein.
    #[must_use]
    pub fn trace_dropped(&self) -> u64 {
        self.tracer.dropped()
    }

    /// Unites relevees tick par tick en ce moment, dans l'ordre de leur choix.
    #[must_use]
    pub fn traced_ids(&self) -> Vec<rfx_model::WorkId> {
        self.tracer.traced().map(|(id, _)| id).collect()
    }

    /// Unites relevees tick par tick en ce moment.
    #[must_use]
    pub fn traced_count(&self) -> u64 {
        self.tracer.traced().count() as u64
    }

    /// Table des unites de travail.
    #[must_use]
    pub fn store(&self) -> &WorkloadStore {
        &self.store
    }

    /// Reglages en vigueur.
    #[must_use]
    pub fn config(&self) -> ProfilerConfig {
        self.config
    }

    /// Auto-mesure du cout du profilage, par compteurs.
    #[must_use]
    pub fn overhead(&self) -> &OverheadMeter {
        &self.overhead
    }

    /// Cycle de mesure par mise en pause (PARTIE 12.4).
    #[must_use]
    pub fn baseline(&self) -> &BaselineSampler {
        &self.baseline
    }

    /// `true` si le profilage est temporairement eteint pour mesurer une ligne de base.
    #[must_use]
    pub fn baseline_paused(&self) -> bool {
        self.baseline.is_paused()
    }

    /// Ticks clotures depuis le demarrage.
    #[must_use]
    pub fn ticks(&self) -> u64 {
        self.tick
    }

    /// Etat publie (`rfx.profiler.*`).
    ///
    /// Les pourcentages sont convertis en centiemes : le blob de statut ne transporte
    /// que des entiers, par choix assume du lecteur CBOR de Java.
    #[must_use]
    pub fn status(&self) -> ProfilerStatus {
        // `baseline_measurements` a zero signifie « pas encore mesure ». Les champs
        // qui en dependent valent alors zero, et l'affichage doit le dire ainsi plutot
        // que d'annoncer un cout nul, qui serait faux (R-770).
        let baseline = self.overhead.last_baseline();
        ProfilerStatus {
            level: self.level.label().to_owned(),
            workloads_tracked: self.store.live_count() as u64,
            probes_allocated: self.store.allocated_count() as u64,
            overhead_pct_x100: pct_x100(self.overhead.overhead_pct()),
            mspt_pct_x100: pct_x100(self.overhead.mspt_pct()),
            records_ingested: self.records_ingested,
            records_unknown: self.records_unknown,
            records_ignored: self.records_ignored,
            samples_ingested: self.samples_ingested,
            evictions: self.store.evictions(),
            collisions: self.store.collisions(),
            zero_duration_exits: self.zero_duration_exits,
            level_changes: self.level_changes,
            profile_requested_ticks: self.last_session_requested_ticks,
            profile_granted_ticks: self.last_session_granted_ticks,
            profile_cancelled: self.last_session_cancelled,
            profile_sessions_cancelled: self.sessions_cancelled,
            call_capped: self.call_capped_count(),
            baseline_measurements: self.baseline.measurements(),
            baseline_overhead_ns: baseline.map_or(0, |m| m.overhead_ns),
            baseline_overhead_pct_x100: baseline.map_or(0, |m| pct_x100(m.overhead_pct())),
            baseline_cycles: baseline.map_or(0, |m| u64::from(m.cycles)),
            baseline_delta_min_ns: baseline.map_or(0, |m| m.delta_min_ns),
            baseline_delta_max_ns: baseline.map_or(0, |m| m.delta_max_ns),
            baseline_positive_cycles: baseline.map_or(0, |m| u64::from(m.positive_cycles)),
            baseline_tick: baseline.map_or(0, |m| m.tick),
            baseline_ticks_until_pause: self.baseline.ticks_until_pause(),
            records_dropped_paused: self.records_dropped_paused,
        }
    }
}

/// Convertit un pourcentage en centiemes de pourcent, borne a zero.
fn pct_x100(pct: f32) -> u64 {
    if !pct.is_finite() || pct <= 0.0 {
        return 0;
    }
    (f64::from(pct) * 100.0).round() as u64
}

impl Default for Profiler {
    fn default() -> Self {
        Self::new(ProfilerConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rfx_model::WorkId;

    fn record(probe_id: u32, kind: RecordKind, value: u64) -> ProbeRecord {
        ProbeRecord {
            probe_id,
            flags: 0,
            context_hash16: 0,
            timestamp_ns: 0,
            value,
            kind: kind.to_byte(),
        }
    }

    /// Un tick bon marche : le profilage y tient largement son budget.
    fn cheap_tick() -> TickCost {
        TickCost {
            profiling_ns: 10_000,
            tick_ns: 10_000_000,
            period_ns: 50_000_000,
        }
    }

    /// Rend une unite CRITICAL comme la production le fait : par echantillons de pile.
    ///
    /// Forcer `dynamics.heat` directement ne servirait a rien — la consolidation le
    /// recalcule a chaque tick depuis le cout observe, et une unite sans mesure
    /// retombe froide.
    fn make_critical(profiler: &mut Profiler, probe: u32) {
        let entry = profiler.store_mut().get_mut(probe).expect("entree");
        // Au-dela de HOT_MAX_NS : deux millisecondes par tick.
        entry.sampled_ns_per_tick.update(2_000_000.0);
        // ADR-075 : la chaleur se classe sur la fenetre de classement, pas sur la moyenne
        // mobile ; une unite sans sonde y est lue, il faut donc l'y renseigner aussi.
        entry.last_window_ns_per_tick = Some(2_000_000);
        entry.dynamics.heat = Heat::Critical;
    }

    fn started() -> Profiler {
        let mut profiler = Profiler::default();
        profiler.start();
        profiler
    }

    /// Un tick ou la sonde `probe` voit passer `calls` appels (niveau COUNTER).
    fn tick_with_calls(profiler: &mut Profiler, armed: &[u32], probe: u32, calls: u64) {
        for &p in armed {
            make_critical(profiler, p);
        }
        if calls > 0 {
            profiler.ingest(&record(probe, RecordKind::Enter, calls));
        }
        profiler.end_tick(cheap_tick());
    }

    #[test]
    fn a_probe_called_too_often_is_switched_off_for_a_window_then_rearmed() {
        let mut profiler = started();
        let busy = profiler.register(WorkId(1)).expect("tres appelee");
        let quiet = profiler.register(WorkId(2)).expect("peu appelee");
        let both = [busy, quiet];

        // Deux mille appels par tick : la moyenne mobile passe le plafond en quelques
        // ticks. L'autre unite, a dix appels, n'est pas concernee.
        for _ in 0..10 {
            profiler.ingest(&record(quiet, RecordKind::Enter, 10));
            tick_with_calls(&mut profiler, &both, busy, 2_000);
        }
        let level = |p: &Profiler, id: u32| p.store().get(id).expect("entree").level;
        assert_eq!(
            level(&profiler, busy),
            ProbeLevel::Off,
            "au-dela du plafond"
        );
        assert_eq!(
            level(&profiler, quiet),
            ProbeLevel::Counter,
            "sous le plafond"
        );
        assert_eq!(profiler.status().call_capped, 1);

        // Eteinte, la sonde ne compte plus rien : sans le delai, elle se rallumerait
        // aussitot. Elle reste eteinte toute la fenetre.
        for _ in 0..(CALL_CAP_TICKS - 20) {
            tick_with_calls(&mut profiler, &both, busy, 0);
        }
        assert_eq!(
            level(&profiler, busy),
            ProbeLevel::Off,
            "pendant la fenetre"
        );

        // Au terme, elle se rallume pour remesurer.
        for _ in 0..40 {
            tick_with_calls(&mut profiler, &both, busy, 0);
        }
        assert_eq!(
            level(&profiler, busy),
            ProbeLevel::Counter,
            "rallumee apres la fenetre"
        );
        assert_eq!(profiler.status().call_capped, 0);

        // Toujours aussi appelee, elle est de nouveau plafonnee.
        for _ in 0..10 {
            tick_with_calls(&mut profiler, &both, busy, 2_000);
        }
        assert_eq!(
            level(&profiler, busy),
            ProbeLevel::Off,
            "plafonnee de nouveau"
        );
    }

    /// Une unite chaude reste a COUNTER tant que le profileur est a LIGHT.
    ///
    /// C'est le verrou que la session de diagnostic ouvre : le plafond automatique vaut
    /// COUNTER a LIGHT, et le profileur n'en sort qu'apres une ligne de base — soixante-
    /// quatre minutes a la cadence par defaut (ADR-024). Aucune sonde n'est donc
    /// chronometree pendant la premiere heure de jeu.
    #[test]
    fn a_hot_workload_stays_at_counter_while_the_profiler_is_light() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);

        profiler.end_tick(cheap_tick());

        assert_eq!(profiler.level(), ProfilerLevel::Light);
        assert_eq!(
            profiler.store().get(probe).expect("entree").level,
            ProbeLevel::Counter,
            "sans demande, meme une unite CRITICAL reste au comptage"
        );
    }

    /// La demande d'operateur ouvre le plafond, pour la duree qu'il a choisie.
    #[test]
    fn an_operator_request_raises_the_cap_for_its_duration() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);

        profiler.request_depth(ProbeLevel::Deep, 100);
        profiler.end_tick(cheap_tick());

        assert_eq!(
            profiler.store().get(probe).expect("entree").level,
            ProbeLevel::Deep,
            "la demande doit permettre le chronometrage"
        );
    }

    /// Elle expire seule : une session de diagnostic ne s'oublie pas.
    #[test]
    fn an_operator_request_expires_on_its_own() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);

        profiler.request_depth(ProbeLevel::Deep, 3);
        for _ in 0..10 {
            profiler.end_tick(cheap_tick());
        }

        assert_eq!(profiler.requested_depth_ticks_left(), 0);
        assert_eq!(
            profiler.store().get(probe).expect("entree").level,
            ProbeLevel::Counter,
            "passe le delai, le plafond automatique reprend la main"
        );
    }

    /// Et elle ne peut pas desarmer la protection : un depassement de budget l'annule.
    ///
    /// Sans cela, `/rfx profile` deviendrait un moyen de neutraliser le gouverneur, ce
    /// qu'ADR-020 interdit — l'operateur demande de la profondeur, pas de degrader le
    /// jeu.
    #[test]
    fn a_budget_overrun_cancels_the_operator_request() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);
        profiler.request_depth(ProbeLevel::Deep, 10_000);

        // Des ticks dont le profilage devore le budget. Il en faut plusieurs : le
        // compteur d'overhead refuse de trancher avant d'avoir vu assez de ticks, et
        // c'est heureux — un verdict rendu sur une seule observation serait du bruit.
        for _ in 0..200 {
            profiler.end_tick(TickCost {
                profiling_ns: 5_000_000,
                tick_ns: 10_000_000,
                period_ns: 50_000_000,
            });
        }

        assert_eq!(
            profiler.requested_depth_ticks_left(),
            0,
            "la demande doit sauter"
        );
    }

    /// Et surtout : l'annulation doit se DIRE.
    ///
    /// Une session coupee en silence se lit comme un classement vide, donc comme une
    /// absence de couverture. Une campagne entiere a conclu a tort sur ce malentendu
    /// (ADR-030) : la fenetre avait bien ete ouverte, le gouverneur l'avait fermee, et
    /// rien nulle part ne le disait.
    #[test]
    fn a_cancelled_session_reports_what_it_really_lasted() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);
        profiler.request_depth(ProbeLevel::Deep, 10_000);

        for _ in 0..200 {
            profiler.end_tick(TickCost {
                profiling_ns: 5_000_000,
                tick_ns: 10_000_000,
                period_ns: 50_000_000,
            });
        }

        assert!(profiler.last_session_cancelled(), "coupee, pas expiree");
        assert_eq!(profiler.last_session_requested_ticks(), 10_000);
        let granted = profiler.last_session_granted_ticks();
        assert!(granted > 0, "elle a bien tourne un peu");
        assert!(
            granted < 10_000,
            "elle n'a pas tenu les 10 000 ticks demandes : {granted}"
        );
        assert_eq!(profiler.sessions_cancelled(), 1);

        let status = profiler.status();
        assert!(status.profile_cancelled);
        assert_eq!(status.profile_requested_ticks, 10_000);
        assert_eq!(status.profile_granted_ticks, granted);
    }

    /// Reproduction de l'essai du 2026-12-03 : une session coupee ne doit pas eteindre
    /// le profileur pour toute la partie. Le cout qui l'a coupee est celui de la
    /// session ; une fois elle annulee, le niveau de base coute de nouveau peu.
    #[test]
    fn a_cut_session_does_not_switch_the_profiler_off_for_good() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);
        for _ in 0..40 {
            profiler.end_tick(cheap_tick());
        }
        profiler.request_depth(ProbeLevel::Deep, 10_000);
        let mut guard = 0;
        while !profiler.last_session_cancelled() {
            profiler.end_tick(TickCost {
                profiling_ns: 5_000_000,
                tick_ns: 10_000_000,
                period_ns: 50_000_000,
            });
            guard += 1;
            assert!(guard < 1_000, "la session doit etre coupee");
        }
        for _ in 0..200 {
            profiler.end_tick(cheap_tick());
        }
        assert_eq!(profiler.level(), ProfilerLevel::Light);
    }

    /// Le contre-test : un niveau de base durablement trop cher descend toujours
    /// jusqu'a `OFF` (PARTIE 5.5), mais un cran par fenetre de mesure (ADR-083).
    #[test]
    fn a_lasting_overrun_still_reaches_off_one_step_per_window() {
        let mut profiler = started();
        profiler.request_depth(ProbeLevel::Deep, 10_000);
        let dear = TickCost {
            profiling_ns: 5_000_000,
            tick_ns: 10_000_000,
            period_ns: 50_000_000,
        };
        let mut changes = Vec::new();
        for tick in 1..=200u64 {
            if profiler.end_tick(dear).level_changed {
                changes.push((tick, profiler.level()));
            }
        }
        assert_eq!(
            changes,
            vec![(40, ProfilerLevel::Throttled), (60, ProfilerLevel::Off)]
        );
        assert_eq!(profiler.sessions_cancelled(), 1, "coupee au tick 20");
    }

    /// Expiree n'est pas annulee : confondre les deux ferait crier au garde-fou alors
    /// que la session s'est deroulee entierement.
    #[test]
    fn an_expired_session_is_not_reported_as_cancelled() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);

        profiler.request_depth(ProbeLevel::Deep, 3);
        for _ in 0..10 {
            profiler.end_tick(cheap_tick());
        }

        assert!(!profiler.last_session_cancelled());
        assert_eq!(profiler.last_session_requested_ticks(), 3);
        assert_eq!(
            profiler.last_session_granted_ticks(),
            3,
            "toute la duree demandee"
        );
        assert_eq!(profiler.sessions_cancelled(), 0);
    }

    /// Tant qu'aucune session n'a eu lieu, les champs valent zero et ne doivent pas se
    /// lire comme une session de duree nulle (R-660).
    #[test]
    fn no_session_yet_reports_zero_rather_than_a_zero_length_session() {
        let profiler = started();
        let status = profiler.status();

        assert_eq!(status.profile_requested_ticks, 0);
        assert_eq!(status.profile_granted_ticks, 0);
        assert!(!status.profile_cancelled);
        assert_eq!(status.profile_sessions_cancelled, 0);
    }

    #[test]
    fn a_new_profiler_measures_nothing_until_it_is_started() {
        let profiler = Profiler::default();
        assert_eq!(profiler.level(), ProfilerLevel::Off);
        assert_eq!(profiler.level().max_probe_level(), ProbeLevel::Off);
    }

    #[test]
    fn starting_begins_at_the_cheapest_level_that_still_measures() {
        let profiler = started();
        assert_eq!(profiler.level(), ProfilerLevel::Light);
        assert_eq!(profiler.level().max_probe_level(), ProbeLevel::Counter);
    }

    #[test]
    fn durations_feed_the_histogram_and_calls_are_counted() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");

        for _ in 0..10 {
            profiler.ingest(&record(probe, RecordKind::Exit, 1_000));
        }
        profiler.end_tick(cheap_tick());

        let entry = profiler.store().get(probe).expect("unite");
        assert_eq!(entry.dynamics.cpu_ns.count(), 10);
        assert_eq!(entry.dynamics.total_calls, 10);
        assert!(entry.dynamics.calls_per_tick.value() > 0.0);
    }

    #[test]
    fn counter_records_are_counted_without_a_duration() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");

        for _ in 0..5 {
            profiler.ingest(&record(probe, RecordKind::Enter, 0));
        }
        profiler.end_tick(cheap_tick());

        let entry = profiler.store().get(probe).expect("unite");
        assert_eq!(entry.dynamics.total_calls, 5);
        assert_eq!(
            entry.dynamics.cpu_ns.count(),
            0,
            "le mode compteur ne lit pas l'horloge"
        );
    }

    #[test]
    fn a_record_for_an_unknown_probe_is_counted_not_guessed() {
        let mut profiler = started();
        profiler.ingest(&record(4_242, RecordKind::Exit, 1_000));

        let status = profiler.status();
        assert_eq!(status.records_unknown, 1);
        assert_eq!(status.records_ingested, 0);
    }

    /// FM-12 : une duree nulle est conservee, et signalee.
    #[test]
    fn a_zero_duration_exit_is_recorded_and_flagged() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        profiler.ingest(&record(probe, RecordKind::Exit, 0));

        assert_eq!(profiler.status().zero_duration_exits, 1);
        let entry = profiler.store().get(probe).expect("unite");
        assert_eq!(entry.dynamics.cpu_ns.count(), 1);
    }

    /// T-141 : sous une charge couteuse, la profondeur suit la chaleur.
    #[test]
    fn depth_follows_heat_once_the_profiler_is_at_normal() {
        let mut profiler = with_short_baseline();
        // La profondeur ne remonte pas tant qu'une ligne de base n'a pas confirme
        // qu'il y a de la place (PARTIE 12.4) : on en fait aboutir une, sous budget.
        run_until_paused(&mut profiler, 10_000_000);
        run_until_measured(&mut profiler, 9_990_000);
        assert_eq!(profiler.level(), ProfilerLevel::Light, "aucune reduction");

        let cold = profiler.register(WorkId(1)).expect("froide");
        let hot = profiler.register(WorkId(2)).expect("chaude");

        // Assez de ticks bon marche pour que le profiler remonte a NORMAL.
        for _ in 0..(COMFORTABLE_TICKS_BEFORE_RAISE + 50) {
            profiler.ingest(&record(cold, RecordKind::Exit, 100));
            for _ in 0..10 {
                // 10 appels de 200 us : 2 ms par tick, donc CRITICAL.
                profiler.ingest(&record(hot, RecordKind::Exit, 200_000));
            }
            profiler.end_tick(cheap_tick());
        }

        assert_eq!(profiler.level(), ProfilerLevel::Normal);
        assert_eq!(
            profiler.store().get(hot).expect("chaude").dynamics.heat,
            Heat::Critical
        );
        assert_eq!(
            profiler.store().get(hot).expect("chaude").level,
            ProbeLevel::Timed,
            "la profondeur DEEP reste plafonnee par l'etat NORMAL"
        );
        assert_eq!(
            profiler.store().get(cold).expect("froide").level,
            ProbeLevel::Counter
        );
    }

    /// T-141 : un profilage trop cher fait descendre la profondeur, cran par cran.
    #[test]
    fn an_expensive_profiler_steps_itself_down_to_off() {
        let mut profiler = started();
        profiler.register(WorkId(1)).expect("sonde");

        let expensive = TickCost {
            profiling_ns: 20_000_000,
            tick_ns: 30_000_000,
            period_ns: 50_000_000,
        };

        let mut reached_off = false;
        for _ in 0..200 {
            let report = profiler.end_tick(expensive);
            if report.level == ProfilerLevel::Off {
                reached_off = true;
                break;
            }
        }

        assert!(reached_off, "un profilage a 40 % d'un cœur doit s'arreter");
        assert_eq!(
            profiler.status().level_changes,
            3,
            "OFF -> LIGHT au demarrage, puis LIGHT -> THROTTLED -> OFF"
        );
    }

    #[test]
    fn a_stopped_profiler_turns_every_probe_off() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        profiler.end_tick(cheap_tick());

        profiler.stop();
        profiler.end_tick(cheap_tick());

        assert_eq!(
            profiler.store().get(probe).expect("unite").level,
            ProbeLevel::Off
        );
    }

    /// ADR-069 : le releve garde le cout exact de chaque tick chronometre de l'unite
    /// choisie, tick par tick, et rien des ticks muets ni des autres unites.
    #[test]
    fn the_tick_trace_keeps_each_timed_tick_of_the_selected_unit() {
        let mut profiler = started();
        let traced = profiler.register(WorkId(1)).expect("sonde");
        let other = profiler.register(WorkId(2)).expect("sonde");
        profiler.select_traced(&[WorkId(1), WorkId(99)]);
        assert_eq!(profiler.traced_count(), 1, "l'unite inconnue est ignoree");
        let first = profiler.ticks() + 1;
        for i in 0..6_u64 {
            if i != 2 {
                // Deux sorties par tick, de duree croissante ; le tick 2 reste muet.
                profiler.ingest(&record(traced, RecordKind::Exit, 1_000 * (i + 1)));
                profiler.ingest(&record(traced, RecordKind::Exit, 1_000 * (i + 1)));
            }
            profiler.ingest(&record(other, RecordKind::Exit, 7));
            profiler.end_tick(cheap_tick());
        }
        let mut seen = Vec::new();
        profiler.drain_traces(|id, ticks| seen.push((id, ticks.to_vec())));
        let expected: Vec<trace::TickTrace> = [0_u64, 1, 3, 4, 5]
            .iter()
            .map(|i| trace::TickTrace {
                tick: first + i,
                timed_ns: 2_000 * (i + 1),
                timed_exits: 2,
            })
            .collect();
        assert_eq!(seen, vec![(WorkId(1), expected)]);
    }

    /// ADR-075 : une unite prelevee de loin en loin est classee d'apres son cout moyen, pas
    /// d'apres la moyenne mobile a cinq ticks, qui la laissait `COLD` entre deux prelevements
    /// (et donc non chronometree) alors qu'elle coute plusieurs centaines de microsecondes.
    ///
    /// Trois cadences, trois tranches : 10 ms tous les 9 ticks valent 1,1 ms par tick
    /// (`CRITICAL`), tous les 12 ticks 833 us (`HOT`), tous les 60 ticks 167 us (`WARM`).
    #[test]
    fn a_sparsely_sampled_unit_is_classified_by_its_average_cost() {
        for (periode, attendu) in [(9_u32, Heat::Critical), (12, Heat::Hot), (60, Heat::Warm)] {
            let mut profiler = started();
            let probe = profiler.register(WorkId(1)).expect("sonde");
            for tick in 1..=360_u32 {
                if tick % periode == 0 {
                    profiler.ingest(&record(probe, RecordKind::Sample, 10_000_000));
                }
                profiler.end_tick(cheap_tick());
                if tick >= 130 {
                    let heat = profiler.store().get(probe).expect("unite").dynamics.heat;
                    assert_eq!(
                        heat, attendu,
                        "un prelevement tous les {periode} ticks, tick {tick}"
                    );
                }
            }
        }
    }

    /// ADR-075 : sur moins de `MIN_WINDOW_TICKS_FOR_HEAT` ticks, un seul prelevement ne
    /// suffit pas a classer une unite chaude : 10 ms sur 4 ticks feraient 2,5 ms par tick.
    #[test]
    fn a_single_early_sample_does_not_make_a_unit_hot() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        for tick in 1..=10_u32 {
            if tick == 5 {
                profiler.ingest(&record(probe, RecordKind::Sample, 10_000_000));
            }
            profiler.end_tick(cheap_tick());
        }
        let heat = profiler.store().get(probe).expect("unite").dynamics.heat;
        assert_eq!(heat, Heat::Cold);
    }

    /// ADR-075 : la chaleur gagnee sur une fenetre complete tient dans la fenetre suivante,
    /// meme si l'unite n'y est pas encore prelevee.
    #[test]
    fn a_hot_window_keeps_its_heat_into_the_next_one() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        let window = crate::store::RANKING_WINDOW_TICKS;
        for tick in 1..=window {
            if tick % 12 == 0 {
                profiler.ingest(&record(probe, RecordKind::Sample, 10_000_000));
            }
            profiler.end_tick(cheap_tick());
        }
        // Une unite muette redevient froide a la fin de la fenetre qu'elle a laissee vide ;
        // la suivante commence sans prelevement : la derniere fenetre complete tient.
        for _ in 0..40 {
            profiler.end_tick(cheap_tick());
        }
        let heat = profiler.store().get(probe).expect("unite").dynamics.heat;
        assert_eq!(heat, Heat::Hot);
    }

    /// ADR-085 : une rafale d'un tick (montage d'un chantier, essai du 2026-12-03) ne
    /// suffit pas a reduire la profondeur.
    #[test]
    fn a_single_costly_tick_does_not_lower_the_level() {
        let mut profiler = started();
        for _ in 0..60 {
            profiler.end_tick(cheap_tick());
        }
        profiler.end_tick(TickCost {
            profiling_ns: 5_000_000,
            tick_ns: 10_000_000,
            period_ns: 50_000_000,
        });
        for _ in 0..100 {
            profiler.end_tick(cheap_tick());
        }
        assert_eq!(profiler.level(), ProfilerLevel::Light);
    }

    /// ADR-084 : la table dit a Java si les sondes eteintes laissent echantillonner.
    #[test]
    fn a_throttled_profiler_tells_java_to_keep_sampling() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        make_critical(&mut profiler, probe);
        let dear = TickCost {
            profiling_ns: 5_000_000,
            tick_ns: 10_000_000,
            period_ns: 50_000_000,
        };
        while profiler.level() != ProfilerLevel::Throttled {
            profiler.end_tick(dear);
        }
        assert_eq!(profiler.take_levels(), Some(vec![SAMPLE_ONLY_CODE]));
        while profiler.level() != ProfilerLevel::Off {
            profiler.end_tick(dear);
        }
        assert_eq!(profiler.take_levels(), Some(vec![ProbeLevel::Off.code()]));
    }

    /// T-144 : sans aucune sonde, l'echantillonnage suffit a classer une unite.
    #[test]
    fn sampling_alone_is_enough_to_rank_a_workload() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        // Toutes sondes eteintes : c'est l'etat THROTTLED.
        for _ in 0..40 {
            // 2 ms attribuees par tick par l'echantillonnage.
            profiler.ingest(&record(probe, RecordKind::Sample, 2_000_000));
            profiler.end_tick(cheap_tick());
        }

        let entry = profiler.store().get(probe).expect("unite");
        assert_eq!(entry.sampled_hits, 40);
        assert!(
            entry.cost_ns_per_tick() > 1_000_000,
            "obtenu {} ns",
            entry.cost_ns_per_tick()
        );
        assert_eq!(entry.dynamics.heat, Heat::Critical);
        assert!(profiler.status().samples_ingested == 40);
    }

    /// T-144 : un tick sans le moindre enregistrement reste coherent.
    #[test]
    fn a_tick_without_any_record_is_handled() {
        let mut profiler = started();
        for _ in 0..50 {
            profiler.end_tick(cheap_tick());
        }
        let status = profiler.status();
        assert_eq!(status.records_ingested, 0);
        assert_eq!(status.workloads_tracked, 0);
        assert_eq!(profiler.ticks(), 50);
    }

    #[test]
    fn the_level_table_is_only_handed_over_when_it_changed() {
        let mut profiler = started();
        profiler.register(WorkId(1)).expect("sonde");
        profiler.end_tick(cheap_tick());

        assert!(profiler.take_levels().is_some(), "la table a change");
        assert!(
            profiler.take_levels().is_none(),
            "retransmettre une table identique traverserait la frontiere pour rien"
        );
    }

    /// Une sonde ne s'arme jamais au-dela de ce que l'etat du profiler autorise.
    #[test]
    fn a_probe_registered_while_the_profiler_is_off_stays_off() {
        let mut profiler = Profiler::default();
        let probe = profiler.register(WorkId(1)).expect("sonde");

        assert_eq!(profiler.level(), ProfilerLevel::Off);
        assert_eq!(
            profiler.store().get(probe).expect("unite").level,
            ProbeLevel::Off,
            "armer une sonde alors que le profilage est arrete n'aurait aucun sens"
        );
        assert_eq!(profiler.take_levels().expect("table"), vec![0]);
    }

    #[test]
    fn a_probe_registered_while_started_counts_immediately() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        assert_eq!(
            profiler.store().get(probe).expect("unite").level,
            ProbeLevel::Counter,
            "attendre la fin du tick perdrait les mesures du tick en cours"
        );
    }

    #[test]
    fn the_level_table_carries_one_entry_per_allocated_probe() {
        let mut profiler = started();
        profiler.register(WorkId(1)).expect("sonde");
        profiler.register(WorkId(2)).expect("sonde");
        profiler.end_tick(cheap_tick());

        let levels = profiler.take_levels().expect("table");
        assert_eq!(levels.len(), 2);
        assert!(levels.iter().all(|&l| ProbeLevel::from_code(l).is_some()));
    }

    /// R-202 : une collision exclut l'unite de toute mesure.
    #[test]
    fn a_collision_excludes_the_workload() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        profiler.report_collision(WorkId(1));

        profiler.ingest(&record(probe, RecordKind::Exit, 1_000));
        assert_eq!(profiler.status().records_unknown, 1);
        assert_eq!(profiler.status().collisions, 1);
    }

    #[test]
    fn a_forge_event_record_is_ignored_rather_than_interpreted() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        profiler.ingest(&record(probe, RecordKind::Event, 999));
        profiler.end_tick(cheap_tick());

        let entry = profiler.store().get(probe).expect("unite");
        assert_eq!(entry.dynamics.total_calls, 0);
        assert_eq!(entry.dynamics.cpu_ns.count(), 0);
    }

    #[test]
    fn allocations_are_aggregated_per_tick() {
        let mut profiler = started();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        profiler.ingest(&record(probe, RecordKind::Alloc, 4_096));
        profiler.ingest(&record(probe, RecordKind::Alloc, 4_096));
        profiler.end_tick(cheap_tick());

        let entry = profiler.store().get(probe).expect("unite");
        assert!((entry.dynamics.alloc_bytes.value() - 8_192.0).abs() < f64::EPSILON);
        assert_eq!(entry.alloc_bytes_this_tick, 0, "remis a zero a la cloture");
    }

    /// R-321 : le plafond est tenu, quoi qu'il arrive.
    #[test]
    fn the_workload_count_never_exceeds_the_configured_ceiling() {
        let mut profiler = Profiler::new(ProfilerConfig {
            max_workloads: 8,
            ..ProfilerConfig::default()
        });
        profiler.start();

        for n in 1..=100_u64 {
            profiler.register(WorkId(n));
            profiler.end_tick(cheap_tick());
        }

        assert!(profiler.store().live_count() <= 8);
        assert!(profiler.status().evictions > 0);
    }

    // ----------------------------------------------------------------------
    // T-140 : auto-mesure par mise en pause (PARTIE 12.4)
    // ----------------------------------------------------------------------

    /// Un tick de duree choisie, dont le cout de profilage tient le budget sans le
    /// laisser confortable — ce qui evite qu'une remontee de profondeur vienne se
    /// meler aux assertions.
    fn tick_of(tick_ns: u64) -> TickCost {
        TickCost {
            profiling_ns: 100_000,
            tick_ns,
            period_ns: 50_000_000,
        }
    }

    /// Profiler demarre, cycle de mesure raccourci pour tenir dans un test.
    ///
    /// La periode normative est de six mille ticks : la reproduire ici ferait tourner
    /// le test cinq minutes de jeu simule sans rien prouver de plus. Elle reste assez
    /// longue pour que les vingt ticks de la fenetre active soient tous mesures.
    fn with_short_baseline() -> Profiler {
        let mut profiler = started();
        profiler.baseline = BaselineSampler::with_cadence(200, 20, 1);
        profiler
    }

    /// Fait tourner le profiler jusqu'a l'entree en pause.
    fn run_until_paused(profiler: &mut Profiler, tick_ns: u64) {
        for _ in 0..10_000 {
            if profiler.end_tick(tick_of(tick_ns)).baseline_paused {
                return;
            }
        }
        panic!("la pause n'est jamais arrivee");
    }

    /// Comme [`run_until_paused`], en alimentant une sonde a chaque tick.
    ///
    /// Rend la profondeur de cette sonde telle qu'elle etait au dernier tick actif :
    /// c'est a elle que la profondeur d'apres la pause doit etre comparee.
    fn run_until_paused_feeding(profiler: &mut Profiler, probe: u32, tick_ns: u64) -> ProbeLevel {
        for _ in 0..10_000 {
            profiler.ingest(&record(probe, RecordKind::Exit, 5_000_000));
            let level = profiler.store().get(probe).expect("unite").level;
            if profiler.end_tick(tick_of(tick_ns)).baseline_paused {
                return level;
            }
        }
        panic!("la pause n'est jamais arrivee");
    }

    /// Fait tourner le profiler jusqu'a la fin de la pause et rend la mesure.
    fn run_until_measured(profiler: &mut Profiler, tick_ns: u64) -> Option<BaselineMeasurement> {
        for _ in 0..10_000 {
            let report = profiler.end_tick(tick_of(tick_ns));
            if !report.baseline_paused {
                return report.baseline;
            }
        }
        panic!("la pause ne s'acheve jamais");
    }

    #[test]
    fn t140_pendant_la_pause_toutes_les_sondes_sont_eteintes() {
        let mut profiler = with_short_baseline();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        let before = run_until_paused_feeding(&mut profiler, probe, 12_000_000);

        assert_ne!(before, ProbeLevel::Off, "la sonde etait bien armee");
        assert!(profiler.baseline_paused());
        assert_eq!(
            profiler.store().get(probe).expect("unite").level,
            ProbeLevel::Off,
            "une pause de mesure eteint toutes les sondes"
        );
        assert!(
            profiler.take_levels().is_some(),
            "Java doit recevoir la table eteinte, sans quoi la pause ne mesure rien"
        );
    }

    #[test]
    fn t140_apres_la_pause_les_sondes_reprennent_leur_profondeur() {
        let mut profiler = with_short_baseline();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        let before = run_until_paused_feeding(&mut profiler, probe, 12_000_000);
        // Une ligne de base sous le budget : la profondeur ne doit changer que du fait
        // de la pause, jamais d'une reduction decidee par la mesure.
        run_until_measured(&mut profiler, 11_990_000);

        assert!(!profiler.baseline_paused());
        assert_eq!(
            profiler.store().get(probe).expect("unite").level,
            before,
            "la profondeur se deduit de la chaleur : elle revient d'elle-meme"
        );
    }

    #[test]
    fn t140_les_enregistrements_arrives_pendant_la_pause_sont_ecartes() {
        let mut profiler = with_short_baseline();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        run_until_paused(&mut profiler, 12_000_000);

        let ingested_before = profiler.status().records_ingested;
        profiler.ingest(&record(probe, RecordKind::Exit, 9_000_000));

        let status = profiler.status();
        assert_eq!(
            status.records_ingested, ingested_before,
            "rien ne s'agrege pendant une pause de mesure"
        );
        assert_eq!(status.records_dropped_paused, 1);
    }

    /// La pause doit etre invisible pour l'etat du profiler, pas seulement pour le
    /// joueur : vingt ticks de silence artificiel refroidiraient des unites de travail
    /// qui n'ont rien cesse de faire.
    #[test]
    fn t140_la_pause_ne_refroidit_pas_les_unites_de_travail() {
        let mut profiler = with_short_baseline();
        let probe = profiler.register(WorkId(1)).expect("sonde");
        run_until_paused_feeding(&mut profiler, probe, 12_000_000);

        let entry = profiler.store().get(probe).expect("unite");
        let heat_before = entry.dynamics.heat;
        let calls_before = entry.dynamics.calls_per_tick.value();
        let seen_before = entry.dynamics.last_seen_tick;

        run_until_measured(&mut profiler, 11_990_000);

        let entry = profiler.store().get(probe).expect("unite");
        assert_eq!(entry.dynamics.heat, heat_before);
        assert_eq!(entry.dynamics.last_seen_tick, seen_before);
        assert!(
            (entry.dynamics.calls_per_tick.value() - calls_before).abs() < f64::EPSILON,
            "les moyennes glissantes n'avancent pas pendant la pause"
        );
    }

    #[test]
    fn t140_une_ligne_de_base_au_dessus_du_budget_fait_descendre_la_profondeur() {
        let mut profiler = with_short_baseline();
        run_until_paused(&mut profiler, 12_000_000);
        let level_before = profiler.level();

        // Dix millisecondes sans profilage contre douze avec : vingt pour cent, bien
        // au-dela des 1,5 % de budget de MSPT.
        let measurement = run_until_measured(&mut profiler, 10_000_000).expect("mesure aboutie");
        assert_eq!(measurement.overhead_ns, 2_000_000);

        assert_eq!(
            profiler.level(),
            level_before.reduce(),
            "une mesure au-dessus du budget fait descendre d'un cran"
        );
        assert_eq!(profiler.overhead().baseline_over_budget(), 1);
    }

    #[test]
    fn t140_une_ligne_de_base_dans_le_budget_ne_change_rien() {
        let mut profiler = with_short_baseline();
        run_until_paused(&mut profiler, 10_050_000);
        let level_before = profiler.level();

        // Cinquante microsecondes sur dix millisecondes : 0,5 %, sous le budget.
        let measurement = run_until_measured(&mut profiler, 10_000_000).expect("mesure aboutie");
        assert_eq!(measurement.overhead_ns, 50_000);

        assert_eq!(profiler.level(), level_before);
        assert_eq!(profiler.overhead().baseline_over_budget(), 0);
    }

    /// Les compteurs ne voient pas les appels injectes dans le bytecode. Monter en
    /// profondeur sur leur seule foi, c'est monter sur une preuve qu'on sait
    /// incomplete — en production, le profiler atteignait `DEEP` en vingt-cinq secondes
    /// alors que son cout reel etait de 32 %.
    #[test]
    fn t140_la_profondeur_ne_remonte_pas_avant_la_premiere_ligne_de_base() {
        let mut profiler = started();
        assert_eq!(profiler.level(), ProfilerLevel::Light);

        // Mille ticks bon marche : dix fois de quoi declencher une remontee.
        for _ in 0..(COMFORTABLE_TICKS_BEFORE_RAISE * 10) {
            profiler.end_tick(cheap_tick());
        }

        assert_eq!(
            profiler.level(),
            ProfilerLevel::Light,
            "les compteurs seuls n'autorisent pas a monter"
        );
        assert_eq!(profiler.status().baseline_measurements, 0);
    }

    #[test]
    fn t140_la_profondeur_remonte_une_fois_la_ligne_de_base_mesuree() {
        let mut profiler = with_short_baseline();
        run_until_paused(&mut profiler, 10_000_000);
        run_until_measured(&mut profiler, 9_990_000);
        assert_eq!(profiler.level(), ProfilerLevel::Light);

        for _ in 0..(COMFORTABLE_TICKS_BEFORE_RAISE + 5) {
            profiler.end_tick(cheap_tick());
        }

        assert_eq!(
            profiler.level(),
            ProfilerLevel::Normal,
            "une mesure sous le budget autorise a monter"
        );
    }

    /// Le defaut que la seconde campagne a rendu visible : une ligne de base au-dessus
    /// du budget faisait descendre la profondeur, puis les compteurs la faisaient
    /// remonter d'un cran toutes les cinq secondes. En quinze secondes, la mesure etait
    /// defaite. La permission de monter doit venir de la DERNIERE mesure.
    #[test]
    fn t140_une_ligne_de_base_au_dessus_du_budget_interdit_de_remonter() {
        let mut profiler = with_short_baseline();
        run_until_paused(&mut profiler, 12_000_000);
        run_until_measured(&mut profiler, 10_000_000).expect("mesure aboutie");
        let after_reduction = profiler.level();

        // De quoi declencher une remontee, sans atteindre la pause suivante : c'est
        // bien le refus qu'on mesure, pas l'effet d'une seconde mesure.
        for _ in 0..(COMFORTABLE_TICKS_BEFORE_RAISE + 50) {
            profiler.end_tick(tick_of(10_000_000));
        }

        assert!(
            !profiler.baseline_paused(),
            "la pause suivante n'a pas commence"
        );
        assert_eq!(
            profiler.level(),
            after_reduction,
            "les compteurs ne defont pas ce qu'une mesure vient de decider"
        );
        assert!(!profiler.overhead().baseline_allows_raise());
    }

    /// R-770 : tant qu'aucune pause n'a abouti, le statut ne pretend pas connaitre le
    /// cout. Zero mesure signifie « pas encore mesure », jamais « ne coute rien ».
    #[test]
    fn t140_le_statut_distingue_pas_encore_mesure_de_cout_nul() {
        let mut profiler = started();
        for _ in 0..50 {
            profiler.end_tick(tick_of(10_000_000));
        }
        let status = profiler.status();
        assert_eq!(status.baseline_measurements, 0);
        assert_eq!(status.baseline_overhead_ns, 0);
        assert!(
            status.baseline_ticks_until_pause > 0,
            "la prochaine mesure est annoncee, ce qui distingue l'attente de l'absence"
        );

        let mut measured = with_short_baseline();
        run_until_paused(&mut measured, 12_000_000);
        run_until_measured(&mut measured, 10_000_000);
        let status = measured.status();
        assert_eq!(status.baseline_measurements, 1);
        assert_eq!(status.baseline_overhead_ns, 2_000_000);
        assert_eq!(status.baseline_overhead_pct_x100, 2_000);
        assert!(status.baseline_tick > 0);
    }
    // ---- ADR-076 : la cloture du tick ne relit que les unites actives ----

    #[test]
    fn the_tick_report_says_how_much_the_close_reviewed() {
        let mut profiler = started();
        let probes = register_many(&mut profiler, 500);
        let first = profiler.end_tick(cheap_tick());
        assert_eq!(first.units_consolidated, 500);
        assert!(first.all_units_reviewed, "premier plafond");
        assert!(first.consolidate_ns > 0, "500 unites consolidees");
        assert!(first.adapt_ns > 0, "500 niveaux revus");
        profiler.ingest(&record(probes[0], RecordKind::Enter, 3));
        let second = profiler.end_tick(cheap_tick());
        assert!(second.units_consolidated >= 1 && second.units_consolidated < 50);
        assert!(!second.all_units_reviewed);
    }

    fn register_many(profiler: &mut Profiler, count: u64) -> Vec<u32> {
        (1..=count)
            .map(|n| profiler.register(WorkId(n)).expect("sonde"))
            .collect()
    }

    #[test]
    fn silent_cold_units_leave_the_per_tick_list() {
        let mut profiler = started();
        let probes = register_many(&mut profiler, 500);
        assert_eq!(
            profiler.active.len(),
            500,
            "une unite neuve est relue une fois"
        );

        profiler.end_tick(cheap_tick());

        assert!(
            profiler.active.is_empty(),
            "500 unites muettes et froides ne doivent plus etre relues ({} restent)",
            profiler.active.len()
        );
        assert!(probes
            .iter()
            .all(|&p| !profiler.store.get(p).expect("unite").in_active));
    }

    #[test]
    fn a_measure_brings_a_settled_unit_back_and_it_is_consolidated() {
        let mut profiler = started();
        let probes = register_many(&mut profiler, 10);
        profiler.end_tick(cheap_tick());
        assert!(profiler.active.is_empty());

        profiler.ingest(&record(probes[3], RecordKind::Enter, 40));
        profiler.end_tick(cheap_tick());

        let entry = profiler.store.get(probes[3]).expect("unite");
        assert!(
            entry.dynamics.calls_per_tick.value() > 0.0,
            "les 40 appels du tick ont ete integres"
        );
        assert_eq!(entry.dynamics.total_calls, 40);
        assert!(
            entry.in_active,
            "elle reste lue tant que sa moyenne n'est pas retombee"
        );
    }

    #[test]
    fn a_unit_leaves_the_list_only_once_its_averages_have_decayed() {
        let mut profiler = started();
        let probe = register_many(&mut profiler, 1)[0];
        profiler.ingest(&record(probe, RecordKind::Enter, 40));
        profiler.end_tick(cheap_tick());

        let mut ticks_to_settle = 0;
        while profiler.store.get(probe).expect("unite").in_active {
            profiler.end_tick(cheap_tick());
            ticks_to_settle += 1;
            assert!(ticks_to_settle < 1_000, "la moyenne doit retomber");
        }

        let entry = profiler.store.get(probe).expect("unite");
        assert!(
            ticks_to_settle > 10,
            "40 appels ne s'oublient pas en un tick"
        );
        assert!(entry.dynamics.calls_per_tick.value() < SETTLED_EWMA_EPSILON);
        assert_eq!(entry.dynamics.heat, Heat::Cold);
    }

    #[test]
    fn an_entry_changed_outside_ingest_is_found_by_the_safety_net() {
        let mut profiler = started();
        let probe = register_many(&mut profiler, 200)[0];
        profiler.end_tick(cheap_tick());
        assert!(profiler.active.is_empty());

        // Modifiee par un chemin que `ingest` ne voit pas.
        profiler
            .store_mut()
            .get_mut(probe)
            .expect("unite")
            .calls_this_tick = 7;
        for _ in 0..SCAN_SPAN_TICKS {
            profiler.end_tick(cheap_tick());
        }

        let entry = profiler.store.get(probe).expect("unite");
        assert_eq!(
            entry.dynamics.total_calls, 7,
            "le filet doit la decouvrir en {SCAN_SPAN_TICKS} ticks au plus"
        );
        assert_eq!(entry.calls_this_tick, 0);
    }

    #[test]
    fn a_new_probe_cap_reaches_settled_units() {
        let mut profiler = started();
        let probes = register_many(&mut profiler, 50);
        profiler.end_tick(cheap_tick());
        assert!(profiler.active.is_empty());
        assert!(probes
            .iter()
            .all(|&p| profiler.store.get(p).expect("unite").level != ProbeLevel::Off));

        profiler.stop();
        profiler.end_tick(cheap_tick());

        assert!(
            probes
                .iter()
                .all(|&p| profiler.store.get(p).expect("unite").level == ProbeLevel::Off),
            "arreter le profilage eteint toutes les sondes, y compris celles de unites muettes"
        );
    }

    #[test]
    fn a_warm_unit_stays_in_the_list_so_that_it_can_cool_down() {
        let mut profiler = started();
        let probe = register_many(&mut profiler, 1)[0];
        make_critical(&mut profiler, probe);
        // Seule la fenetre de classement garde l'unite chaude : toutes les moyennes
        // mobiles sont nulles, ce qui isole la condition de chaleur.
        profiler
            .store_mut()
            .get_mut(probe)
            .expect("unite")
            .sampled_ns_per_tick = rfx_model::Ewma::default();
        for _ in 0..3 {
            profiler.end_tick(cheap_tick());
        }
        let entry = profiler.store.get(probe).expect("unite");
        assert_eq!(entry.dynamics.heat, Heat::Critical);
        assert!(entry.in_active, "une unite chaude est relue a chaque tick");

        // Son cout retombe : un seul tick doit suffire a la refroidir.
        {
            let entry = profiler.store_mut().get_mut(probe).expect("unite");
            entry.last_window_ns_per_tick = Some(0);
            entry.sampled_ns_per_tick = rfx_model::Ewma::default();
        }
        profiler.end_tick(cheap_tick());

        assert_eq!(
            profiler.store.get(probe).expect("unite").dynamics.heat,
            Heat::Cold,
            "la chaleur doit etre reevaluee au tick suivant, pas dans soixante-quatre"
        );
    }

    #[test]
    fn a_capped_probe_comes_back_when_its_cap_expires() {
        let mut profiler = started();
        let probe = register_many(&mut profiler, 1)[0];
        profiler.end_tick(cheap_tick());
        let now = profiler.tick;
        {
            let entry = profiler.store_mut().get_mut(probe).expect("unite");
            entry.call_capped_until_tick = now + 5;
            entry.level = ProbeLevel::Off;
            entry.in_active = true;
        }
        profiler.active.push(probe);

        for _ in 0..10 {
            profiler.end_tick(cheap_tick());
        }

        assert_ne!(
            profiler.store.get(probe).expect("unite").level,
            ProbeLevel::Off,
            "la sonde eteinte par le plafond d'appels doit se rallumer a son terme"
        );
    }

    // ---- ADR-078 : la chaleur suit la fenetre de classement qui vient de se clore ----

    #[test]
    fn a_unit_sampled_early_in_a_window_is_reclassified_when_the_window_closes() {
        let mut profiler = started();
        let probe = register_many(&mut profiler, 1)[0];
        // Cinq prelevements de 100 ms au debut de la premiere fenetre : cout moyen de la
        // fenetre 500 ms / 1 200 ticks, soit environ 417 us par tick, donc `HOT`. Pendant
        // ces cinq ticks, la fenetre en cours est trop courte pour que son cout compte.
        for _ in 0..5 {
            profiler.ingest(&record(probe, RecordKind::Sample, 100_000_000));
            profiler.end_tick(cheap_tick());
        }
        assert_eq!(
            profiler.store.get(probe).expect("unite").dynamics.heat,
            Heat::Cold,
            "au cinquieme tick, la fenetre est trop courte pour juger"
        );

        for _ in 5..store::RANKING_WINDOW_TICKS {
            profiler.end_tick(cheap_tick());
        }

        let entry = profiler.store.get(probe).expect("unite");
        assert_eq!(entry.last_window_ns_per_tick, Some(416_666));
        assert_eq!(
            entry.dynamics.heat,
            Heat::Hot,
            "le classement dit 417 us par tick : l'etiquette ne peut pas rester COLD"
        );
        assert!(entry.in_active, "une unite chaude est relue a chaque tick");
        assert!(
            profiler.active.contains(&probe),
            "elle doit figurer dans la liste, pas seulement porter le drapeau"
        );
    }
}
