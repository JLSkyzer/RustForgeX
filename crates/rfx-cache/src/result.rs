//! C-32, `result_cache` : la memoisation d'un calcul pur.
//!
//! Cahier des charges : PARTIE 5.29, R-540 a R-544. Tests : T-380 a T-383. ADR-087.
//! Maturite : `EXPERIMENTAL` — aucun code n'est deporte, rien n'appelle ce cache.
//!
//! - **R-540** : seul un [`Grant`] permet d'inserer, et seul [`grant`] en delivre un, pour
//!   une unite `PURE`, `DETERMINISTIC` et `CACHEABLE`, au jeu de lectures `Exact`.
//! - La cle porte les entrees **entieres**, comparees octet par octet : aucune collision
//!   de hachage ne peut rendre le resultat d'un autre calcul.
//! - Une ecriture appliquee a une region lue apres le calcul perime l'entree.
//! - Un incident de correction [`ResultCache::revoke`] l'unite : plus rien d'elle n'est
//!   rendu ni retenu tant que son code ne change pas (ADR-105).

use std::collections::{BTreeMap, HashMap};

use rfx_model::{ClassificationFlags, Fingerprint, Precision, Region, WorkId};

use crate::crc32c::crc32c;

/// Taille par defaut (PARTIE 5.29).
pub const DEFAULT_MAX_BYTES: usize = 32 << 20;
/// Entrees au plus par defaut (R-543) ; choix prudent, non mesure.
pub const DEFAULT_MAX_ENTRIES: usize = 4_096;
/// Duree de vie par defaut, en ticks (30 s) ; choix prudent, non mesure.
pub const DEFAULT_TTL_TICKS: u64 = 600;
/// Entrees `HOT` retenues face a l'eviction par defaut (R-543).
pub const DEFAULT_HOT_FLOOR: usize = 256;
/// Fenetre de jugement du taux de succes : 30 minutes de ticks (R-544).
pub const RATE_WINDOW_TICKS: u64 = 36_000;
/// Taux de succes minimal, en pour cent (R-544).
pub const MIN_HIT_PERCENT: u64 = 5;
/// Cout fixe compte par entree, en plus de ses octets.
const ENTRY_OVERHEAD: usize = 160;

/// Motif de refus de la memoisation (R-540).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Un fait manque ou n'est pas sur.
    Unknown,
    /// L'unite n'est pas pure.
    NotPure,
    /// L'unite n'est pas deterministe.
    NotDeterministic,
    /// L'unite n'est pas marquee `CACHEABLE`.
    NotCacheable,
    /// Le jeu de lectures n'est pas exact : la cle ne couvrirait pas les entrees.
    ImpreciseReads(Precision),
}

/// Droit de memoiser les resultats d'une unite, delivre par [`grant`] seul.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    work_id: WorkId,
    fingerprint: Fingerprint,
}

/// R-540 : une unite est-elle memoisable ?
///
/// # Erreurs
///
/// Le premier motif qui l'interdit.
pub fn grant(
    work_id: WorkId,
    fingerprint: Fingerprint,
    flags: ClassificationFlags,
    reads: Precision,
) -> Result<Grant, Refusal> {
    if flags.contains(ClassificationFlags::UNKNOWN) {
        return Err(Refusal::Unknown);
    }
    for (flag, refusal) in [
        (ClassificationFlags::PURE, Refusal::NotPure),
        (
            ClassificationFlags::DETERMINISTIC,
            Refusal::NotDeterministic,
        ),
        (ClassificationFlags::CACHEABLE, Refusal::NotCacheable),
    ] {
        if !flags.contains(flag) {
            return Err(refusal);
        }
    }
    if reads != Precision::Exact {
        return Err(Refusal::ImpreciseReads(reads));
    }
    Ok(Grant {
        work_id,
        fingerprint,
    })
}

