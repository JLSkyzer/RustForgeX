//! SM-04 : fenetre de tick.
//!
//! Composant : C-01 (ouverture), C-05 (mesure). Interface : IF-02.
//! Cahier des charges : PARTIE 3.5 et PARTIE 7.4. Exigences : R-706 (fermeture
//! implicite d'un tick non termine), R-707 (aucun hook au-dela de la deadline),
//! R-732 (chaque operation dans sa phase). Maturite : `STABLE`.
//!
//! ```text
//! CLOSED --tick_begin--> OPEN_PRE --phase(VANILLA)--> OPEN_VANILLA
//!    ^                                                      |
//!    |                                               phase(DRAIN)
//!    |                                                      v
//!    +---tick_end--- OPEN_POST <--phase(POST)-- DRAINING <---+
//! ```

use std::time::{Duration, Instant};

use rfx_model::Side;

/// Duree maximale par defaut d'un hook de tick (`tick.max_hook_ns`, R-707).
pub const DEFAULT_MAX_HOOK_NS: u64 = 500_000;

/// Accroche du cycle de tick dont la duree est mesuree (R-707).
///
/// Distinguer les accroches est ce qui rend `hook_budget_exceeded` interpretable : un
/// `tick_end` qui traine concentre les depassements sur [`HookKind::End`], alors
/// qu'une pause du ramasse-miettes, comptee dans le temps ecoule de toute accroche
/// qu'elle interrompt, les repartit au prorata des appels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    /// `rfx_tick_begin`.
    Begin,
    /// `rfx_phase`, quatre fois par tick.
    Phase,
    /// `rfx_tick_end`.
    End,
}

/// Ce que faisait le runtime quand un fil y est arrive : la famille d'appels qui
/// tenait son verrou. Releve pour les depassements d'accroche dus a l'attente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LockUse {
    /// Verrou libre : l'attente ne vient pas d'un autre appel au runtime (fil
    /// preempte, ramasse-miettes).
    Free,
    /// Cycle de tick.
    Tick,
    /// Tampons et niveaux de sonde.
    Probes,
    /// Enregistrement d'unites de travail.
    Registration,
    /// Passage de relais avec l'analyse : acces, reprise et ecriture des faits, appels
    /// courts par construction.
    Analysis,
    /// Choix des racines : parcours de toutes les unites suivies.
    Roots,
    /// Publication de l'analyse : decompte des decisions et etalonnage.
    Publication,
    /// Base persistante.
    Database,
    /// Statut, classement, explications et demandes de l'utilisateur.
    Report,
    /// Tout autre appel.
    Other,
}

impl LockUse {
    /// Toutes les valeurs, dans l'ordre de leurs discriminants.
    pub const ALL: [Self; 10] = [
        Self::Free,
        Self::Tick,
        Self::Probes,
        Self::Registration,
        Self::Analysis,
        Self::Roots,
        Self::Publication,
        Self::Database,
        Self::Report,
        Self::Other,
    ];

    /// Nom stable, publie dans le statut.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Tick => "tick",
            Self::Probes => "probes",
            Self::Registration => "registration",
            Self::Analysis => "analysis",
            Self::Roots => "roots",
            Self::Publication => "publication",
            Self::Database => "database",
            Self::Report => "report",
            Self::Other => "other",
        }
    }

    /// Relit un discriminant ; une valeur inconnue vaut [`Self::Other`].
    #[must_use]
    pub fn from_code(code: u8) -> Self {
        Self::ALL
            .get(usize::from(code))
            .copied()
            .unwrap_or(Self::Other)
    }
}

impl HookKind {
    /// Nom stable, publie dans le statut.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Begin => "begin",
            Self::Phase => "phase",
            Self::End => "end",
        }
    }
}

/// Phase du tick, telle que Java la declare (IF-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TickPhase {
    /// Avant le tick du jeu : publication des decisions, preparation des snapshots.
    Pre,
    /// Tick Minecraft et mods : les sondes travaillent.
    Vanilla,
    /// Fin de tick : recuperation des taches, verification des conflits, commit.
    Drain,
    /// Apres le tick : collecte des metriques, traitement des resultats.
    Post,
}

