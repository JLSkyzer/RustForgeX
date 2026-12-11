//! C-25 Shadow Execution, cote Rust : le gouverneur qui autorise, borne et coupe.
//!
//! Cahier des charges : PARTIE 5.25 (C-25), R-500, R-501, T-340 a T-342. Decision :
//! ADR-080. Maturite : `STABLE` ; aucune execution fantome ne tourne encore en jeu.
//!
//! Une execution fantome fait tourner une strategie candidate sans aucun effet, pour que
//! C-24 compare son resultat a celui de Java. Ce module ne l'execute pas : il decide si elle a
//! le droit d'avoir lieu ([`ShadowGovernor::admit`]), compte ce qu'elle coute, la coupe quand
//! le jeu souffre, et jette son buffer de commandes **dans tous les cas**
//! ([`ShadowGovernor::finish_run`]).

use crate::buffer::{BufferError, BufferState, CommandBuffer, DiscardReason};

/// Ticks d'une fenetre de budget CPU.
pub const WINDOW_TICKS: u64 = 100;

/// Ticks calmes consecutifs avant de rouvrir apres une surcharge.
pub const CALM_TICKS: u64 = 20;

/// Ticks avec et sans execution fantome exiges avant que le garde-fou juge (R-500).
pub const WATCHDOG_MIN_TICKS: u64 = 200;

/// Reglages (PARTIE 5.25 ; `shadow.max_cpu_pct`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowConfig {
    /// Part d'un coeur que les executions fantomes peuvent consommer, en pour cent.
    pub max_cpu_pct: f64,
    /// Part du budget de tick au-dela de laquelle tout est coupe (0,9 : 90 %).
    pub overload_ratio: f64,
    /// Hausse moyenne du MSPT toleree avant que le garde-fou coupe, en pour cent (R-500).
    pub max_mspt_growth_pct: f64,
    /// Part du cout du workload que la capture des entrees peut coûter, en pour cent (R-501).
    pub max_snapshot_cost_pct: f64,
}

impl Default for ShadowConfig {
    fn default() -> Self {
        Self {
            max_cpu_pct: 5.0,
            overload_ratio: 0.9,
            max_mspt_growth_pct: 1.0,
            max_snapshot_cost_pct: 20.0,
        }
    }
}

/// Ce qu'une execution fantome demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowRequest {
    /// Le workload est pur : aucune lecture ni ecriture de l'etat du jeu.
    pub pure: bool,
    /// Les entrees sont un snapshot isole (C-19).
    pub on_isolated_snapshot: bool,
    /// Cout de capture des entrees, en nanosecondes.
    pub snapshot_cost_ns: u64,
    /// Cout du workload sur le chemin Java, en nanosecondes.
    pub workload_cost_ns: u64,
}

/// Pourquoi une execution fantome est refusee (`rfx.shadow.refused{reason}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShadowRefusal {
    /// Ni pur, ni sur un snapshot isole : la prudence refuse.
    NotIsolated,
    /// Le garde-fou a mesure une hausse de MSPT au-dela de la tolerance (R-500).
    WatchdogTripped,
    /// Le MSPT depasse 90 % du budget de tick : le jeu passe avant (PARTIE 5.25).
    Overloaded,
    /// La capture des entrees coute plus de 20 % du workload (R-501).
    SnapshotTooCostly,
    /// Le budget CPU de la fenetre est consomme.
    CpuBudget,
}

impl ShadowRefusal {
    /// Nombre de motifs.
    pub const COUNT: usize = 5;

    const fn index(self) -> usize {
        match self {
            Self::NotIsolated => 0,
            Self::WatchdogTripped => 1,
            Self::Overloaded => 2,
            Self::SnapshotTooCostly => 3,
            Self::CpuBudget => 4,
        }
    }
}

/// Fin d'une execution fantome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowOutcome {
    /// Terminee ; C-24 a compare, la conformite est dans `matched`.
    Completed {
        /// Le resultat fantome est identique a celui de Java.
        matched: bool,
    },
    /// Delai depasse : annulee sans consequence.
    Cancelled,
}