/// Bornes du cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultCacheConfig {
    /// Octets au plus.
    pub max_bytes: usize,
    /// Entrees au plus.
    pub max_entries: usize,
    /// Duree de vie d'une entree, en ticks.
    pub ttl_ticks: u64,
    /// Entrees `HOT` que l'eviction ne descend pas en dessous.
    pub hot_floor: usize,
}

impl Default for ResultCacheConfig {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            max_entries: DEFAULT_MAX_ENTRIES,
            ttl_ticks: DEFAULT_TTL_TICKS,
            hot_floor: DEFAULT_HOT_FLOOR,
        }
    }
}

/// Compteurs du cache (`rfx.cache.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResultCacheStats {
    /// Resultats rendus.
    pub hits: u64,
    /// Demandes sans resultat.
    pub misses: u64,
    /// Entrees retirees pour tenir les bornes.
    pub evictions: u64,
    /// Entrees purgees : empreinte changee, region ecrite ou duree de vie passee.
    pub invalidations: u64,
    /// Entrees purgees pour somme de controle fausse (R-542).
    pub corrupt: u64,
}

/// Resultat a retenir.
#[derive(Debug, Clone)]
pub struct Computed {
    /// Entrees normalisees : tout ce que le calcul a lu.
    pub inputs: Vec<u8>,
    /// Sortie.
    pub output: Vec<u8>,
    /// Regions du monde d'ou les entrees viennent.
    pub reads: Vec<Region>,
    /// Epoch du snapshot dont les entrees viennent.
    pub snapshot_epoch: u64,
    /// L'unite est `HOT`.
    pub hot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    work_id: WorkId,
    inputs: Vec<u8>,
}

#[derive(Debug)]
struct Entry {
    fingerprint: Fingerprint,
    output: Vec<u8>,
    reads: Vec<Region>,
    snapshot_epoch: u64,
    born_tick: u64,
    hot: bool,
    crc: u32,
    used: u64,
}

fn cost(key: &Key, entry: &Entry) -> usize {
    // La cle est tenue deux fois : dans la table et dans l'ordre d'usage.
    ENTRY_OVERHEAD
        + 2 * key.inputs.len()
        + entry.output.len()
        + std::mem::size_of_val(entry.reads.as_slice())
}

/// Cache de resultats borne, a eviction LRU.
#[derive(Debug)]
pub struct ResultCache {
    config: ResultCacheConfig,
    entries: HashMap<Key, Entry>,
    /// Ordre d'usage : le plus petit numero est le plus ancien.
    order: BTreeMap<u64, Key>,
    next_use: u64,
    bytes: usize,
    hot: usize,
    stats: ResultCacheStats,
    /// Empreintes revoquees apres un incident de correction ; jamais evincees.
    revoked: HashMap<WorkId, Vec<Fingerprint>>,
    window_start: Option<u64>,
    window_hits: u64,
    window_lookups: u64,
    disabled: bool,
}

impl ResultCache {
    /// Cache vide.
    #[must_use]
    pub fn new(config: ResultCacheConfig) -> Self {
        Self {
            config,
            entries: HashMap::new(),
            order: BTreeMap::new(),
            next_use: 0,
            bytes: 0,
            hot: 0,
            stats: ResultCacheStats::default(),
            revoked: HashMap::new(),
            window_start: None,
            window_hits: 0,
            window_lookups: 0,
            disabled: false,
        }
    }

    /// Compteurs.
    #[must_use]
    pub fn stats(&self) -> ResultCacheStats {
        self.stats
    }

    /// Entrees tenues.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` sans entree.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Octets comptes.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// R-544 : le cache s'est desactive, son taux de succes ne payait pas son cout.
    #[must_use]
    pub fn disabled(&self) -> bool {
        self.disabled
    }

