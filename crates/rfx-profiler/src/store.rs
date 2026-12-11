//! Table des unites de travail observees.
//!
//! Composant : C-05. Cahier des charges : PARTIE 5.5. Exigences : R-321 (eviction
//! LRU des `COLD` au-dela du plafond, jamais de croissance non bornee).
//! Test : T-143. Maturite : `STABLE`.
//!
//! La version persistante et indexee de cette table est C-09, au jalon M2. Ici, tout
//! tient en memoire : c'est ce dont C-05 a besoin pour agreger, rien de plus.
//!
//! # Ce qu'une eviction peut et ne peut pas faire
//!
//! Un identifiant de sonde est grave dans le bytecode des methodes instrumentees : il
//! ne peut jamais etre reattribue tant que la classe est chargee. Evincer une unite de
//! travail signifie donc **eteindre sa sonde et oublier ses mesures**, pas liberer son
//! identifiant. C'est suffisant : une sonde eteinte ne coute qu'un appel statique et
//! une lecture de tableau (ADR-016).

use std::cmp::Reverse;
use std::collections::HashMap;

use rfx_model::{CostSource, Ewma, Heat, TopEntry, TopWorkloads, WorkId, WorkloadDynamics};

use crate::level::ProbeLevel;

/// Choix des unites les plus couteuses, mene par tranches pour ne pas tenir le verrou
/// que le tick attend le temps de parcourir toute la table.
#[derive(Debug)]
pub struct HotScan {
    n: usize,
    next: usize,
    best: Vec<Ranked>,
}