impl TickPhase {
    /// Convertit le code entier transmis par Java.
    ///
    /// Renvoie `None` pour toute autre valeur : un code inconnu est un defaut de
    /// programmation, jamais une phase devinee.
    #[must_use]
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Pre),
            1 => Some(Self::Vanilla),
            2 => Some(Self::Drain),
            3 => Some(Self::Post),
            _ => None,
        }
    }

    /// Code entier transmis a travers la frontiere.
    #[must_use]
    pub fn code(self) -> i32 {
        match self {
            Self::Pre => 0,
            Self::Vanilla => 1,
            Self::Drain => 2,
            Self::Post => 3,
        }
    }

    /// Libelle publie dans les diagnostics.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pre => "PRE",
            Self::Vanilla => "VANILLA",
            Self::Drain => "DRAIN",
            Self::Post => "POST",
        }
    }
}

/// Etat de la fenetre de tick (SM-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    /// Aucun tick en cours.
    Closed,
    /// Tick ouvert, phase courante.
    Open(TickPhase),
}

impl WindowState {
    /// Indique si un snapshot peut etre pris (R-732 : uniquement en `OPEN_PRE`).
    #[must_use]
    pub fn allows_snapshot(self) -> bool {
        matches!(self, Self::Open(TickPhase::Pre))
    }

    /// Indique si un commit peut avoir lieu (R-732 : uniquement en `DRAINING`).
    #[must_use]
    pub fn allows_commit(self) -> bool {
        matches!(self, Self::Open(TickPhase::Drain))
    }

    /// Phase courante, ou `None` si la fenetre est fermee.
    #[must_use]
    pub fn phase(self) -> Option<TickPhase> {
        match self {
            Self::Closed => None,
            Self::Open(p) => Some(p),
        }
    }
}

/// Compteurs de la fenetre de tick, exposes par la telemetrie (C-34).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickMetrics {
    /// Ticks ouverts depuis le demarrage.
    pub ticks: u64,
    /// Ticks fermes implicitement faute de `tick_end` (R-706, `rfx.tick.unbalanced`).
    pub unbalanced: u64,
    /// Transitions de phase refusees parce qu'elles ne suivaient pas SM-04.
    pub invalid_transitions: u64,
    /// Hooks ayant depasse la deadline (R-707).
    pub hook_budget_exceeded: u64,
    /// Depassements de `rfx_tick_begin`.
    pub hook_exceeded_begin: u64,
    /// Depassements de `rfx_phase`.
    pub hook_exceeded_phase: u64,
    /// Depassements de `rfx_tick_end`.
    pub hook_exceeded_end: u64,
    /// Depassements qui n'auraient pas eu lieu sans l'attente precedant le travail.
    pub hook_exceeded_by_wait: u64,
    /// Les memes, selon ce qui tenait le verrou a l'arrivee ([`LockUse::ALL`]).
    pub wait_exceeded_holders: [u64; LockUse::ALL.len()],
    /// Depassements du travail seul dont le fil a calcule au moins la moitie.
    pub work_overrun_on_cpu: u64,
    /// Depassements du travail seul passes pour plus de moitie hors du processeur :
    /// fil preempte, faute de page ou ramasse-miettes.
    pub work_overrun_off_cpu: u64,
    /// Unites relues par la cloture, sur tous les ticks.
    pub end_units_total: u64,
    /// Unites relues par les clotures qui ont depasse leur deadline.
    pub end_overrun_units: u64,
    /// Depassements de cloture pendant lesquels toutes les unites ont ete revues.
    pub end_overrun_full_reviews: u64,
    /// Duree cumulee de `rfx_tick_end`, attente comprise, sur tous les ticks.
    pub end_ns_total: u64,
    /// Part de la consolidation des mesures dans les clotures, sur tous les ticks.
    pub end_consolidate_ns_total: u64,
    /// Part de l'ajustement des niveaux de sonde, sur tous les ticks.
    pub end_adapt_ns_total: u64,
    /// Duree cumulee des clotures qui ont depasse leur deadline.
    pub end_overrun_ns: u64,
    /// Part de la consolidation dans ces clotures en depassement.
    pub end_overrun_consolidate_ns: u64,
    /// Part de l'ajustement des niveaux dans ces clotures en depassement.
    pub end_overrun_adapt_ns: u64,
    /// Pire duree d'accroche observee depuis le demarrage, en nanosecondes.
    pub worst_hook_ns: u64,
    /// Accroche qui a produit la pire duree ; `None` avant la premiere mesure.
    pub worst_hook: Option<HookKind>,
    /// Duree cumulee passee dans la fenetre, en nanosecondes.
    pub total_window_ns: u64,
    /// Duree de la derniere fenetre fermee, en nanosecondes.
    pub last_window_ns: u64,
}