    /// Retour arriere de correction ou divergence de determinisme (R-490) : purge toutes
    /// les sorties de l'unite, quelle que soit la strategie qui les a produites, et
    /// refuse d'en retenir pour l'empreinte `fingerprint` : un [`Grant`] deja delivre, tenu
    /// par une tache en vol, ne remet rien.
    pub fn revoke(&mut self, work_id: WorkId, fingerprint: Fingerprint) {
        let revoked = self.revoked.entry(work_id).or_default();
        if !revoked.contains(&fingerprint) {
            revoked.push(fingerprint);
        }
        let purged: Vec<Key> = self
            .entries
            .keys()
            .filter(|key| key.work_id == work_id)
            .cloned()
            .collect();
        for key in &purged {
            self.remove(key);
            self.stats.invalidations += 1;
        }
    }

    /// Le resultat de ce calcul sur ces entrees, s'il vaut encore. `last_write` rend
    /// l'epoch de la derniere ecriture appliquee qui a pu toucher une region.
    pub fn lookup(
        &mut self,
        grant: &Grant,
        inputs: &[u8],
        tick: u64,
        last_write: impl Fn(Region) -> u64,
    ) -> Option<&[u8]> {
        if self.judge_rate(tick) {
            return None;
        }
        self.window_lookups += 1;
        let key = Key {
            work_id: grant.work_id,
            inputs: inputs.to_vec(),
        };
        let Some(entry) = self.entries.get(&key) else {
            self.stats.misses += 1;
            return None;
        };
        let outdated = entry.fingerprint != grant.fingerprint
            || tick.saturating_sub(entry.born_tick) > self.config.ttl_ticks
            || entry
                .reads
                .iter()
                .any(|region| last_write(*region) > entry.snapshot_epoch);
        let corrupt = entry.crc != crc32c(&[&key.inputs, &entry.output]);
        if outdated || corrupt {
            self.remove(&key);
            if corrupt {
                self.stats.corrupt += 1;
            } else {
                self.stats.invalidations += 1;
            }
            self.stats.misses += 1;
            return None;
        }
        self.stats.hits += 1;
        self.window_hits += 1;
        let used = self.next_use;
        self.next_use += 1;
        let entry = self.entries.get_mut(&key)?;
        self.order.remove(&entry.used);
        entry.used = used;
        self.order.insert(used, key);
        Some(&entry.output)
    }

    /// Retient un resultat. `false` s'il n'a pas pu tenir dans les bornes.
    pub fn insert(&mut self, grant: &Grant, computed: Computed, tick: u64) -> bool {
        let revoked = self
            .revoked
            .get(&grant.work_id)
            .is_some_and(|list| list.contains(&grant.fingerprint));
        if self.judge_rate(tick) || revoked {
            return false;
        }
        let key = Key {
            work_id: grant.work_id,
            inputs: computed.inputs,
        };
        self.remove(&key);
        let entry = Entry {
            fingerprint: grant.fingerprint,
            crc: crc32c(&[&key.inputs, &computed.output]),
            output: computed.output,
            reads: computed.reads,
            snapshot_epoch: computed.snapshot_epoch,
            born_tick: tick,
            hot: computed.hot,
            used: self.next_use,
        };
        let added = cost(&key, &entry);
        if added > self.config.max_bytes || self.config.max_entries == 0 {
            return false;
        }
        while self.entries.len() >= self.config.max_entries
            || self.bytes + added > self.config.max_bytes
        {
            if !self.evict_one() {
                return false;
            }
        }
        self.next_use += 1;
        self.bytes += added;
        self.hot += usize::from(entry.hot);
        self.order.insert(entry.used, key.clone());
        self.entries.insert(key, entry);
        true
    }