/// Compteurs de C-25 (`rfx.shadow.*`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ShadowStats {
    /// Executions fantomes terminees ou annulees.
    pub runs: u64,
    /// Executions annulees pour delai.
    pub cancelled: u64,
    /// Executions dont le resultat differe de Java.
    pub mismatch: u64,
    /// Refus, par motif.
    pub refused: [u64; ShadowRefusal::COUNT],
    /// Buffers fantomes que le gouverneur n'a pas pu jeter : une violation de T-340.
    pub discard_failures: u64,
}

/// Le gouverneur de l'execution fantome.
#[derive(Debug)]
pub struct ShadowGovernor {
    config: ShadowConfig,
    stats: ShadowStats,
    /// CPU fantome consomme dans la fenetre courante.
    window_cpu_ns: u64,
    window_ticks: u64,
    /// Part du dernier tour de fenetre, pour `rfx.shadow.cpu_pct`.
    last_cpu_pct: f64,
    tick_budget_ns: u64,
    overloaded: bool,
    calm: u64,
    ran_this_tick: bool,
    with_shadow: Sum,
    without_shadow: Sum,
    tripped: bool,
}

#[derive(Debug, Default, Clone, Copy)]
struct Sum {
    ticks: u64,
    mspt_ns: u128,
}

impl Sum {
    fn add(&mut self, mspt_ns: u64) {
        self.ticks += 1;
        self.mspt_ns += u128::from(mspt_ns);
    }

    #[allow(clippy::cast_precision_loss)]
    fn mean(self) -> f64 {
        self.mspt_ns as f64 / self.ticks.max(1) as f64
    }
}

impl ShadowGovernor {
    /// Gouverneur avec ces reglages ; `tick_budget_ns` est le budget d'un tick (50 ms).
    #[must_use]
    pub fn new(config: ShadowConfig, tick_budget_ns: u64) -> Self {
        Self {
            config,
            stats: ShadowStats::default(),
            window_cpu_ns: 0,
            window_ticks: 0,
            last_cpu_pct: 0.0,
            tick_budget_ns,
            overloaded: false,
            calm: 0,
            ran_this_tick: false,
            with_shadow: Sum::default(),
            without_shadow: Sum::default(),
            tripped: false,
        }
    }

    /// Compteurs cumules.
    #[must_use]
    pub fn stats(&self) -> &ShadowStats {
        &self.stats
    }

    /// Part d'un coeur consommee au dernier tour de fenetre, en pour cent.
    #[must_use]
    pub fn cpu_pct(&self) -> f64 {
        self.last_cpu_pct
    }

    /// `true` si le MSPT depasse le seuil de surcharge et que rien n'est encore rouvert.
    #[must_use]
    pub fn is_overloaded(&self) -> bool {
        self.overloaded
    }

    /// `true` si le garde-fou de R-500 a coupe l'execution fantome.
    #[must_use]
    pub fn is_tripped(&self) -> bool {
        self.tripped
    }

    /// Rearme le garde-fou (apres une correction, jamais automatiquement).
    pub fn reset_watchdog(&mut self) {
        self.tripped = false;
        self.with_shadow = Sum::default();
        self.without_shadow = Sum::default();
    }

    #[allow(clippy::cast_precision_loss)]
    fn window_budget_ns(&self) -> f64 {
        self.config.max_cpu_pct / 100.0 * WINDOW_TICKS as f64 * self.tick_budget_ns as f64
    }