/// Fenetre de tick : suit l'etat, mesure la duree, compte les anomalies.
///
/// Elle n'interrompt jamais le jeu : une transition non conforme est comptee et
/// ignoree, jamais transformee en erreur remontant jusqu'a Forge.
#[derive(Debug)]
pub struct TickWindow {
    state: WindowState,
    tick: u64,
    side: Side,
    opened_at: Option<Instant>,
    max_hook: Duration,
    metrics: TickMetrics,
    /// Travail de la cloture en cours, en attente du jugement de sa duree.
    end_work: Option<EndWork>,
}

/// Duree en nanosecondes, bornee a `u64`.
fn duration_ns(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// Ce qu'une cloture de tick a fait, annonce avant que sa duree soit jugee.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EndWork {
    /// Unites relues par la consolidation.
    pub units: u32,
    /// Un nouveau plafond a fait revoir le niveau de toutes les unites.
    pub all_reviewed: bool,
    /// Duree de la consolidation des mesures.
    pub consolidate: Duration,
    /// Duree de l'ajustement des niveaux de sonde.
    pub adapt: Duration,
}

impl Default for TickWindow {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HOOK_NS)
    }
}

impl TickWindow {
    /// Construit une fenetre fermee.
    #[must_use]
    pub fn new(max_hook_ns: u64) -> Self {
        Self {
            state: WindowState::Closed,
            tick: 0,
            side: Side::Common,
            opened_at: None,
            max_hook: Duration::from_nanos(max_hook_ns),
            metrics: TickMetrics::default(),
            end_work: None,
        }
    }

    /// Ouvre un tick.
    ///
    /// R-706 : si la fenetre precedente est restee ouverte — un autre mod ayant
    /// interrompu le tick avant le `POST` —, elle est fermee implicitement et
    /// comptee. Le jeu n'en sait rien ; c'est exactement ce qu'on veut.
    pub fn begin(&mut self, tick: u64, side: Side, now: Instant) {
        if self.state != WindowState::Closed {
            self.metrics.unbalanced = self.metrics.unbalanced.saturating_add(1);
            self.close(now);
        }
        self.state = WindowState::Open(TickPhase::Pre);
        self.tick = tick;
        self.side = side;
        self.opened_at = Some(now);
        self.metrics.ticks = self.metrics.ticks.saturating_add(1);
    }

    /// Declare une transition de phase.
    ///
    /// Renvoie `true` si la transition est conforme a SM-04. Une transition non
    /// conforme est comptee et refusee, sans effet sur l'etat : accepter un ordre
    /// arbitraire reviendrait a autoriser un commit hors de la phase de drain.
    pub fn phase(&mut self, phase: TickPhase) -> bool {
        let accepted = match (self.state, phase) {
            (WindowState::Open(TickPhase::Pre), TickPhase::Vanilla)
            | (WindowState::Open(TickPhase::Vanilla), TickPhase::Drain)
            | (WindowState::Open(TickPhase::Drain), TickPhase::Post) => true,
            // `PRE` est deja pose par `begin` : le redeclarer est sans effet mais
            // n'est pas une anomalie, Java pouvant l'emettre explicitement.
            (WindowState::Open(TickPhase::Pre), TickPhase::Pre) => true,
            _ => false,
        };

        if accepted {
            self.state = WindowState::Open(phase);
        } else {
            self.metrics.invalid_transitions = self.metrics.invalid_transitions.saturating_add(1);
        }
        accepted
    }