    /// Retire la plus ancienne entree non `HOT` ; a defaut la plus ancienne, tant que le
    /// plancher des `HOT` est depasse. `false` si rien ne peut sortir.
    fn evict_one(&mut self) -> bool {
        let above_floor = self.hot > self.config.hot_floor;
        let victim = self
            .order
            .values()
            .find(|key| self.entries.get(key).is_some_and(|e| !e.hot))
            .or_else(|| self.order.values().next().filter(|_| above_floor))
            .cloned();
        let Some(victim) = victim else {
            return false;
        };
        self.remove(&victim);
        self.stats.evictions += 1;
        true
    }

    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= cost(key, &entry);
            self.hot -= usize::from(entry.hot);
            self.order.remove(&entry.used);
        }
    }

    /// R-544 : au bout de chaque fenetre, un taux de succes sous le seuil eteint le cache
    /// et rend sa memoire. Une fenetre sans demande ne juge rien. Rend `true` si eteint.
    fn judge_rate(&mut self, tick: u64) -> bool {
        if self.disabled {
            return true;
        }
        let start = *self.window_start.get_or_insert(tick);
        if tick.saturating_sub(start) >= RATE_WINDOW_TICKS {
            // Sans demande, la comparaison est `0 < 0` : rien n'est juge.
            if self.window_hits.saturating_mul(100)
                < self.window_lookups.saturating_mul(MIN_HIT_PERCENT)
            {
                self.disabled = true;
                self.entries.clear();
                self.order.clear();
                self.bytes = 0;
                self.hot = 0;
                return true;
            }
            self.window_start = Some(tick);
            self.window_hits = 0;
            self.window_lookups = 0;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rfx_model::Domain;

    const MEMOIZABLE: [ClassificationFlags; 4] = [
        ClassificationFlags::PURE,
        ClassificationFlags::DETERMINISTIC,
        ClassificationFlags::CACHEABLE,
        ClassificationFlags::READ_ONLY,
    ];

    fn flags() -> ClassificationFlags {
        MEMOIZABLE
            .iter()
            .fold(ClassificationFlags::EMPTY, |all, f| all.set(*f, true))
    }

    fn fingerprint(mc: u64) -> Fingerprint {
        Fingerprint {
            mc_version: mc,
            ..Fingerprint::default()
        }
    }

    fn granted(id: u64) -> Grant {
        grant(WorkId(id), fingerprint(1), flags(), Precision::Exact).expect("memoisable")
    }

    fn computed(inputs: &[u8], output: &[u8]) -> Computed {
        Computed {
            inputs: inputs.to_vec(),
            output: output.to_vec(),
            reads: Vec::new(),
            snapshot_epoch: 0,
            hot: false,
        }
    }

    fn unwritten(_: Region) -> u64 {
        0
    }

    fn small(max_entries: usize, hot_floor: usize) -> ResultCache {
        ResultCache::new(ResultCacheConfig {
            max_entries,
            hot_floor,
            ..ResultCacheConfig::default()
        })
    }

    /// T-381 : la memoisation est refusee des qu'une condition de R-540 manque.
    #[test]
    fn t381_only_a_pure_deterministic_cacheable_unit_with_exact_reads_is_memoized() {
        let ask = |flags, reads| grant(WorkId(1), fingerprint(1), flags, reads).map(|_| ());
        assert_eq!(ask(flags(), Precision::Exact), Ok(()));
        for (missing, refusal) in [
            (ClassificationFlags::PURE, Refusal::NotPure),
            (
                ClassificationFlags::DETERMINISTIC,
                Refusal::NotDeterministic,
            ),
            (ClassificationFlags::CACHEABLE, Refusal::NotCacheable),
        ] {
            assert_eq!(
                ask(flags().set(missing, false), Precision::Exact),
                Err(refusal)
            );
        }
        let unknown = flags().set(ClassificationFlags::UNKNOWN, true);
        assert_eq!(ask(unknown, Precision::Exact), Err(Refusal::Unknown));
        for reads in [Precision::OverApprox, Precision::Unknown] {
            assert_eq!(ask(flags(), reads), Err(Refusal::ImpreciseReads(reads)));
        }
    }

    #[test]
    fn a_result_is_only_returned_for_its_unit_and_its_exact_inputs() {
        let mut cache = ResultCache::new(ResultCacheConfig::default());
        assert!(cache.insert(&granted(1), computed(b"abc", b"out"), 10));
        assert_eq!(
            cache.lookup(&granted(1), b"abc", 11, unwritten),
            Some(&b"out"[..])
        );
        assert_eq!(cache.lookup(&granted(1), b"abd", 11, unwritten), None);
        assert_eq!(cache.lookup(&granted(2), b"abc", 11, unwritten), None);
        assert_eq!((cache.stats().hits, cache.stats().misses), (1, 2));
    }

    /// T-380 et R-541 : une empreinte changee ignore et purge l'entree.
    #[test]
    fn t380_another_fingerprint_purges_the_entry() {
        let mut cache = ResultCache::new(ResultCacheConfig::default());
        cache.insert(&granted(1), computed(b"a", b"x"), 0);
        let rebuilt = grant(WorkId(1), fingerprint(2), flags(), Precision::Exact).unwrap();
        assert_eq!(cache.lookup(&rebuilt, b"a", 0, unwritten), None);
        assert!(cache.is_empty());
        assert_eq!(cache.bytes(), 0);
        assert_eq!(cache.stats().invalidations, 1);
    }

    #[test]
    fn a_later_write_to_a_read_region_or_an_expired_life_purges_the_entry() {
        let region = Region::Domain(Domain::WorldBlocks);
        let mut cache = ResultCache::new(ResultCacheConfig::default());
        let read = Computed {
            reads: vec![region],
            snapshot_epoch: 7,
            ..computed(b"a", b"x")
        };
        cache.insert(&granted(1), read.clone(), 0);
        assert!(cache.lookup(&granted(1), b"a", 0, |_| 7).is_some());
        assert!(cache.lookup(&granted(1), b"a", 0, |_| 8).is_none());
        assert!(cache.is_empty());

        cache.insert(&granted(1), read, 100);
        let last = 100 + DEFAULT_TTL_TICKS;
        assert!(cache.lookup(&granted(1), b"a", last, unwritten).is_some());
        assert!(cache
            .lookup(&granted(1), b"a", last + 1, unwritten)
            .is_none());
        assert_eq!(cache.stats().invalidations, 2);
    }

    /// T-382 : une entree corrompue est purgee et comptee, jamais rendue.
    #[test]
    fn t382_a_corrupt_entry_is_purged_and_counted() {
        let mut cache = ResultCache::new(ResultCacheConfig::default());
        cache.insert(&granted(1), computed(b"a", b"sortie"), 0);
        for entry in cache.entries.values_mut() {
            entry.output[0] ^= 1;
        }
        assert_eq!(cache.lookup(&granted(1), b"a", 0, unwritten), None);
        assert_eq!(cache.stats().corrupt, 1);
        assert!(cache.is_empty());
    }

    /// T-383 et R-543 : bornes tenues, la moins recemment utilisee sort la premiere, les
    /// entrees `HOT` restent jusqu'au plancher.
    #[test]
    fn t383_under_pressure_the_least_recently_used_cold_entry_leaves_first() {
        let mut cache = small(3, 1);
        let hot = Computed {
            hot: true,
            ..computed(b"h", b"x")
        };
        cache.insert(&granted(1), hot, 0);
        cache.insert(&granted(1), computed(b"a", b"x"), 0);
        cache.insert(&granted(1), computed(b"b", b"x"), 0);
        assert!(cache.lookup(&granted(1), b"a", 0, unwritten).is_some());
        cache.insert(&granted(1), computed(b"c", b"x"), 0);
        assert_eq!(cache.len(), 3);
        assert!(cache.lookup(&granted(1), b"b", 0, unwritten).is_none());
        assert!(cache.lookup(&granted(1), b"h", 0, unwritten).is_some());
        assert_eq!(cache.stats().evictions, 1);
    }

    #[test]
    fn the_hot_floor_refuses_an_insertion_and_yields_above_it() {
        let hot = |inputs: &[u8]| Computed {
            hot: true,
            ..computed(inputs, b"x")
        };
        let mut kept = small(1, 1);
        assert!(kept.insert(&granted(1), hot(b"h"), 0));
        assert!(!kept.insert(&granted(1), computed(b"a", b"x"), 0));
        assert!(kept.lookup(&granted(1), b"h", 0, unwritten).is_some());

        let mut above = small(2, 1);
        above.insert(&granted(1), hot(b"h"), 0);
        above.insert(&granted(1), hot(b"i"), 0);
        assert!(above.insert(&granted(1), computed(b"a", b"x"), 0));
        assert!(above.lookup(&granted(1), b"h", 0, unwritten).is_none());
        assert!(above.lookup(&granted(1), b"i", 0, unwritten).is_some());
    }

    #[test]
    fn the_byte_bound_is_held_and_an_oversized_result_is_refused() {
        let mut cache = ResultCache::new(ResultCacheConfig {
            max_bytes: 1_000,
            ..ResultCacheConfig::default()
        });
        assert!(!cache.insert(&granted(1), computed(b"a", &[0; 2_000]), 0));
        for i in 0..32_u8 {
            assert!(cache.insert(&granted(1), computed(&[i], &[0; 100]), 0));
            assert!(cache.bytes() <= 1_000);
        }
        assert!(cache.stats().evictions > 0);
        // Remplacer une entree ne compte pas son poids deux fois.
        let before = cache.bytes();
        assert!(cache.insert(&granted(1), computed(&[31], &[0; 100]), 0));
        assert_eq!(cache.bytes(), before);
    }

    /// R-490 : apres un incident de correction, les sorties de l'unite ne sont plus
    /// rendues ni retenues, quelle que soit la strategie reprise ensuite.
    #[test]
    fn a_revoked_unit_returns_and_keeps_nothing_until_its_code_changes() {
        let mut cache = ResultCache::new(ResultCacheConfig::default());
        cache.insert(&granted(1), computed(b"a", b"faux"), 0);
        cache.insert(&granted(2), computed(b"a", b"sain"), 0);
        cache.revoke(WorkId(1), fingerprint(1));
        assert_eq!(cache.lookup(&granted(1), b"a", 0, unwritten), None);
        assert!(
            !cache.insert(&granted(1), computed(b"a", b"faux"), 0),
            "une tache en vol ne remet rien"
        );
        assert!(cache.lookup(&granted(2), b"a", 0, unwritten).is_some());
        assert_eq!(cache.stats().invalidations, 1);

        let rebuilt = grant(WorkId(1), fingerprint(2), flags(), Precision::Exact).unwrap();
        assert!(cache.insert(&rebuilt, computed(b"a", b"neuf"), 0));
        assert!(!cache.insert(&granted(1), computed(b"b", b"faux"), 0));
    }

    /// R-544 : sous 5 % de succes sur une fenetre, le cache s'eteint et rend sa memoire.
    #[test]
    fn a_cache_that_almost_never_hits_turns_itself_off() {
        let run = |hits: u64| {
            let mut cache = ResultCache::new(ResultCacheConfig {
                ttl_ticks: u64::MAX,
                ..ResultCacheConfig::default()
            });
            cache.insert(&granted(1), computed(b"a", b"x"), 0);
            for _ in 0..hits {
                cache.lookup(&granted(1), b"a", 1, unwritten);
            }
            for _ in hits..100 {
                cache.lookup(&granted(1), b"absent", 1, unwritten);
            }
            assert!(!cache.disabled(), "la fenetre n'est pas finie");
            cache.lookup(&granted(1), b"a", RATE_WINDOW_TICKS, unwritten);
            cache
        };
        assert!(!run(5).disabled());
        let mut off = run(4);
        assert!(off.disabled());
        assert_eq!((off.len(), off.bytes()), (0, 0));
        assert!(!off.insert(&granted(1), computed(b"a", b"x"), RATE_WINDOW_TICKS));

        let mut idle = ResultCache::new(ResultCacheConfig::default());
        idle.insert(&granted(1), computed(b"a", b"x"), 0);
        idle.insert(&granted(1), computed(b"b", b"x"), RATE_WINDOW_TICKS * 3);
        assert!(!idle.disabled(), "aucune demande : rien a juger");
    }
}
