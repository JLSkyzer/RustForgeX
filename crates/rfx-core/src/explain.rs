//! C-43 (premier pas) : le bloc `DECISION` de la fiche d'une unite (`/rfx why`).
//!
//! Cahier des charges : PARTIE 5.33, PARTIE 5.41. Decisions : ADR-063, ADR-066 a
//! ADR-068. Maturite : `STABLE` pour ce qui est assemble ici.
//!
//! Le risque (C-14), le verdict de compatibilite (C-33) et la decision (C-15) sont
//! calcules a la demande, a partir du descripteur et de la mesure de l'unite, et
//! expliques ; rien n'est applique (M3). Le verdict de C-33 lit les regles de
//! l'utilisateur (`[overrides]`), la reflexion et le transformateur concurrent (classe
//! racine declaree absente) ; les quarantaines ne sont pas encore branchees.

use rfx_decision::{
    assess, decide, verdict, Blast, CompatInputs, CompatVerdict, Decision, DecisionInputs,
    DetectedProperties, RiskAssessment, RiskInputs, RiskReason, Selector, UserRule, Verdict,
};
use rfx_model::{
    DecisionCard, DecisionStatus, Fingerprint, RejectedCard, RuntimeConfig, RuntimeMode, TopEntry,
    WorkDescriptor,
};

use crate::analysis::Descriptor;

/// Ce que le runtime apporte a une decision, en plus de l'unite.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// Mode du runtime.
    pub mode: RuntimeMode,
    /// Coeurs logiques de la machine (C-45).
    pub logical_cores: u16,
    /// Identite de l'unite (proprietaire, classe, methode), si elle est sondee.
    pub identity: Option<&'a WorkDescriptor>,
    /// Regles de l'utilisateur (`[overrides]`).
    pub user_rules: &'a [UserRule],
    /// La classe racine est visee par un autre transformateur, ou son bytecode final
    /// est inconnu (R-552).
    pub foreign_transformer: bool,
}

/// Les regles de `[overrides]` (PARTIE 28.2). Un selecteur mal forme est ignore : Java
/// l'a deja signale au chargement de la configuration.
#[must_use]
pub fn user_rules(config: &RuntimeConfig) -> Vec<UserRule> {
    [
        (&config.overrides_force_java, Verdict::ForceJava),
        (&config.overrides_disable, Verdict::Disable),
        (&config.overrides_force_serial, Verdict::ForceSerial),
    ]
    .into_iter()
    .flat_map(|(selectors, verdict)| {
        selectors.iter().filter_map(move |text| {
            Selector::parse(text).map(|selector| UserRule { verdict, selector })
        })
    })
    .collect()
}

/// Une probabilite en milliemes, pour le lecteur CBOR de Java qui ne lit pas les reels.
fn per_mille(probability: f32) -> u32 {
    if probability.is_nan() {
        return 1_000;
    }
    // Borne a [0, 1000] : la conversion est exacte.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let value = (probability.clamp(0.0, 1.0) * 1_000.0).round() as u32;
    value
}

fn blast_name(blast: Blast) -> &'static str {
    match blast {
        Blast::Task => "TASK",
        Blast::Workload => "WORKLOAD",
        Blast::Subsystem => "SUBSYSTEM",
        Blast::World => "WORLD",
    }
}

/// Risque, verdict et decision d'une unite : ce que la fiche explique et ce que les
/// metriques comptent, calcules une seule facon.
#[derive(Debug, Clone)]
pub struct Evaluation {
    /// Risque (C-14).
    pub risk: RiskAssessment,
    /// Verdict de compatibilite (C-33).
    pub compat: CompatVerdict,
    /// Decision (C-15).
    pub decision: Decision,
}

/// Bloc `DECISION` d'une unite decrite.
#[must_use]
pub fn decision_card(
    descriptor: &Descriptor,
    measured: Option<&TopEntry>,
    context: &Context<'_>,
) -> DecisionCard {
    let Evaluation {
        risk,
        compat,
        decision,
    } = evaluate(descriptor, measured, context);
    let mode = context.mode;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // borne a >= 0
    let gain = decision.expected_gain_ns.max(0.0).round() as u64;
    card_of(mode, gain, &risk, compat, &decision)
}