    /// Ferme le tick.
    ///
    /// Renvoie `true` si un tick etait effectivement ouvert. Un `tick_end` sans
    /// `tick_begin` est compte comme transition invalide.
    pub fn end(&mut self, now: Instant) -> bool {
        if self.state == WindowState::Closed {
            self.metrics.invalid_transitions = self.metrics.invalid_transitions.saturating_add(1);
            return false;
        }
        self.close(now);
        true
    }

    /// Ferme la fenetre et enregistre sa duree.
    fn close(&mut self, now: Instant) {
        if let Some(opened) = self.opened_at.take() {
            let elapsed = now.saturating_duration_since(opened);
            let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
            self.metrics.last_window_ns = nanos;
            self.metrics.total_window_ns = self.metrics.total_window_ns.saturating_add(nanos);
        }
        self.state = WindowState::Closed;
    }

    /// Comptabilise la duree d'un hook et signale un depassement de deadline.
    ///
    /// Renvoie `true` si le hook a tenu dans son budget (R-707). Un depassement est
    /// compte, par accroche : c'est le signal qui fera reduire l'activite du runtime,
    /// pas une erreur. La pire duree est retenue avec l'accroche qui l'a produite.
    pub fn record_hook(&mut self, kind: HookKind, duration: Duration) -> bool {
        // Le travail annonce appartient a la cloture en cours, a elle seule.
        let end_work = match kind {
            HookKind::End => self.end_work.take(),
            HookKind::Begin | HookKind::Phase => None,
        };
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        if self.metrics.worst_hook.is_none() || nanos > self.metrics.worst_hook_ns {
            self.metrics.worst_hook_ns = nanos;
            self.metrics.worst_hook = Some(kind);
        }
        let consolidate = end_work.map_or(0, |w| duration_ns(w.consolidate));
        let adapt = end_work.map_or(0, |w| duration_ns(w.adapt));
        if kind == HookKind::End {
            let m = &mut self.metrics;
            m.end_ns_total = m.end_ns_total.saturating_add(nanos);
            m.end_consolidate_ns_total = m.end_consolidate_ns_total.saturating_add(consolidate);
            m.end_adapt_ns_total = m.end_adapt_ns_total.saturating_add(adapt);
        }
        if duration <= self.max_hook {
            return true;
        }
        let m = &mut self.metrics;
        m.hook_budget_exceeded = m.hook_budget_exceeded.saturating_add(1);
        if kind == HookKind::End {
            m.end_overrun_ns = m.end_overrun_ns.saturating_add(nanos);
            m.end_overrun_consolidate_ns = m.end_overrun_consolidate_ns.saturating_add(consolidate);
            m.end_overrun_adapt_ns = m.end_overrun_adapt_ns.saturating_add(adapt);
        }
        if let Some(work) = end_work {
            m.end_overrun_units = m.end_overrun_units.saturating_add(u64::from(work.units));
            m.end_overrun_full_reviews = m
                .end_overrun_full_reviews
                .saturating_add(u64::from(work.all_reviewed));
        }
        let by_kind = match kind {
            HookKind::Begin => &mut m.hook_exceeded_begin,
            HookKind::Phase => &mut m.hook_exceeded_phase,
            HookKind::End => &mut m.hook_exceeded_end,
        };
        *by_kind = by_kind.saturating_add(1);
        false
    }

    /// Annonce le travail de la cloture en cours, avant que sa duree soit jugee.
    pub fn note_end_work(&mut self, work: EndWork) {
        self.metrics.end_units_total = self
            .metrics
            .end_units_total
            .saturating_add(u64::from(work.units));
        self.end_work = Some(work);
    }