impl HotScan {
    /// Choix des `n` premieres.
    #[must_use]
    pub fn new(n: usize) -> Self {
        Self {
            n,
            next: 0,
            best: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Ranked {
    key: (Reverse<u64>, WorkId),
    index: usize,
}

/// Classement de `/rfx top`, mene par tranches : la table est parcourue puis les unites
/// retenues sont relevees, sans tenir le verrou que le tick attend le temps de tout faire.
/// Le tri et la mise en forme ([`Self::finish`]) se font hors du verrou.
#[derive(Debug)]
pub struct TopScan {
    n: usize,
    next: usize,
    tracked: u64,
    measured: u64,
    best: Vec<TopRanked>,
    rows: Vec<TopRow>,
}

impl TopScan {
    /// Classement des `n` premieres.
    #[must_use]
    pub fn new(n: usize) -> Self {
        Self {
            n,
            next: 0,
            tracked: 0,
            measured: 0,
            best: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Trie les unites relevees et les met en forme. Aucun acces a la table.
    #[must_use]
    pub fn finish(mut self) -> TopWorkloads {
        // Sur les valeurs du releve : l'ordre rendu s'accorde avec les couts affiches.
        self.rows.sort_unstable_by_key(TopRow::rank);
        // Des unites apparues entre deux releves ont pu s'ajouter a celles deja relevees.
        self.rows.truncate(self.n);
        TopWorkloads {
            schema: TopWorkloads::SCHEMA,
            // Renseignee par le profiler, seul a connaitre la duree du tick.
            tick_ns: 0,
            tracked: self.tracked,
            measured: self.measured,
            entries: self.rows.into_iter().map(TopRow::entry).collect(),
        }
    }
}

/// Rang d'une unite : fenetre longue d'abord, pas la moyenne mobile (ADR-037).
type Rank = (Reverse<u64>, Reverse<u64>, WorkId);

/// Une unite retenue au parcours.
#[derive(Debug, Clone, Copy)]
struct TopRanked {
    key: Rank,
    index: usize,
}

/// Ce que le classement releve d'une unite sous le verrou : des valeurs, aucune chaine.
#[derive(Debug, Clone, Copy)]
struct TopRow {
    index: usize,
    work_id: WorkId,
    cost_ns_per_tick: u64,
    source: CostSource,
    calls_per_tick_x100: u64,
    cpu_ns_p50: u64,
    cpu_ns_p95: u64,
    timed_calls: u64,
    sampled_hits: u64,
    alloc_bytes_per_tick: u64,
    heat: Heat,
    level: ProbeLevel,
    observation_quality_pct: u32,
    window_ns_per_tick: u64,
}

impl TopRow {
    fn rank(&self) -> Rank {
        (
            Reverse(self.window_ns_per_tick),
            Reverse(self.cost_ns_per_tick),
            self.work_id,
        )
    }

    fn read(index: usize, e: &WorkloadEntry, window: u64) -> Self {
        Self {
            index,
            work_id: e.work_id,
            cost_ns_per_tick: e.cost_ns_per_tick(),
            source: e.cost_source(),
            calls_per_tick_x100: (e.dynamics.calls_per_tick.value() * 100.0).max(0.0) as u64,
            cpu_ns_p50: e.dynamics.cpu_ns.p50(),
            cpu_ns_p95: e.dynamics.cpu_ns.p95(),
            timed_calls: e.dynamics.cpu_ns.count(),
            sampled_hits: e.sampled_hits,
            alloc_bytes_per_tick: e.dynamics.alloc_bytes.value().max(0.0) as u64,
            heat: e.dynamics.heat,
            level: e.level,
            observation_quality_pct: (e.dynamics.observation_quality * 100.0).clamp(0.0, 100.0)
                as u32,
            window_ns_per_tick: e.ranking_cost_ns_per_tick(window),
        }
    }

    fn entry(self) -> TopEntry {
        TopEntry {
            probe_id: u32::try_from(self.index).unwrap_or(u32::MAX),
            work_id_hex: format!("{:016x}", self.work_id.0),
            cost_ns_per_tick: self.cost_ns_per_tick,
            source: self.source,
            calls_per_tick_x100: self.calls_per_tick_x100,
            cpu_ns_p50: self.cpu_ns_p50,
            cpu_ns_p95: self.cpu_ns_p95,
            timed_calls: self.timed_calls,
            sampled_hits: self.sampled_hits,
            alloc_bytes_per_tick: self.alloc_bytes_per_tick,
            heat: self.heat.label().to_owned(),
            level: self.level.label().to_owned(),
            observation_quality_pct: self.observation_quality_pct,
            window_ns_per_tick: self.window_ns_per_tick,
        }
    }
}

/// Une unite de travail suivie.
#[derive(Debug, Clone)]
pub struct WorkloadEntry {
    /// Identifiant stable (DM-01).
    pub work_id: WorkId,
    /// Mesures dynamiques (DM-04).
    pub dynamics: WorkloadDynamics,
    /// Niveau de sonde courant.
    pub level: ProbeLevel,
    /// Appels observes pendant le tick courant, remis a zero a chaque cloture.
    pub calls_this_tick: u64,
    /// Temps attribue par echantillonnage pendant le tick courant, en nanosecondes.
    pub sampled_ns_this_tick: u64,
    /// Temps attribue par echantillonnage, par tick, en nanosecondes.
    ///
    /// C'est la seule mesure disponible quand aucune sonde n'est posee (R-322).
    pub sampled_ns_per_tick: Ewma,
    /// Echantillons de pile ayant designe cette unite depuis le demarrage.
    pub sampled_hits: u64,
    /// Temps attribue par echantillonnage dans la fenetre de classement en cours, en
    /// nanosecondes (ADR-037).
    pub window_sampled_ns: u64,
    /// Temps moyen par tick attribue par echantillonnage sur la derniere fenetre de
    /// classement complete, ou `None` tant qu'aucune ne l'est (ADR-037).
    pub last_window_ns_per_tick: Option<u64>,
    /// Tick jusqu'auquel la sonde reste eteinte pour avoir depasse le plafond d'appels
    /// par tick, ou `0` si elle ne l'est pas (ADR-038).
    pub call_capped_until_tick: u64,
    /// Octets alloues observes pendant le tick courant.
    pub alloc_bytes_this_tick: u64,
    /// Somme des durees des sorties chronometrees du tick courant, en nanosecondes
    /// (releve de la chaine de mesure, ADR-069).
    pub timed_ns_this_tick: u64,
    /// Sorties chronometrees du tick courant.
    pub timed_exits_this_tick: u64,
    /// `true` tant que l'entree porte des mesures.
    pub live: bool,
    /// `true` tant que l'entree figure dans la liste des unites a consolider a chaque
    /// tick (ADR-076). Une unite muette, froide et dont les moyennes sont retombees a
    /// zero en sort, et n'est plus lue par la cloture du tick.
    pub in_active: bool,
    /// Dernier tick ou cette entree a ete consolidee : evite de la compter deux fois si
    /// une eviction suivie d'une reprise l'a inscrite en double.
    pub consolidated_tick: u64,
}

impl WorkloadEntry {
    /// Cree une entree vide pour une unite de travail.
    #[must_use]
    fn new(work_id: WorkId) -> Self {
        Self {
            work_id,
            dynamics: WorkloadDynamics::default(),
            // Eteinte a la creation : c'est le profiler qui arme la sonde, sous son
            // propre plafond. Une entree qui s'armerait elle-meme allumerait une sonde
            // alors que le profilage est peut-etre arrete.
            level: ProbeLevel::Off,
            calls_this_tick: 0,
            sampled_ns_this_tick: 0,
            sampled_ns_per_tick: Ewma::default(),
            sampled_hits: 0,
            window_sampled_ns: 0,
            last_window_ns_per_tick: None,
            call_capped_until_tick: 0,
            alloc_bytes_this_tick: 0,
            timed_ns_this_tick: 0,
            timed_exits_this_tick: 0,
            live: true,
            in_active: false,
            consolidated_tick: 0,
        }
    }

    /// Cout par tick qui sert a **classer** (`/rfx top`, T-140), en nanosecondes.
    ///
    /// Comme [`Self::cost_ns_per_tick`], la mesure par sonde prime. A defaut, c'est la
    /// moyenne de l'echantillonnage sur une fenetre longue, et non la moyenne mobile a
    /// cinq ticks : celle-ci, sur une unite prelevee de loin en loin, vaut zero ou un
    /// pic, et un classement lu a un instant en devient un tirage (ADR-037).
    ///
    /// `window_ticks` est le nombre de ticks ecoules dans la fenetre en cours : il ne
    /// sert qu'avant la premiere fenetre complete.
    #[must_use]
    pub fn ranking_cost_ns_per_tick(&self, window_ticks: u64) -> u64 {
        let probed = self.dynamics.ns_per_tick();
        if probed > 0 {
            return probed;
        }
        match self.last_window_ns_per_tick {
            Some(complete) => complete,
            None if window_ticks > 0 => self.window_sampled_ns / window_ticks,
            None => 0,
        }
    }

    /// Cout par tick qui sert a **classer la chaleur** d'une unite, en nanosecondes
    /// (ADR-075).
    ///
    /// La mesure par sonde prime. A defaut, c'est l'echantillonnage lu sur la fenetre de
    /// classement, comme [`Self::ranking_cost_ns_per_tick`] : la moyenne mobile a cinq
    /// ticks d'une unite prelevee de loin en loin vaut zero ou un pic, et classer la
    /// chaleur dessus laisse `COLD`, donc jamais chronometree, une unite qui coute en
    /// moyenne plusieurs centaines de microsecondes par tick.
    ///
    /// Le plus eleve de deux avis : la derniere fenetre complete, qui tient la chaleur
    /// d'une unite regulierement prelevee, et la fenetre en cours, qui suit une unite
    /// devenue chaude depuis. Celle-ci n'est lue qu'au bout de
    /// [`MIN_WINDOW_TICKS_FOR_HEAT`] ticks : sur moins, deux prelevements suffisent a
    /// faire croire a un cout enorme.
    #[must_use]
    pub fn heat_cost_ns_per_tick(&self, window_ticks: u64) -> u64 {
        let probed = self.dynamics.ns_per_tick();
        if probed > 0 {
            return probed;
        }
        let current = if window_ticks >= MIN_WINDOW_TICKS_FOR_HEAT {
            self.window_sampled_ns / window_ticks
        } else {
            0
        };
        current.max(self.last_window_ns_per_tick.unwrap_or(0))
    }

    /// Cout estime par tick, en nanosecondes.
    ///
    /// La mesure par sonde prime quand elle existe : elle est directe. En son absence,
    /// le temps attribue par echantillonnage prend le relais, ce qui permet au profiler
    /// de classer les unites de travail meme sans aucune sonde posee (R-322).
    #[must_use]
    pub fn cost_ns_per_tick(&self) -> u64 {
        let probed = self.dynamics.ns_per_tick();
        if probed > 0 {
            probed
        } else {
            self.sampled_ns_per_tick.value().max(0.0) as u64
        }
    }

    /// D'ou vient le cout rendu par [`Self::cost_ns_per_tick`].
    ///
    /// Un chiffre sans sa provenance ne se compare pas : celui d'une sonde est mesure
    /// a l'appel, celui d'un echantillonnage est statistique (R-322). Les melanger
    /// sans le dire produirait un classement dont personne ne saurait ce qu'il vaut.
    #[must_use]
    pub fn cost_source(&self) -> CostSource {
        if self.dynamics.ns_per_tick() > 0 {
            CostSource::Probe
        } else if self.sampled_ns_per_tick.value() > 0.0 {
            CostSource::Sampling
        } else {
            CostSource::None
        }
    }

    /// Eteint l'entree et oublie ses mesures, sans liberer son identifiant.
    fn evict(&mut self) {
        self.dynamics = WorkloadDynamics::default();
        self.level = ProbeLevel::Off;
        self.calls_this_tick = 0;
        self.sampled_ns_this_tick = 0;
        self.sampled_ns_per_tick = Ewma::default();
        self.sampled_hits = 0;
        self.window_sampled_ns = 0;
        self.last_window_ns_per_tick = None;
        self.call_capped_until_tick = 0;
        self.alloc_bytes_this_tick = 0;
        self.timed_ns_this_tick = 0;
        self.timed_exits_this_tick = 0;
        self.in_active = false;
        self.consolidated_tick = 0;
        self.live = false;
    }
}

/// Ticks de la fenetre en cours avant que sa moyenne serve a classer la chaleur
/// (ADR-075) : un peu plus d'une seconde, de quoi voir plusieurs prelevements d'une unite
/// echantillonnee a cent hertz sans prendre un pic isole pour un cout.
pub const MIN_WINDOW_TICKS_FOR_HEAT: u64 = 20;

/// Duree d'une fenetre de classement, en ticks consolides (ADR-037).
///
/// Une minute de jeu nominal. A cent prelevements par seconde, c'est environ six mille
/// echantillons par fenetre : les unites qui comptent en recoivent des centaines, assez
/// pour qu'un classement ne soit plus un tirage. Les ticks de pause de mesure ne
/// comptent pas : le profiler ne consolide pas pendant une pause, l'echantillonnage non
/// plus ne preleve rien.
pub const RANKING_WINDOW_TICKS: u64 = 1_200;

/// Table des unites de travail, indexee par identifiant de sonde.
#[derive(Debug)]
pub struct WorkloadStore {
    /// Index dense : la position vaut l'identifiant de sonde.
    entries: Vec<WorkloadEntry>,
    by_work_id: HashMap<WorkId, usize>,
    max_workloads: usize,
    evictions: u64,
    collisions: u64,
    /// Ticks consolides dans la fenetre de classement en cours.
    window_ticks: u64,
}

impl WorkloadStore {
    /// Construit une table bornee a `max_workloads` unites vivantes.
    #[must_use]
    pub fn new(max_workloads: usize) -> Self {
        Self {
            entries: Vec::new(),
            by_work_id: HashMap::new(),
            max_workloads: max_workloads.max(1),
            evictions: 0,
            collisions: 0,
            window_ticks: 0,
        }
    }

    /// Clot un tick de la fenetre de classement ; au bout de
    /// [`RANKING_WINDOW_TICKS`], la fenetre devient la reference du classement et une
    /// nouvelle commence.
    ///
    /// A appeler apres que chaque unite a ajoute son temps echantillonne du tick a
    /// `window_sampled_ns`.
    ///
    /// A la cloture d'une fenetre, la chaleur de chaque unite est reclassee sur la fenetre
    /// qui vient de se clore : une unite qui n'est plus echantillonnee n'est pas relue par
    /// la cloture du tick, et son etiquette resterait celle d'une fenetre partielle, que le
    /// classement contredit (ADR-078). Une unite devenue non froide est inscrite dans
    /// `activate`, que le profiler relit a chaque tick.
    pub fn close_ranking_tick(&mut self, activate: &mut Vec<u32>) {
        self.window_ticks += 1;
        if self.window_ticks < RANKING_WINDOW_TICKS {
            return;
        }
        for (index, entry) in self.entries.iter_mut().enumerate() {
            entry.last_window_ns_per_tick = Some(entry.window_sampled_ns / RANKING_WINDOW_TICKS);
            entry.window_sampled_ns = 0;
            if !entry.live {
                continue;
            }
            // La fenetre vient de se terminer : `window_ticks` vaut zero pour la suivante,
            // seule la fenetre complete compte.
            entry.dynamics.heat = Heat::classify(entry.heat_cost_ns_per_tick(0));
            if entry.dynamics.heat != Heat::Cold && !entry.in_active {
                if let Ok(probe_id) = u32::try_from(index) {
                    entry.in_active = true;
                    activate.push(probe_id);
                }
            }
        }
        self.window_ticks = 0;
    }

    /// Enregistre une unite de travail et rend son identifiant de sonde.
    ///
    /// Un meme `WorkId` rend toujours le meme identifiant : c'est ce qui rend les
    /// mesures comparables d'un lancement a l'autre (R-200).
    ///
    /// # Erreurs
    ///
    /// Renvoie `None` si le plafond est atteint et qu'aucune unite `COLD` ne peut
    /// etre evincee pour faire place.
    pub fn register(&mut self, work_id: WorkId) -> Option<u32> {
        if let Some(&index) = self.by_work_id.get(&work_id) {
            // L'entree existe : si elle avait ete evincee, elle reprend du service.
            let entry = &mut self.entries[index];
            if !entry.live {
                entry.live = true;
            }
            return u32::try_from(index).ok();
        }

        if self.live_count() >= self.max_workloads && self.evict_coldest().is_none() {
            return None;
        }

        let index = self.entries.len();
        self.entries.push(WorkloadEntry::new(work_id));
        self.by_work_id.insert(work_id, index);
        u32::try_from(index).ok()
    }

    /// Signale une collision d'identifiant (R-202, `E-2101`).
    ///
    /// Deux descripteurs differents ayant produit le meme `WorkId`, les deux unites
    /// sont eteintes : mesurer l'une pour l'autre serait pire que ne rien mesurer.
    pub fn report_collision(&mut self, work_id: WorkId) {
        self.collisions = self.collisions.saturating_add(1);
        if let Some(&index) = self.by_work_id.get(&work_id) {
            self.entries[index].evict();
        }
    }

    /// Entree d'un identifiant de sonde.
    #[must_use]
    pub fn get(&self, probe_id: u32) -> Option<&WorkloadEntry> {
        self.entries.get(probe_id as usize).filter(|e| e.live)
    }

    /// Entree modifiable d'un identifiant de sonde.
    pub fn get_mut(&mut self, probe_id: u32) -> Option<&mut WorkloadEntry> {
        self.entries.get_mut(probe_id as usize).filter(|e| e.live)
    }

    /// Entree d'un `WorkId`.
    #[must_use]
    pub fn by_work_id(&self, work_id: WorkId) -> Option<&WorkloadEntry> {
        self.by_work_id
            .get(&work_id)
            .and_then(|&index| self.entries.get(index))
            .filter(|e| e.live)
    }

    /// Identifiant de sonde d'une unite vivante.
    #[must_use]
    pub fn probe_id_of(&self, work_id: WorkId) -> Option<u32> {
        let index = *self.by_work_id.get(&work_id)?;
        self.entries.get(index).filter(|e| e.live)?;
        u32::try_from(index).ok()
    }

    /// Ticks consolides dans la fenetre de classement en cours.
    #[must_use]
    pub fn window_ticks(&self) -> u64 {
        self.window_ticks
    }

    /// Parcourt les unites vivantes.
    pub fn iter(&self) -> impl Iterator<Item = &WorkloadEntry> {
        self.entries.iter().filter(|e| e.live)
    }

    /// Parcourt les unites vivantes en modification.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut WorkloadEntry> {
        self.entries.iter_mut().filter(|e| e.live)
    }

    /// Nombre d'unites vivantes.
    #[must_use]
    pub fn live_count(&self) -> usize {
        self.entries.iter().filter(|e| e.live).count()
    }

    /// Nombre d'identifiants de sonde attribues, evinces compris.
    #[must_use]
    pub fn allocated_count(&self) -> usize {
        self.entries.len()
    }

    /// Unites evincees depuis le demarrage (`rfx.profiler.evictions`).
    #[must_use]
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Collisions d'identifiant signalees (R-202).
    #[must_use]
    pub fn collisions(&self) -> u64 {
        self.collisions
    }

    /// Niveaux de sonde, indexes par identifiant, tels que Java doit les appliquer.
    #[must_use]
    pub fn levels(&self) -> Vec<u8> {
        self.entries.iter().map(|e| e.level.code()).collect()
    }

    /// Les `n` unites les plus couteuses, de la plus chere a la moins chere.
    ///
    /// Sert `/rfx top`. Les unites eteintes sont exclues : elles n'ont pas de mesure.
    #[must_use]
    pub fn hottest(&self, n: usize) -> Vec<&WorkloadEntry> {
        let mut scan = HotScan::new(n);
        while !self.scan_hottest(&mut scan, usize::MAX) {}
        self.hottest_of(&scan)
    }

    /// Avance le choix des unites les plus couteuses d'au plus `slice` unites. Renvoie
    /// `true` quand toutes ont ete vues. Entre deux tranches la table peut changer : le
    /// choix porte alors sur des couts releves a des instants differents.
    pub fn scan_hottest(&self, scan: &mut HotScan, slice: usize) -> bool {
        if scan.n == 0 {
            return true;
        }
        let end = self.entries.len();
        let stop = scan.next.saturating_add(slice.max(1)).min(end);
        for (index, entry) in self.entries.iter().enumerate().take(stop).skip(scan.next) {
            if entry.live {
                scan.best.push(Ranked {
                    key: (Reverse(entry.cost_ns_per_tick()), entry.work_id),
                    index,
                });
            }
        }
        scan.next = stop;
        // Ne garder que les `n` premieres, sans les trier : le tri attend la fin.
        if scan.best.len() > scan.n {
            scan.best.select_nth_unstable_by_key(scan.n - 1, |r| r.key);
            scan.best.truncate(scan.n);
        }
        stop >= end
    }

    /// Les unites retenues par `scan`, de la plus chere a la moins chere au moment ou
    /// elles ont ete vues. Une place reprise depuis par une autre unite est ecartee.
    #[must_use]
    pub fn hottest_of(&self, scan: &HotScan) -> Vec<&WorkloadEntry> {
        let mut best = scan.best.clone();
        best.sort_unstable_by_key(|r| r.key);
        best.into_iter()
            .filter_map(|r| {
                self.entries
                    .get(r.index)
                    .filter(|e| e.live && e.work_id == r.key.1)
            })
            .collect()
    }

    /// Classement des `n` unites les plus couteuses, pret a traverser la frontiere.
    ///
    /// Rend des identifiants de sonde, jamais de noms : le natif ne retient pas les
    /// noms de classes et de methodes, et c'est Java qui les a declares. Deux copies
    /// de la meme information divergeraient au premier rechargement.
    ///
    /// `measured` compte les unites ayant un cout non nul, toutes sources confondues.
    /// Compare a `tracked`, il dit si le classement est representatif ou si presque
    /// rien n'a ete observe — un classement de zeros est un classement vide, et
    /// l'afficheur doit pouvoir le dire plutot que d'aligner des unites a 0 ns.
    #[must_use]
    pub fn top(&self, n: usize) -> TopWorkloads {
        let mut scan = TopScan::new(n);
        while !self.scan_top(&mut scan, usize::MAX) {}
        scan.finish()
    }

    /// Avance le classement d'au plus `slice` unites, parcourues ou relevees. Renvoie
    /// `true` quand [`TopScan::finish`] peut le rendre. Entre deux tranches la table peut
    /// changer : chaque unite est relevee d'un bloc, mais a son propre instant.
    pub fn scan_top(&self, scan: &mut TopScan, slice: usize) -> bool {
        let window = self.window_ticks;
        let mut budget = slice.max(1);
        let end = self.entries.len();
        if scan.next < end {
            let stop = scan.next.saturating_add(budget).min(end);
            for (index, e) in self.entries.iter().enumerate().take(stop).skip(scan.next) {
                if !e.live {
                    continue;
                }
                let long = e.ranking_cost_ns_per_tick(window);
                let short = e.cost_ns_per_tick();
                scan.tracked += 1;
                scan.measured += u64::from(short > 0 || long > 0);
                if scan.n > 0 {
                    scan.best.push(TopRanked {
                        key: (Reverse(long), Reverse(short), e.work_id),
                        index,
                    });
                }
            }
            budget -= stop - scan.next;
            scan.next = stop;
            // Ne garder que les `n` premieres, sans les trier : le tri attend la fin.
            if scan.best.len() > scan.n && scan.n > 0 {
                scan.best.select_nth_unstable_by_key(scan.n - 1, |r| r.key);
                scan.best.truncate(scan.n);
            }
            if stop < end {
                return false;
            }
            scan.rows.reserve_exact(scan.best.len());
        }

        // Relever les retenues, de la fin de la liste : sa longueur dit ce qui reste.
        // Une place reprise depuis par une autre unite est ecartee.
        let keep = scan.best.len().saturating_sub(budget);
        for ranked in scan.best.drain(keep..) {
            if let Some(e) = self
                .entries
                .get(ranked.index)
                .filter(|e| e.live && e.work_id == ranked.key.2)
            {
                scan.rows.push(TopRow::read(ranked.index, e, window));
            }
        }
        scan.best.is_empty()
    }

    /// Entree du classement d'une unite vivante, pour sa fiche (`/rfx why`, ADR-063) ;
    /// `None` si l'unite n'est pas suivie.
    #[must_use]
    pub fn entry_of(&self, work_id: WorkId) -> Option<TopEntry> {
        let index = *self.by_work_id.get(&work_id)?;
        let entry = self.entries.get(index).filter(|e| e.live)?;
        Some(TopRow::read(index, entry, self.window_ticks).entry())
    }

    /// Evince l'unite `COLD` la moins recemment vue.
    ///
    /// Ne touche jamais a une unite plus chaude que `COLD` : evincer ce qui coute cher
    /// reviendrait a se priver de la mesure qui sert justement a decider (R-321).
    ///
    /// Renvoie l'identifiant de sonde libere, ou `None` si aucune unite n'est
    /// evincable.
    pub fn evict_coldest(&mut self) -> Option<u32> {
        let victim = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.live && e.dynamics.heat == Heat::Cold)
            .min_by_key(|(_, e)| e.dynamics.last_seen_tick)
            .map(|(index, _)| index)?;

        self.entries[victim].evict();
        self.evictions = self.evictions.saturating_add(1);
        u32::try_from(victim).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R-707 : un appel ne parcourt ni ne releve plus d'une tranche, quel que soit le
    /// nombre d'unites demandees, et le classement rendu est celui d'un seul tenant.
    #[test]
    fn the_ranking_by_slices_gives_the_same_answer() {
        let mut store = WorkloadStore::new(1_000);
        for n in 0..500_u64 {
            let id = store.register(work_id(n)).expect("place");
            let cost = f64::from(u32::try_from(n % 17).expect("petit"));
            store
                .get_mut(id)
                .expect("unite")
                .sampled_ns_per_tick
                .update(cost);
        }
        for n in [0, 20, 8_192] {
            for slice in [1, 7, 100, 4_000] {
                let mut scan = TopScan::new(n);
                let mut calls = 1;
                while !store.scan_top(&mut scan, slice) {
                    calls += 1;
                }
                let touched = 500 + n.min(500);
                assert_eq!(calls, touched.div_ceil(slice), "n {n}, tranche {slice}");
                assert_eq!(scan.finish(), store.top(n), "n {n}, tranche {slice}");
            }
        }

        // Une unite retenue puis evincee avant son releve n'est pas rendue.
        let mut scan = TopScan::new(2);
        assert!(!store.scan_top(&mut scan, 500));
        let first = store.top(1).entries[0].probe_id as usize;
        store.entries[first].live = false;
        while !store.scan_top(&mut scan, 1) {}
        assert_eq!(scan.finish().entries.len(), 1);
    }

    /// Des unites enregistrees entre deux releves ne font pas deborder le classement.
    #[test]
    fn the_ranking_never_exceeds_its_size() {
        let mut store = WorkloadStore::new(1_000);
        for n in 0..4_u64 {
            store.register(work_id(n)).expect("place");
        }
        let mut scan = TopScan::new(3);
        // Parcours complet, puis un seul releve.
        assert!(!store.scan_top(&mut scan, 5));
        for n in 4..8_u64 {
            store.register(work_id(n)).expect("place");
        }
        while !store.scan_top(&mut scan, 2) {}
        assert_eq!(scan.finish().entries.len(), 3);
    }

    /// La selection partielle rend exactement le debut du tri complet, egalites de cout
    /// comprises, pour toute taille demandee.
    #[test]
    fn hottest_returns_the_head_of_the_full_ordering() {
        let mut store = WorkloadStore::new(1_000);
        for n in 0..500_u64 {
            let id = store.register(work_id(n * 31 % 500)).expect("place");
            let cost = f64::from(u32::try_from(n % 17).expect("petit"));
            store
                .get_mut(id)
                .expect("unite")
                .sampled_ns_per_tick
                .update(cost);
        }
        let mut all: Vec<(u64, WorkId)> = store
            .entries
            .iter()
            .map(|e| (e.cost_ns_per_tick(), e.work_id))
            .collect();
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for n in [0, 1, 16, 32, 499, 500, 501] {
            let got: Vec<(u64, WorkId)> = store
                .hottest(n)
                .iter()
                .map(|e| (e.cost_ns_per_tick(), e.work_id))
                .collect();
            assert_eq!(got, all[..n.min(all.len())], "n = {n}");
        }
    }

    /// Par tranches, le choix est celui du parcours entier quand la table ne bouge pas ;
    /// une unite eteinte apres avoir ete vue est ecartee.
    #[test]
    fn a_sliced_scan_picks_what_a_whole_scan_picks() {
        let mut store = WorkloadStore::new(1_000);
        for n in 0..500_u64 {
            let id = store.register(work_id(n)).expect("place");
            let cost = f64::from(u32::try_from(n * 37 % 101).expect("petit"));
            store
                .get_mut(id)
                .expect("unite")
                .sampled_ns_per_tick
                .update(cost);
        }
        let ids = |entries: Vec<&WorkloadEntry>| -> Vec<WorkId> {
            entries.iter().map(|e| e.work_id).collect()
        };
        for slice in [1, 7, 128, 499, 500, 10_000] {
            let mut scan = HotScan::new(32);
            let mut calls = 1;
            while !store.scan_hottest(&mut scan, slice) {
                calls += 1;
            }
            assert_eq!(calls, 500_usize.div_ceil(slice).max(1), "tranche {slice}");
            assert_eq!(ids(store.hottest_of(&scan)), ids(store.hottest(32)));
        }
        let mut scan = HotScan::new(2);
        while !store.scan_hottest(&mut scan, 100) {}
        let first = store.hottest_of(&scan)[0].work_id;
        let index = store.by_work_id[&first];
        store.entries[index].live = false;
        assert_eq!(store.hottest_of(&scan).len(), 1);
        // La place reprise par une autre unite ne rend pas celle-ci a sa place.
        store.entries[index].live = true;
        store.entries[index].work_id = work_id(10_000);
        assert_eq!(store.hottest_of(&scan).len(), 1);
    }

    fn work_id(n: u64) -> WorkId {
        WorkId(n)
    }

    /// Simule un tick consolide : chaque unite recoit le temps echantillonne indique.
    fn sampled_tick(store: &mut WorkloadStore, sampled: &[(u32, u64)]) {
        for &(probe, ns) in sampled {
            let entry = store.get_mut(probe).expect("unite");
            entry.window_sampled_ns += ns;
            entry.sampled_ns_per_tick.update(ns as f64);
        }
        for entry in store.iter_mut() {
            if !sampled.iter().any(|&(p, _)| store_index(entry) == Some(p)) {
                entry.sampled_ns_per_tick.update(0.0);
            }
        }
        store.close_ranking_tick(&mut Vec::new());
    }

    /// Les tests ne connaissent l'unite que par son `WorkId` : 1 -> sonde 0, 2 -> 1.
    fn store_index(entry: &WorkloadEntry) -> Option<u32> {
        u32::try_from(entry.work_id.0).ok().map(|n| n - 1)
    }

    #[test]
    fn the_ranking_follows_the_long_window_not_the_last_spike() {
        let mut store = WorkloadStore::new(10);
        let steady = store.register(work_id(1)).expect("reguliere");
        let spiky = store.register(work_id(2)).expect("pic");

        // Une fenetre complete : la reguliere est prelevee un tick sur deux (10 ms),
        // la seconde une seule fois, au dernier tick, avec un pic plus fort.
        for tick in 0..RANKING_WINDOW_TICKS {
            let mut sampled = Vec::new();
            if tick % 2 == 0 {
                sampled.push((steady, 10_000_000));
            }
            if tick == RANKING_WINDOW_TICKS - 1 {
                sampled.push((spiky, 40_000_000));
            }
            sampled_tick(&mut store, &sampled);
        }

        // La moyenne mobile met la seconde devant : c'est le defaut corrige.
        let instant_steady = store.get(steady).expect("r").cost_ns_per_tick();
        let instant_spiky = store.get(spiky).expect("p").cost_ns_per_tick();
        assert!(
            instant_spiky > instant_steady,
            "{instant_spiky} <= {instant_steady}"
        );

        // Le classement, lui, suit la fenetre : 5 ms par tick contre 33 us.
        let top = store.top(2);
        assert_eq!(top.entries[0].probe_id, steady);
        assert_eq!(top.entries[0].window_ns_per_tick, 5_000_000);
        assert_eq!(
            top.entries[1].window_ns_per_tick,
            40_000_000 / RANKING_WINDOW_TICKS
        );
    }

    #[test]
    fn before_the_first_complete_window_the_ongoing_one_ranks() {
        let mut store = WorkloadStore::new(10);
        let unit = store.register(work_id(1)).expect("unite");
        for _ in 0..10 {
            sampled_tick(&mut store, &[(unit, 1_000)]);
        }
        let top = store.top(1);
        assert_eq!(top.entries[0].window_ns_per_tick, 1_000);
        assert_eq!(top.measured, 1);
    }

    #[test]
    fn an_eviction_forgets_the_window() {
        let mut store = WorkloadStore::new(10);
        let unit = store.register(work_id(1)).expect("unite");
        for _ in 0..RANKING_WINDOW_TICKS {
            sampled_tick(&mut store, &[(unit, 1_000)]);
        }
        let entry = store.get_mut(unit).expect("unite");
        assert_eq!(entry.last_window_ns_per_tick, Some(1_000));
        entry.evict();
        assert_eq!(entry.last_window_ns_per_tick, None);
        assert_eq!(entry.window_sampled_ns, 0);
    }

    #[test]
    fn registering_the_same_work_id_yields_the_same_probe_id() {
        let mut store = WorkloadStore::new(10);
        let first = store.register(work_id(1)).expect("premier");
        let again = store.register(work_id(1)).expect("second");
        assert_eq!(first, again);
        assert_eq!(store.live_count(), 1);
    }

    #[test]
    fn probe_ids_are_dense_and_ordered() {
        let mut store = WorkloadStore::new(10);
        assert_eq!(store.register(work_id(1)), Some(0));
        assert_eq!(store.register(work_id(2)), Some(1));
        assert_eq!(store.register(work_id(3)), Some(2));
    }

    /// Le classement rend des identifiants de sonde, et dit d'ou vient chaque cout.
    ///
    /// Un cout sans sa provenance ne se compare pas : celui d'une sonde est mesure a
    /// l'appel, celui d'un echantillonnage est statistique (R-322).
    #[test]
    fn the_ranking_names_the_source_of_each_cost() {
        let mut store = WorkloadStore::new(10);
        let probed = store.register(work_id(1)).expect("probed");
        let sampled = store.register(work_id(2)).expect("sampled");
        let silent = store.register(work_id(3)).expect("silent");

        let entry = store.get_mut(probed).expect("entree");
        entry.dynamics.calls_per_tick.update(10.0);
        entry.dynamics.cpu_ns.record(1_000);

        store
            .get_mut(sampled)
            .expect("entree")
            .sampled_ns_per_tick
            .update(500.0);

        let top = store.top(10);

        assert_eq!(top.schema, TopWorkloads::SCHEMA);
        assert_eq!(top.tracked, 3);
        assert_eq!(
            top.measured, 2,
            "l'unite muette ne compte pas comme mesuree"
        );
        assert_eq!(top.entries[0].probe_id, probed);
        assert_eq!(top.entries[0].source, CostSource::Probe);
        assert_eq!(top.entries[1].probe_id, sampled);
        assert_eq!(top.entries[1].source, CostSource::Sampling);
        assert_eq!(top.entries[2].probe_id, silent);
        assert_eq!(
            top.entries[2].source,
            CostSource::None,
            "sans mesure, il faut le dire, pas rendre zero comme un cout"
        );
    }

    /// `limit` borne les entrees, mais pas les totaux : savoir qu'on regarde vingt
    /// unites sur deux mille est ce qui dit si le classement veut dire quelque chose.
    #[test]
    fn the_limit_bounds_the_entries_not_the_totals() {
        let mut store = WorkloadStore::new(10);
        for n in 1..=5 {
            let id = store.register(work_id(n)).expect("unite");
            let entry = store.get_mut(id).expect("entree");
            entry.dynamics.calls_per_tick.update(f64::from(n as u32));
            entry.dynamics.cpu_ns.record(1_000);
        }

        let top = store.top(2);

        assert_eq!(top.entries.len(), 2);
        assert_eq!(top.tracked, 5);
        assert_eq!(top.measured, 5);
        assert!(
            top.entries[0].cost_ns_per_tick >= top.entries[1].cost_ns_per_tick,
            "le classement doit etre decroissant"
        );
    }

    /// Une commande de diagnostic ne doit pas changer ce qu'elle observe.
    #[test]
    fn ranking_twice_gives_the_same_answer() {
        let mut store = WorkloadStore::new(10);
        let id = store.register(work_id(1)).expect("unite");
        let entry = store.get_mut(id).expect("entree");
        entry.dynamics.calls_per_tick.update(4.0);
        entry.dynamics.cpu_ns.record(2_000);

        assert_eq!(store.top(5), store.top(5));
    }

    /// T-143 / R-321 : au-dela du plafond, une unite `COLD` est evincee.
    #[test]
    fn the_coldest_workload_is_evicted_first() {
        let mut store = WorkloadStore::new(2);
        let a = store.register(work_id(1)).expect("a");
        let b = store.register(work_id(2)).expect("b");

        // `a` a ete vu plus recemment que `b`.
        store.get_mut(b).expect("b").dynamics.last_seen_tick = 10;
        store.get_mut(a).expect("a").dynamics.last_seen_tick = 20;

        let c = store.register(work_id(3)).expect("c");

        assert_eq!(store.evictions(), 1);
        assert!(store.get(b).is_none(), "la plus ancienne est evincee");
        assert!(store.get(a).is_some(), "la plus recente reste");
        assert!(store.get(c).is_some());
    }

    #[test]
    fn a_hot_workload_is_never_evicted() {
        let mut store = WorkloadStore::new(1);
        let hot = store.register(work_id(1)).expect("hot");
        store.get_mut(hot).expect("hot").dynamics.heat = Heat::Critical;

        assert_eq!(
            store.register(work_id(2)),
            None,
            "aucune place, rien d'evincable"
        );
        assert!(store.get(hot).is_some(), "l'unite couteuse est preservee");
        assert_eq!(store.evictions(), 0);
    }

    #[test]
    fn an_evicted_probe_id_is_never_reused() {
        let mut store = WorkloadStore::new(1);
        let first = store.register(work_id(1)).expect("premier");
        store
            .get_mut(first)
            .expect("premier")
            .dynamics
            .last_seen_tick = 1;

        let second = store.register(work_id(2)).expect("second");

        assert_ne!(
            first, second,
            "un identifiant grave dans le bytecode ne se recycle pas"
        );
        assert_eq!(store.allocated_count(), 2);
        assert_eq!(store.live_count(), 1);
    }

    #[test]
    fn an_evicted_workload_comes_back_if_seen_again() {
        let mut store = WorkloadStore::new(1);
        let first = store.register(work_id(1)).expect("premier");
        store.register(work_id(2)).expect("second");
        assert!(store.get(first).is_none(), "evincee");

        let again = store.register(work_id(1)).expect("retour");
        assert_eq!(again, first, "le meme identifiant lui est rendu");
        assert!(store.get(first).is_some());
    }

    #[test]
    fn eviction_turns_the_probe_off_without_freeing_it() {
        let mut store = WorkloadStore::new(1);
        let first = store.register(work_id(1)).expect("premier");
        store.register(work_id(2)).expect("second");

        let levels = store.levels();
        assert_eq!(levels.len(), 2, "les deux identifiants restent declares");
        assert_eq!(
            levels[first as usize],
            ProbeLevel::Off.code(),
            "la sonde evincee est eteinte, pas supprimee"
        );
    }

    /// R-202 : une collision eteint l'unite concernee.
    #[test]
    fn a_collision_disables_the_workload() {
        let mut store = WorkloadStore::new(10);
        let probe = store.register(work_id(1)).expect("unite");

        store.report_collision(work_id(1));

        assert_eq!(store.collisions(), 1);
        assert!(
            store.get(probe).is_none(),
            "mesurer l'une pour l'autre serait pire"
        );
    }

    #[test]
    fn the_hottest_workloads_come_first() {
        let mut store = WorkloadStore::new(10);
        for (index, cost) in [500_u64, 5_000, 50].iter().enumerate() {
            let probe = store.register(work_id(index as u64 + 1)).expect("unite");
            let entry = store.get_mut(probe).expect("unite");
            for _ in 0..64 {
                entry.dynamics.cpu_ns.record(*cost);
            }
            entry.dynamics.calls_per_tick.update(1000.0);
            entry.dynamics.total_calls = 64;
            entry.dynamics.refresh();
        }

        let top = store.hottest(2);
        assert_eq!(top.len(), 2);
        assert!(top[0].dynamics.ns_per_tick() >= top[1].dynamics.ns_per_tick());
        assert_eq!(top[0].work_id, work_id(2), "la plus couteuse d'abord");
    }

    #[test]
    fn asking_for_more_than_available_yields_what_exists() {
        let mut store = WorkloadStore::new(10);
        store.register(work_id(1));
        assert_eq!(store.hottest(50).len(), 1);
    }
}