/// Evalue une unite decrite : risque, verdict, decision.
#[must_use]
pub fn evaluate(
    descriptor: &Descriptor,
    measured: Option<&TopEntry>,
    context: &Context<'_>,
) -> Evaluation {
    let d = descriptor;
    let (mode, logical_cores) = (context.mode, context.logical_cores);
    let risk = assess(&RiskInputs {
        flags: d.flags,
        reads: d.reads,
        writes: d.writes,
        side_effects: d.side_effects,
        locks: d.locks,
        thread: d.thread,
        determinism: d.determinism,
        truncated: d.deps.truncated,
        unresolved_calls: d.summary.unresolved_calls,
        confidence: d.confidence,
        compat_risk: None,
        rollbacks: 0,
        validation_mismatches: 0,
    });
    // Une unite sans identite connue ne peut etre visee par aucun selecteur. Sans
    // quarantaine, l'empreinte n'est pas lue.
    let unknown = WorkDescriptor::default();
    let fingerprint = Fingerprint::default();
    let compat = verdict(&CompatInputs {
        descriptor: context.identity.unwrap_or(&unknown),
        fingerprint: &fingerprint,
        user: if context.identity.is_some() {
            context.user_rules
        } else {
            &[]
        },
        quarantines: &[],
        detected: DetectedProperties {
            reflection: d.summary.reflection,
            foreign_transformer: context.foreign_transformer,
            ..DetectedProperties::default()
        },
        learned: None,
    });
    #[allow(clippy::cast_precision_loss)] // des comptes, loin de 2^52
    let (calls, p50) = measured.map_or((0.0, 0.0), |m| {
        (m.calls_per_tick_x100 as f64 / 100.0, m.cpu_ns_p50 as f64)
    });
    let decision = decide(&DecisionInputs {
        flags: d.flags,
        main_thread_required: d.thread.main_thread_required,
        risk: &risk,
        compat,
        mode,
        logical_cores: u32::from(logical_cores),
        calls_per_tick: calls,
        cpu_ns_p50: p50,
        measured_speedups: &[],
    });
    Evaluation {
        risk,
        compat,
        decision,
    }
}

/// Decompte des evaluations de toutes les unites decrites (`rfx.decision.*`,
/// `rfx.risk.*`, `rfx.compat.*`). Chaque tableau est indexe par l'ordre de declaration
/// de son enumeration.
#[must_use]
pub fn summarize(evaluations: impl IntoIterator<Item = Evaluation>) -> DecisionStatus {
    let mut status = DecisionStatus::default();
    for e in evaluations {
        count(&mut status, &e);
    }
    status
}

/// Ajoute une evaluation au decompte.
pub fn count(status: &mut DecisionStatus, e: &Evaluation) {
    status.evaluated += 1;
    status.strategies[e.decision.strategy as usize] += 1;
    for rejected in &e.decision.rejected {
        for reason in &rejected.reasons {
            status.rejected[*reason as usize] += 1;
        }
    }
    for reason in &e.risk.reasons {
        if let Some(i) = RiskReason::ALL.iter().position(|r| r == reason) {
            status.risk_rules[i] += 1;
        }
    }
    status.verdicts[e.compat.verdict as usize] += 1;
    status.blasts[e.risk.max_blast_radius as usize] += 1;
    let c = e.risk.correctness_risk;
    let bucket = CORRECTNESS_BOUNDS
        .iter()
        .position(|bound| c <= *bound)
        .unwrap_or(CORRECTNESS_BOUNDS.len() - 1);
    status.correctness[bucket] += 1;
}

/// Bornes hautes des tranches de risque de correction : celles des modes (0,05 ; 0,15 ;
/// 0,30), puis 0,70 et 1.
const CORRECTNESS_BOUNDS: [f32; 5] = [0.05, 0.15, 0.30, 0.70, 1.0];