    /// [`Self::record_hook`] pour une accroche qui a d'abord attendu `wait` (le verrou
    /// du runtime), tenu a l'arrivee par `holder`. La duree jugee reste la duree entiere :
    /// c'est ce que paie le fil de jeu. Un depassement que le travail seul n'aurait pas
    /// produit est compte a part, avec ce detenteur.
    ///
    /// `on_cpu` donne le temps processeur du travail seul, ou `None` s'il n'est pas
    /// mesurable ; il n'est demande que pour un depassement du a ce travail.
    pub fn record_waited_hook(
        &mut self,
        kind: HookKind,
        duration: Duration,
        wait: Duration,
        holder: LockUse,
        on_cpu: impl FnOnce() -> Option<Duration>,
    ) -> bool {
        let held = self.record_hook(kind, duration);
        if held {
            return true;
        }
        let own = duration.saturating_sub(wait);
        let m = &mut self.metrics;
        if own <= self.max_hook {
            m.hook_exceeded_by_wait = m.hook_exceeded_by_wait.saturating_add(1);
            let count = &mut m.wait_exceeded_holders[holder as usize];
            *count = count.saturating_add(1);
        } else if let Some(on_cpu) = on_cpu() {
            let count = if on_cpu >= own / 2 {
                &mut m.work_overrun_on_cpu
            } else {
                &mut m.work_overrun_off_cpu
            };
            *count = count.saturating_add(1);
        }
        false
    }

    /// Etat courant de la fenetre.
    #[must_use]
    pub fn state(&self) -> WindowState {
        self.state
    }

    /// Numero du tick courant, ou du dernier tick ouvert.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Cote sur lequel le tick courant s'execute.
    #[must_use]
    pub fn side(&self) -> Side {
        self.side
    }

    /// Compteurs de la fenetre.
    #[must_use]
    pub fn metrics(&self) -> TickMetrics {
        self.metrics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(offset_ms: u64) -> Instant {
        // Base fixe pour que les durees soient deterministes.
        static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *BASE.get_or_init(Instant::now) + Duration::from_millis(offset_ms)
    }

    #[test]
    fn phase_codes_round_trip() {
        for phase in [
            TickPhase::Pre,
            TickPhase::Vanilla,
            TickPhase::Drain,
            TickPhase::Post,
        ] {
            assert_eq!(TickPhase::from_code(phase.code()), Some(phase));
        }
        assert_eq!(TickPhase::from_code(-1), None);
        assert_eq!(TickPhase::from_code(4), None);
    }

    #[test]
    fn a_nominal_tick_follows_the_state_machine() {
        let mut w = TickWindow::default();
        assert_eq!(w.state(), WindowState::Closed);

        w.begin(1, Side::Server, at(0));
        assert_eq!(w.state(), WindowState::Open(TickPhase::Pre));
        assert!(w.state().allows_snapshot(), "R-732 : snapshot en PRE");
        assert!(!w.state().allows_commit());

        assert!(w.phase(TickPhase::Vanilla));
        assert!(w.phase(TickPhase::Drain));
        assert!(w.state().allows_commit(), "R-732 : commit en DRAIN");
        assert!(!w.state().allows_snapshot());

        assert!(w.phase(TickPhase::Post));
        assert!(w.end(at(50)));

        assert_eq!(w.state(), WindowState::Closed);
        assert_eq!(w.metrics().ticks, 1);
        assert_eq!(w.metrics().unbalanced, 0);
        assert_eq!(w.metrics().invalid_transitions, 0);
        assert_eq!(w.metrics().last_window_ns, 50_000_000);
    }

    /// R-706 : un tick sans `tick_end` est ferme implicitement au suivant.
    #[test]
    fn an_unterminated_tick_is_closed_implicitly() {
        let mut w = TickWindow::default();

        w.begin(1, Side::Server, at(0));
        w.phase(TickPhase::Vanilla);
        // Un autre mod a interrompu le tick : ni DRAIN, ni POST, ni tick_end.

        w.begin(2, Side::Server, at(50));

        assert_eq!(
            w.metrics().unbalanced,
            1,
            "la fermeture implicite doit etre comptee"
        );
        assert_eq!(w.metrics().ticks, 2);
        assert_eq!(
            w.state(),
            WindowState::Open(TickPhase::Pre),
            "le nouveau tick est ouvert"
        );
        assert_eq!(w.tick(), 2);
    }

    #[test]
    fn an_out_of_order_transition_is_refused_and_counted() {
        let mut w = TickWindow::default();
        w.begin(1, Side::Server, at(0));

        // Sauter directement au drain contournerait la phase du jeu.
        assert!(!w.phase(TickPhase::Drain));
        assert_eq!(
            w.state(),
            WindowState::Open(TickPhase::Pre),
            "l'etat ne bouge pas"
        );
        assert_eq!(w.metrics().invalid_transitions, 1);

        // Revenir en arriere est tout aussi refuse.
        assert!(w.phase(TickPhase::Vanilla));
        assert!(!w.phase(TickPhase::Pre));
        assert_eq!(w.metrics().invalid_transitions, 2);
    }

    #[test]
    fn a_phase_outside_any_tick_is_refused() {
        let mut w = TickWindow::default();
        assert!(!w.phase(TickPhase::Vanilla));
        assert_eq!(w.metrics().invalid_transitions, 1);
        assert_eq!(w.state(), WindowState::Closed);
    }

    #[test]
    fn an_end_without_a_begin_is_counted() {
        let mut w = TickWindow::default();
        assert!(!w.end(at(0)));
        assert_eq!(w.metrics().invalid_transitions, 1);
        assert_eq!(w.metrics().ticks, 0);
    }

    /// R-707 : un hook trop long est signale, jamais transforme en erreur.
    #[test]
    fn a_hook_over_budget_is_reported() {
        let mut w = TickWindow::new(DEFAULT_MAX_HOOK_NS);

        assert!(w.record_hook(HookKind::Phase, Duration::from_nanos(1_000)));
        assert_eq!(w.metrics().hook_budget_exceeded, 0);

        assert!(w.record_hook(HookKind::Phase, Duration::from_nanos(DEFAULT_MAX_HOOK_NS)));
        assert_eq!(
            w.metrics().hook_budget_exceeded,
            0,
            "la deadline elle-meme tient"
        );

        assert!(!w.record_hook(
            HookKind::Phase,
            Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 1)
        ));
        assert_eq!(w.metrics().hook_budget_exceeded, 1);
    }