    /// Decide si une execution fantome peut avoir lieu. L'ordre des verifications est fixe.
    ///
    /// # Errors
    ///
    /// Un [`ShadowRefusal`] : le workload suit alors son chemin Java seul, comme avant.
    #[allow(clippy::cast_precision_loss)]
    pub fn admit(&mut self, request: ShadowRequest) -> Result<(), ShadowRefusal> {
        let verdict = self.verdict(request);
        match verdict {
            Ok(()) => {
                self.ran_this_tick = true;
                Ok(())
            }
            Err(reason) => {
                self.stats.refused[reason.index()] += 1;
                Err(reason)
            }
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn verdict(&self, request: ShadowRequest) -> Result<(), ShadowRefusal> {
        if !request.pure && !request.on_isolated_snapshot {
            return Err(ShadowRefusal::NotIsolated);
        }
        if self.tripped {
            return Err(ShadowRefusal::WatchdogTripped);
        }
        if self.overloaded {
            return Err(ShadowRefusal::Overloaded);
        }
        let snapshot_share = request.snapshot_cost_ns as f64 * 100.0;
        if snapshot_share > request.workload_cost_ns as f64 * self.config.max_snapshot_cost_pct {
            return Err(ShadowRefusal::SnapshotTooCostly);
        }
        if self.window_cpu_ns as f64 >= self.window_budget_ns() {
            return Err(ShadowRefusal::CpuBudget);
        }
        Ok(())
    }

    /// Termine une execution fantome : compte son cout et **jette son buffer**, quel que soit
    /// son etat ou son resultat (T-340). Un buffer qui ne peut pas etre jete (deja applique)
    /// est une violation comptee et rendue.
    ///
    /// # Errors
    ///
    /// [`BufferError::InvalidTransition`] si le buffer fantome etait deja applique.
    pub fn finish_run(
        &mut self,
        buffer: &mut CommandBuffer,
        cpu_ns: u64,
        outcome: ShadowOutcome,
    ) -> Result<(), BufferError> {
        self.window_cpu_ns = self.window_cpu_ns.saturating_add(cpu_ns);
        self.stats.runs += 1;
        match outcome {
            ShadowOutcome::Cancelled => self.stats.cancelled += 1,
            ShadowOutcome::Completed { matched: false } => self.stats.mismatch += 1,
            ShadowOutcome::Completed { matched: true } => {}
        }
        // Deja jete (borne de commandes, R-462) : rien n'a ete applique, ce n'est pas une
        // violation, et le motif d'origine reste.
        let discarded = match buffer.state() {
            BufferState::Discarded(_) => Ok(()),
            _ => buffer.discard(DiscardReason::Shadow),
        };
        if discarded.is_err() {
            self.stats.discard_failures += 1;
        }
        discarded
    }

    /// Cloture d'un tick de duree `mspt_ns` : fait tourner la fenetre, ouvre ou ferme sur la
    /// surcharge, et nourrit le garde-fou de R-500.
    #[allow(clippy::cast_precision_loss)]
    pub fn end_tick(&mut self, mspt_ns: u64) {
        self.window_ticks += 1;
        if self.window_ticks >= WINDOW_TICKS {
            self.last_cpu_pct = self.window_cpu_ns as f64 * 100.0
                / (WINDOW_TICKS as f64 * self.tick_budget_ns as f64);
            self.window_cpu_ns = 0;
            self.window_ticks = 0;
        }
        if mspt_ns as f64 > self.tick_budget_ns as f64 * self.config.overload_ratio {
            self.overloaded = true;
            self.calm = 0;
        } else if self.overloaded {
            self.calm += 1;
            if self.calm >= CALM_TICKS {
                self.overloaded = false;
            }
        }
        if self.ran_this_tick {
            self.with_shadow.add(mspt_ns);
        } else {
            self.without_shadow.add(mspt_ns);
        }
        self.ran_this_tick = false;
        if self.with_shadow.ticks >= WATCHDOG_MIN_TICKS
            && self.without_shadow.ticks >= WATCHDOG_MIN_TICKS
            && self.with_shadow.mean()
                > self.without_shadow.mean() * (1.0 + self.config.max_mspt_growth_pct / 100.0)
        {
            self.tripped = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use rfx_model::{BlockPos, BlockStateId, Command, DimId, Region, WorkId};

    use super::*;
    use crate::buffer::{OrderKey, DEFAULT_MAX_COMMANDS};
    use crate::commit::{commit, Applicator, ApplyError, DEFAULT_MAX_NS};
    use crate::conflict::{EpochTable, DEFAULT_MAX_CHECKS};
    use crate::Epoch;

    const BUDGET: u64 = 50_000_000;

    /// Applicateur qui compte les commandes appliquees.
    struct Sink(u32);

    impl Applicator for Sink {
        type Undo = ();
        fn is_loaded(&self, _: Region) -> bool {
            true
        }
        fn validate(&self, _: &Command, _: &CommandBuffer) -> bool {
            true
        }
        fn compensable(&self, _: &Command) -> bool {
            true
        }
        fn apply(&mut self, _: &Command, _: &CommandBuffer) -> Result<Option<()>, ApplyError> {
            self.0 += 1;
            Ok(None)
        }
        fn compensate(&mut self, (): ()) -> bool {
            true
        }
        fn drain_external_writes(&mut self) -> Vec<Region> {
            Vec::new()
        }
    }

    fn governor() -> ShadowGovernor {
        ShadowGovernor::new(ShadowConfig::default(), BUDGET)
    }

    fn pure_request() -> ShadowRequest {
        ShadowRequest {
            pure: true,
            on_isolated_snapshot: false,
            snapshot_cost_ns: 0,
            workload_cost_ns: 1_000_000,
        }
    }

    fn buffer() -> CommandBuffer {
        CommandBuffer::open(
            1,
            WorkId(1),
            Epoch(1),
            OrderKey {
                priority: 0,
                key: 1,
                index: 0,
            },
            DEFAULT_MAX_COMMANDS,
        )
    }

    fn set_block() -> Command {
        Command::SetBlock {
            dim: DimId(0),
            pos: BlockPos { x: 0, y: 0, z: 0 },
            state: BlockStateId(1),
            flags: 0,
        }
    }

    /// T-340 : quel que soit l'etat du buffer ou le resultat, il est jete, et il porte le
    /// motif `Shadow`. Rien n'en sort pour le commit.
    #[test]
    fn t340_the_shadow_buffer_is_always_discarded() {
        for outcome in [
            ShadowOutcome::Completed { matched: true },
            ShadowOutcome::Completed { matched: false },
            ShadowOutcome::Cancelled,
        ] {
            for step in 0..3 {
                let mut governor = governor();
                let mut buf = buffer();
                buf.push(set_block()).expect("ajoute");
                if step >= 1 {
                    buf.seal().expect("scelle");
                }
                if step >= 2 {
                    buf.mark_validated().expect("valide");
                }
                governor.finish_run(&mut buf, 1_000, outcome).expect("jete");
                assert_eq!(
                    buf.state(),
                    BufferState::Discarded(DiscardReason::Shadow),
                    "{outcome:?} etape {step}"
                );
            }
        }
    }

    /// T-340, INV-03 : un buffer fantome scelle, ramasse avant `finish_run`, n'atteint
    /// jamais le monde.
    #[test]
    fn t340_a_sealed_shadow_buffer_cannot_be_committed() {
        let mut buf = CommandBuffer::open_shadow(
            1,
            WorkId(1),
            Epoch(0),
            OrderKey {
                priority: 0,
                key: 1,
                index: 0,
            },
            DEFAULT_MAX_COMMANDS,
        );
        buf.push(set_block()).expect("ajoute");
        buf.seal().expect("scelle");
        let mut world = Sink(0);
        let report = commit(
            std::slice::from_mut(&mut buf),
            &mut EpochTable::new(),
            &mut world,
            &mut || 0,
            DEFAULT_MAX_NS,
            DEFAULT_MAX_CHECKS,
        );
        assert_eq!(world.0, 0, "aucun effet");
        assert!(report.outcomes.is_empty());
        assert_eq!(buf.mark_validated(), Err(BufferError::InvalidTransition));
        governor()
            .finish_run(&mut buf, 1, ShadowOutcome::Completed { matched: true })
            .expect("jete");
        assert_eq!(buf.state(), BufferState::Discarded(DiscardReason::Shadow));
    }

    /// T-340 (suite) : un buffer deja applique est une violation, comptee et rendue, et il
    /// n'est pas defait.
    #[test]
    fn an_applied_shadow_buffer_is_reported_not_hidden() {
        let mut governor = governor();
        let mut buf = buffer();
        buf.seal().expect("scelle");
        buf.mark_validated().expect("valide");
        buf.mark_applied().expect("applique");
        let outcome = ShadowOutcome::Completed { matched: true };
        assert_eq!(
            governor.finish_run(&mut buf, 1, outcome),
            Err(BufferError::InvalidTransition)
        );
        assert_eq!(governor.stats().discard_failures, 1);
        assert_eq!(buf.state(), BufferState::Applied);
    }

    /// R-462, T-340 : un buffer fantome deja jete (borne de commandes depassee) n'a rien
    /// applique ; ce n'est pas une violation, et il garde son motif.
    #[test]
    fn a_shadow_buffer_already_discarded_is_not_a_violation() {
        let mut governor = governor();
        let mut buf = CommandBuffer::open_shadow(
            1,
            WorkId(1),
            Epoch(0),
            OrderKey {
                priority: 0,
                key: 1,
                index: 0,
            },
            1,
        );
        buf.push(set_block()).expect("ajoute");
        assert_eq!(buf.push(set_block()), Err(BufferError::BudgetExceeded));
        let outcome = ShadowOutcome::Completed { matched: true };
        assert_eq!(governor.finish_run(&mut buf, 1, outcome), Ok(()));
        assert_eq!(governor.stats().discard_failures, 0);
        assert_eq!(
            buf.state(),
            BufferState::Discarded(DiscardReason::BudgetExceeded)
        );
    }

    #[test]
    fn only_a_pure_workload_or_an_isolated_snapshot_may_shadow() {
        let mut governor = governor();
        let neither = ShadowRequest {
            pure: false,
            on_isolated_snapshot: false,
            ..pure_request()
        };
        assert_eq!(governor.admit(neither), Err(ShadowRefusal::NotIsolated));
        let isolated = ShadowRequest {
            pure: false,
            on_isolated_snapshot: true,
            ..pure_request()
        };
        assert_eq!(governor.admit(isolated), Ok(()));
        assert_eq!(governor.admit(pure_request()), Ok(()));
    }

    /// R-501 : la capture ne doit pas doubler le cout du chemin Java ; au-dela de 20 %, refus.
    #[test]
    fn a_costly_capture_is_refused() {
        let mut governor = governor();
        let at = |snapshot_cost_ns| ShadowRequest {
            snapshot_cost_ns,
            workload_cost_ns: 1_000,
            ..pure_request()
        };
        assert_eq!(governor.admit(at(200)), Ok(()), "pile 20 %");
        assert_eq!(
            governor.admit(at(201)),
            Err(ShadowRefusal::SnapshotTooCostly)
        );
    }

    /// T-341 : 5 % d'un coeur sur 100 ticks de 50 ms = 250 ms de CPU par fenetre. Le budget
    /// se consomme, ferme l'acces, puis se renouvelle a la fenetre suivante.
    #[test]
    fn t341_the_cpu_budget_is_respected_and_renewed() {
        let mut governor = governor();
        let mut buf = buffer();
        let done = ShadowOutcome::Completed { matched: true };
        assert_eq!(governor.admit(pure_request()), Ok(()));
        governor
            .finish_run(&mut buf, 249_999_999, done)
            .expect("jete");
        assert_eq!(governor.admit(pure_request()), Ok(()), "il reste 1 ns");
        let mut second = buffer();
        governor.finish_run(&mut second, 1, done).expect("jete");
        assert_eq!(
            governor.admit(pure_request()),
            Err(ShadowRefusal::CpuBudget)
        );
        for _ in 0..WINDOW_TICKS {
            governor.end_tick(1_000_000);
        }
        assert!(
            (governor.cpu_pct() - 5.0).abs() < 1e-6,
            "{}",
            governor.cpu_pct()
        );
        assert_eq!(governor.admit(pure_request()), Ok(()), "fenetre renouvelee");
        assert_eq!(
            governor.stats().refused[ShadowRefusal::CpuBudget.index()],
            1
        );
    }

    /// T-342 : au-dela de 90 % du budget de tick, plus rien ne part ; la reouverture exige
    /// vingt ticks calmes de suite, et un tick lent les remet a zero.
    #[test]
    fn t342_shadowing_stops_under_load_and_reopens_after_calm() {
        let mut governor = governor();
        governor.end_tick(45_000_001);
        assert!(governor.is_overloaded());
        assert_eq!(
            governor.admit(pure_request()),
            Err(ShadowRefusal::Overloaded)
        );
        for _ in 0..CALM_TICKS - 1 {
            governor.end_tick(10_000_000);
        }
        assert!(
            governor.is_overloaded(),
            "dix-neuf ticks calmes ne suffisent pas"
        );
        governor.end_tick(46_000_000);
        for _ in 0..CALM_TICKS - 1 {
            governor.end_tick(10_000_000);
        }
        assert!(
            governor.is_overloaded(),
            "un tick lent remet le compte a zero"
        );
        governor.end_tick(10_000_000);
        assert!(!governor.is_overloaded());
        assert_eq!(governor.admit(pure_request()), Ok(()));
        // Pile 90 % : pas de surcharge.
        let mut calm = ShadowGovernor::new(ShadowConfig::default(), BUDGET);
        calm.end_tick(45_000_000);
        assert!(!calm.is_overloaded());
    }

    /// R-500 : si les ticks avec execution fantome sont plus lents de plus de 1 % en moyenne
    /// que les autres, le garde-fou coupe, et ne rouvre que sur ordre.
    #[test]
    fn the_watchdog_cuts_a_shadow_that_slows_the_game() {
        let mut governor = governor();
        for _ in 0..WATCHDOG_MIN_TICKS {
            governor.end_tick(10_000_000);
            assert_eq!(governor.admit(pure_request()), Ok(()));
            governor.end_tick(10_100_001); // +1,00001 % : juste au-dessus
        }
        assert!(governor.is_tripped());
        assert_eq!(
            governor.admit(pure_request()),
            Err(ShadowRefusal::WatchdogTripped)
        );
        governor.reset_watchdog();
        assert_eq!(governor.admit(pure_request()), Ok(()));
    }

    #[test]
    fn the_watchdog_stays_quiet_within_tolerance_and_before_enough_ticks() {
        let mut governor = governor();
        for _ in 0..WATCHDOG_MIN_TICKS {
            governor.end_tick(10_000_000);
            governor.admit(pure_request()).expect("admis");
            governor.end_tick(10_100_000); // +1 % pile
        }
        assert!(!governor.is_tripped());
        // Trop peu de ticks pour juger, meme avec une grosse hausse.
        let mut early = ShadowGovernor::new(ShadowConfig::default(), BUDGET);
        for _ in 0..WATCHDOG_MIN_TICKS - 1 {
            early.end_tick(10_000_000);
            early.admit(pure_request()).expect("admis");
            early.end_tick(40_000_000);
        }
        assert!(!early.is_tripped());
    }

    #[test]
    fn runs_cancellations_and_mismatches_are_counted() {
        let mut governor = governor();
        for outcome in [
            ShadowOutcome::Completed { matched: true },
            ShadowOutcome::Completed { matched: false },
            ShadowOutcome::Cancelled,
            ShadowOutcome::Cancelled,
        ] {
            governor
                .finish_run(&mut buffer(), 10, outcome)
                .expect("jete");
        }
        assert_eq!(governor.stats().runs, 4);
        assert_eq!(governor.stats().cancelled, 2);
        assert_eq!(governor.stats().mismatch, 1);
    }
}