fn card_of(
    mode: RuntimeMode,
    gain: u64,
    risk: &RiskAssessment,
    compat: CompatVerdict,
    decision: &Decision,
) -> DecisionCard {
    DecisionCard {
        mode: format!("{mode:?}"),
        strategy: decision.strategy.name().to_owned(),
        level: decision.level.number(),
        expected_gain_ns: gain,
        correctness_x1000: per_mille(risk.correctness_risk),
        stability_x1000: per_mille(risk.stability_risk),
        compat_x1000: per_mille(risk.compat_risk),
        data_x1000: per_mille(risk.data_risk),
        blast: blast_name(risk.max_blast_radius).to_owned(),
        max_level: risk.max_level().number(),
        risk_rules: risk.reasons.iter().map(|r| r.rule().to_owned()).collect(),
        compat_verdict: compat.verdict.name().to_owned(),
        compat_source: format!("{:?}", compat.source),
        rejected: decision
            .rejected
            .iter()
            .map(|r| RejectedCard {
                strategy: r.strategy.name().to_owned(),
                reasons: r
                    .reasons
                    .iter()
                    .map(|reason| format!("{reason:?}"))
                    .collect(),
            })
            .collect(),
        requires_validation: decision.requires_validation,
        reasons: rfx_decision::reasons::explain(&rfx_decision::reasons::Explained {
            mode,
            risk,
            compat,
            decision,
        })
        .iter()
        .map(reason_card)
        .collect(),
    }
}