    /// Le travail de la cloture est cumule a part pour les seuls depassements de fin :
    /// c'est ce qui dit s'ils suivent la charge ou tombent au hasard.
    #[test]
    fn end_overruns_carry_the_work_done_in_them() {
        let mut w = TickWindow::new(DEFAULT_MAX_HOOK_NS);
        let over = Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 1);
        let held = Duration::from_nanos(1);

        let work = |units, all_reviewed, consolidate, adapt| EndWork {
            units,
            all_reviewed,
            consolidate: Duration::from_nanos(consolidate),
            adapt: Duration::from_nanos(adapt),
        };
        w.note_end_work(work(10, false, 2, 3));
        assert!(w.record_hook(HookKind::End, held));
        w.note_end_work(work(300, true, 500, 70));
        assert!(!w.record_hook(HookKind::End, over));
        // Sans travail annonce (aucun tick ouvert) : rien n'est repris du precedent.
        assert!(!w.record_hook(HookKind::End, over));
        // Une autre accroche ne consomme pas le releve de la fin.
        w.note_end_work(work(7, false, 11, 13));
        assert!(!w.record_hook(HookKind::Begin, over));

        let m = w.metrics();
        assert_eq!(m.end_units_total, 317);
        assert_eq!(m.end_overrun_units, 300);
        assert_eq!(m.end_overrun_full_reviews, 1);
        let over_ns = DEFAULT_MAX_HOOK_NS + 1;
        // Trois fins : une dans le budget, deux au-dela.
        assert_eq!(m.end_ns_total, 1 + 2 * over_ns);
        assert_eq!(m.end_consolidate_ns_total, 502);
        assert_eq!(m.end_adapt_ns_total, 73);
        assert_eq!(m.end_overrun_ns, 2 * over_ns);
        assert_eq!(m.end_overrun_consolidate_ns, 500);
        assert_eq!(m.end_overrun_adapt_ns, 70);
    }

    /// Un depassement que seule l'attente avant le travail explique est compte a part ;
    /// celui que le travail seul depassait ne l'est pas.
    #[test]
    fn an_overrun_explained_by_waiting_alone_is_told_apart() {
        let mut w = TickWindow::new(DEFAULT_MAX_HOOK_NS);
        let over = Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 100);
        assert!(!w.record_waited_hook(
            HookKind::End,
            over,
            Duration::from_nanos(200),
            LockUse::Probes,
            || unreachable!("attente seule")
        ));
        assert!(!w.record_waited_hook(
            HookKind::End,
            over,
            Duration::from_nanos(50),
            LockUse::Analysis,
            || None
        ));
        assert!(w.record_waited_hook(
            HookKind::End,
            Duration::from_nanos(100),
            Duration::from_nanos(90),
            LockUse::Free,
            || unreachable!("dans le budget")
        ));
        assert_eq!(w.metrics().hook_budget_exceeded, 2);
        assert_eq!(w.metrics().hook_exceeded_by_wait, 1);
        // Le detenteur n'est retenu que pour le depassement du a l'attente.
        let holders = w.metrics().wait_exceeded_holders;
        assert_eq!(holders.iter().sum::<u64>(), 1);
    }

    /// Un depassement du travail seul est range selon ce que le fil a calcule ; sans
    /// horloge processeur, il n'est range nulle part.
    #[test]
    fn a_work_overrun_is_split_by_processor_time() {
        let mut w = TickWindow::new(DEFAULT_MAX_HOOK_NS);
        let max = Duration::from_nanos(DEFAULT_MAX_HOOK_NS);
        let wait = Duration::from_nanos(100);
        let duration = max * 4 + wait;
        for on_cpu in [Some(max * 4), Some(max * 2), Some(max), None] {
            w.record_waited_hook(HookKind::End, duration, wait, LockUse::Free, || on_cpu);
        }
        let m = w.metrics();
        assert_eq!(m.hook_budget_exceeded, 4);
        assert_eq!(m.work_overrun_on_cpu, 2);
        assert_eq!(m.work_overrun_off_cpu, 1);
    }

    /// Un depassement est attribue a son accroche, et la pire duree a la sienne :
    /// c'est ce qui separe un `tick_end` lent d'une pause du ramasse-miettes.
    #[test]
    fn exceedances_and_the_worst_duration_name_their_hook() {
        let mut w = TickWindow::new(DEFAULT_MAX_HOOK_NS);
        assert_eq!(w.metrics().worst_hook, None);

        w.record_hook(HookKind::Begin, Duration::from_nanos(10));
        assert_eq!(w.metrics().worst_hook, Some(HookKind::Begin));
        assert_eq!(w.metrics().worst_hook_ns, 10);

        w.record_hook(HookKind::End, Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 7));
        w.record_hook(HookKind::End, Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 3));
        w.record_hook(
            HookKind::Phase,
            Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 5),
        );
        w.record_hook(
            HookKind::Begin,
            Duration::from_nanos(DEFAULT_MAX_HOOK_NS + 1),
        );

        let m = w.metrics();
        assert_eq!(m.hook_budget_exceeded, 4);
        assert_eq!(m.hook_exceeded_begin, 1);
        assert_eq!(m.hook_exceeded_phase, 1);
        assert_eq!(m.hook_exceeded_end, 2);
        assert_eq!(m.worst_hook, Some(HookKind::End));
        assert_eq!(m.worst_hook_ns, DEFAULT_MAX_HOOK_NS + 7);

        w.record_hook(HookKind::Phase, Duration::from_nanos(1));
        assert_eq!(
            w.metrics().worst_hook,
            Some(HookKind::End),
            "une duree plus courte ne remplace pas la pire"
        );
    }

    #[test]
    fn the_window_records_the_side_and_the_tick_number() {
        let mut w = TickWindow::default();
        w.begin(1234, Side::Client, at(0));
        assert_eq!(w.tick(), 1234);
        assert_eq!(w.side(), Side::Client);
    }

    #[test]
    fn window_durations_accumulate() {
        let mut w = TickWindow::default();

        w.begin(1, Side::Server, at(0));
        w.end(at(10));
        w.begin(2, Side::Server, at(20));
        w.end(at(45));

        assert_eq!(w.metrics().last_window_ns, 25_000_000);
        assert_eq!(w.metrics().total_window_ns, 35_000_000);
    }
}