/// Une raison de C-43, prete a traverser la frontiere.
fn reason_card(reason: &rfx_decision::reasons::Reason) -> rfx_model::ReasonCard {
    #[allow(clippy::cast_possible_truncation)] // borne par la saturation de `as`
    let weight = if reason.weight.is_finite() {
        reason.weight.round() as i64
    } else {
        0
    };
    rfx_model::ReasonCard {
        code: reason.code.id(),
        key: reason.code.key().to_owned(),
        subject: reason.subject.label(),
        weight,
        evidence: reason.evidence.name().to_owned(),
        blocking: reason.code.is_blocking(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probabilities_become_per_mille_bounded() {
        assert_eq!(per_mille(0.0), 0);
        assert_eq!(per_mille(0.1234), 123);
        assert_eq!(per_mille(1.0), 1_000);
        assert_eq!(per_mille(7.0), 1_000);
        assert_eq!(per_mille(-1.0), 0);
        assert_eq!(per_mille(f32::NAN), 1_000);
    }

    use crate::analysis::tests::{drive, fixtures, hierarchy, hot};
    use crate::analysis::{Analysis, StepState, MAX_ROUNDS};
    use rfx_analyzer::MethodRef;
    use rfx_model::{RuntimeConfig, Side, WorkId};

    /// Une unite pure et deterministe, sans mesure de speedup : `JAVA_ONLY`, et chaque
    /// genre candidat rejete l'est avec ses motifs (R-219, R-410).
    #[test]
    fn a_pure_unit_stays_java_only_without_a_measurement() {
        let classes = fixtures();
        let mut analysis = Analysis::new(&RuntimeConfig::default());
        let pure = WorkId(15);
        analysis.note(
            pure,
            MethodRef::new("fixtures/Chance", "pure", "(II)I"),
            Side::Server,
        );
        analysis.declare(hierarchy(&classes));
        assert_eq!(
            drive(&mut analysis, &[hot(pure)], &classes),
            StepState::Finished
        );
        let card = decision_card(
            analysis.descriptor(pure).unwrap(),
            None,
            &context(RuntimeMode::Balanced, None, &[]),
        );
        assert_eq!(card.strategy, "JAVA_ONLY");
        assert_eq!(card.level, 0);
        assert_eq!(card.expected_gain_ns, 0, "R-410 : aucun gain sans mesure");
        assert_eq!(card.mode, "Balanced");
        assert_eq!(card.compat_verdict, "ALLOW");
        assert!(!card.requires_validation);
        assert!(card.rejected.iter().all(|r| !r.reasons.is_empty()));
        assert!(card.correctness_x1000 < 1_000, "{card:?}");
        // C-43 : la chaine causale est remplie, chaque motif de rejet y figure, et
        // l'issue vient en dernier.
        let last = card.reasons.last().expect("des raisons (T-460)");
        assert_eq!((last.code, last.key.as_str()), (602, "java_only_fallback"));
        assert!(!last.blocking);
        for rejected in &card.rejected {
            assert!(card
                .reasons
                .iter()
                .any(|r| r.blocking && r.subject == rejected.strategy));
        }
        assert!(
            card.reasons
                .iter()
                .any(|r| r.key == "level_above_milestone" && r.evidence == "MILESTONE"),
            "{:?}",
            card.reasons
        );
        assert!(card.reasons.iter().any(|r| r.key == "risk_confidence"));

        // ADR-067 : une regle de [overrides] vise l'unite par son proprietaire ; sans
        // identite connue, aucune regle ne peut s'y appliquer.
        let config = RuntimeConfig {
            overrides_force_java: vec!["fixtures".to_owned(), "mal:forme".to_owned()],
            ..RuntimeConfig::default()
        };
        let rules = user_rules(&config);
        assert_eq!(rules.len(), 1, "le selecteur mal forme est ignore");
        let identity = WorkDescriptor {
            owner_id: "fixtures".to_owned(),
            class_internal_name: "fixtures/Chance".to_owned(),
            method_name: "pure".to_owned(),
            method_descriptor: "(II)I".to_owned(),
            ..WorkDescriptor::default()
        };
        let forced = decision_card(
            analysis.descriptor(pure).unwrap(),
            None,
            &context(RuntimeMode::Balanced, Some(&identity), &rules),
        );
        assert_eq!(forced.compat_verdict, "FORCE_JAVA");
        assert_eq!(forced.compat_source, "User");
        assert!(forced
            .rejected
            .iter()
            .any(|r| r.reasons.contains(&"CompatibilityRule".to_owned())));
        let anonymous = decision_card(
            analysis.descriptor(pure).unwrap(),
            None,
            &context(RuntimeMode::Balanced, None, &rules),
        );
        assert_eq!(anonymous.compat_verdict, "ALLOW");
    }

    fn context<'a>(
        mode: RuntimeMode,
        identity: Option<&'a WorkDescriptor>,
        user_rules: &'a [UserRule],
    ) -> Context<'a> {
        Context {
            mode,
            logical_cores: 8,
            identity,
            user_rules,
            foreign_transformer: false,
        }
    }

    /// R-552 : une racine dont la classe est declaree absente (cible d'un autre
    /// transformateur, ou bytecode final inconnu) impose `FORCE_SERIAL`, source
    /// detectee ; une racine fournie ne l'impose pas.
    #[test]
    fn a_root_class_declared_absent_forces_serial() {
        let classes = fixtures();
        let mut analysis = Analysis::new(&RuntimeConfig::default());
        let pure = WorkId(15);
        analysis.note(
            pure,
            MethodRef::new("fixtures/Chance", "pure", "(II)I"),
            Side::Server,
        );
        analysis.declare(hierarchy(&classes));
        drive(&mut analysis, &[hot(pure)], &classes);
        assert!(!analysis.root_bytecode_unknown(pure), "classe fournie");
        assert!(
            !analysis.root_bytecode_unknown(WorkId(99)),
            "unite inconnue"
        );

        analysis.provide("fixtures/Chance", None);
        assert!(analysis.root_bytecode_unknown(pure));
        let card = decision_card(
            analysis.descriptor(pure).unwrap(),
            None,
            &Context {
                foreign_transformer: analysis.root_bytecode_unknown(pure),
                ..context(RuntimeMode::Balanced, None, &[])
            },
        );
        assert_eq!(card.compat_verdict, "FORCE_SERIAL");
        assert_eq!(card.compat_source, "Detected");
    }

    /// Une unite dont l'analyse a epuise son budget est `UNKNOWN` : risque de
    /// correction maximal, R1 nomme, blast radius monde.
    #[test]
    fn an_unknown_unit_has_the_maximal_risk() {
        let classes = fixtures();
        let mut analysis = Analysis::new(&RuntimeConfig::default());
        let id = WorkId(7);
        analysis.note(
            id,
            MethodRef::new("fixtures/Calls", "vehicle", "(Lfixtures/Vehicle;)I"),
            Side::Common,
        );
        analysis.declare(hierarchy(&classes));
        for _ in 0..MAX_ROUNDS {
            analysis.step(&[hot(id)]);
        }
        let card = decision_card(
            analysis.descriptor(id).unwrap(),
            None,
            &context(RuntimeMode::Safe, None, &[]),
        );
        assert_eq!(card.strategy, "JAVA_ONLY");
        assert_eq!(card.correctness_x1000, 1_000);
        assert!(card.risk_rules.contains(&"R1".to_owned()), "{card:?}");
        assert_eq!(card.blast, "WORLD");
        assert_eq!(card.max_level, 2);
        assert!(card
            .rejected
            .iter()
            .any(|r| r.reasons.contains(&"InsufficientConfidence".to_owned())));
    }
}
