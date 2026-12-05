package dev.rustforgex.telemetry;

import java.util.List;
import java.util.Map;

/**
 * C-34 : relevé des métriques du runtime, en local et rien qu'en local.
 *
 * <p>Cahier des charges : PARTIE 5.32. Exigences : R-560, R-561, R-562.
 * Tests : T-400 à T-402. Maturité : {@code STABLE}.
 *
 * <h2>Rien ne sort de la machine</h2>
 *
 * <p>R-560 : aucune télémétrie externe, aucune requête réseau sortante. Ce n'est pas une
 * promesse tenue par la discipline mais par l'absence de code : rien dans RUSTFORGE-X
 * n'ouvre de socket, et T-400 le vérifie en relisant les sources plutôt qu'en faisant
 * confiance à cette phrase.
 *
 * <h2>Ce que le relevé ne fait pas</h2>
 *
 * <p>Il n'appelle rien : il met en forme un statut déjà lu. C'est ce qui garantit
 * R-561 — un relevé qui déclencherait un appel natif ou une lecture de fichier ne
 * pourrait pas tenir sous 0,2 % du MSPT, et surtout ne serait pas prévisible.
 *
 * <p>Une valeur que la source n'a pas mesurée n'est pas relevée du tout. Un zéro à la
 * place d'une mesure absente est indiscernable d'un zéro mesuré (R-660).
 */
public final class Telemetry {

    private Telemetry() {
        throw new AssertionError("classe utilitaire, non instanciable");
    }

    /**
     * Relève les métriques à partir d'un état déjà lu.
     *
     * @param nativeStatus statut natif décodé, ou {@code null} s'il est indisponible
     * @param instrumentation vue de C-04, ou {@code null}
     * @param discovery inventaire de C-41, ou {@code null}
     * @param events table de distribution de C-06, ou {@code null}
     * @return le recueil, jamais {@code null}
     */
    public static MetricSet collect(
            Map<String, Object> nativeStatus,
            InstrumentationCounts instrumentation,
            DiscoveryCounts discovery,
            EventCounts events) {
        return collect(nativeStatus, instrumentation, discovery, events, null);
    }

    /**
     * Relève les métriques, échantillonnage de piles compris.
     *
     * @param nativeStatus statut natif décodé, ou {@code null} s'il est indisponible
     * @param instrumentation vue de C-04, ou {@code null}
     * @param discovery inventaire de C-41, ou {@code null}
     * @param events table de distribution de C-06, ou {@code null}
     * @param sampling compteurs de C-05, ou {@code null} si l'échantillonneur dort
     * @return le recueil, jamais {@code null}
     */
    public static MetricSet collect(
            Map<String, Object> nativeStatus,
            InstrumentationCounts instrumentation,
            DiscoveryCounts discovery,
            EventCounts events,
            SamplingCounts sampling) {
        return collect(nativeStatus, instrumentation, discovery, events, sampling, List.of());
    }

    /**
     * Relève les métriques, accroches comprises.
     *
     * @param nativeStatus statut natif décodé, ou {@code null} s'il est indisponible
     * @param instrumentation vue de C-04, ou {@code null}
     * @param discovery inventaire de C-41, ou {@code null}
     * @param events table de distribution de C-06, ou {@code null}
     * @param sampling compteurs de C-05, ou {@code null} si l'échantillonneur dort
     * @param hooks compteurs des gardes d'accroche de C-01, jamais {@code null}
     * @return le recueil, jamais {@code null}
     */
    public static MetricSet collect(
            Map<String, Object> nativeStatus,
            InstrumentationCounts instrumentation,
            DiscoveryCounts discovery,
            EventCounts events,
            SamplingCounts sampling,
            List<HookCounts> hooks) {
        return collect(nativeStatus, instrumentation, discovery, events, sampling, hooks,
                List.of());
    }

    /**
     * Relève les métriques, accroches et caches compris.
     *
     * @param nativeStatus statut natif décodé, ou {@code null} s'il est indisponible
     * @param instrumentation vue de C-04, ou {@code null}
     * @param discovery inventaire de C-41, ou {@code null}
     * @param events table de distribution de C-06, ou {@code null}
     * @param sampling compteurs de C-05, ou {@code null} si l'échantillonneur dort
     * @param hooks compteurs des gardes d'accroche de C-01, jamais {@code null}
     * @param caches compteurs des caches tenus côté Java (C-32), jamais {@code null}
     * @return le recueil, jamais {@code null}
     */
    public static MetricSet collect(
            Map<String, Object> nativeStatus,
            InstrumentationCounts instrumentation,
            DiscoveryCounts discovery,
            EventCounts events,
            SamplingCounts sampling,
            List<HookCounts> hooks,
            List<CacheCounts> caches) {
        return collect(nativeStatus, instrumentation, discovery, events, sampling, hooks,
                caches, null);
    }

    /**
     * Relève les métriques, échecs tenus côté Java compris.
     *
     * @param nativeStatus statut natif décodé, ou {@code null} s'il est indisponible
     * @param instrumentation vue de C-04, ou {@code null}
     * @param discovery inventaire de C-41, ou {@code null}
     * @param events table de distribution de C-06, ou {@code null}
     * @param sampling compteurs de C-05, ou {@code null} si l'échantillonneur dort
     * @param hooks compteurs des gardes d'accroche de C-01, jamais {@code null}
     * @param caches compteurs des caches tenus côté Java (C-32), jamais {@code null}
     * @param failures échecs comptés côté Java, ou {@code null}
     * @return le recueil, jamais {@code null}
     */
    public static MetricSet collect(
            Map<String, Object> nativeStatus,
            InstrumentationCounts instrumentation,
            DiscoveryCounts discovery,
            EventCounts events,
            SamplingCounts sampling,
            List<HookCounts> hooks,
            List<CacheCounts> caches,
            FailureCounts failures) {
        MetricSet set = new MetricSet();
        appendTick(set, mapOf(nativeStatus, "tick"));
        appendProbes(set, mapOf(nativeStatus, "probes"));
        appendProfiler(set, mapOf(nativeStatus, "profiler"));
        appendScheduler(set, mapOf(nativeStatus, "scheduler"));
        appendDb(set, mapOf(nativeStatus, "db"));
        appendCallGraph(set, mapOf(nativeStatus, "analysis"));
        appendDecision(set, mapOf(nativeStatus, "decision"));
        appendInstrumentation(set, instrumentation);
        appendDiscovery(set, discovery);
        appendEvents(set, events);
        appendSampling(set, sampling);
        appendHooks(set, hooks);
        appendCaches(set, caches);
        appendFailures(set, failures);
        return set;
    }

    /**
     * Échecs que seul le côté Java voit.
     *
     * @param probesRefused méthodes laissées sans sonde, plafond d'unités atteint
     * @param registrationFailures enregistrements de sonde en échec
     * @param recordFailures enregistrements de mesure qui n'ont pas pu être écrits
     * @param tickCallsRejected appels du cycle de tick refusés
     * @param statusUnreadable statuts natifs restés illisibles
     * @param samplingFailures prélèvements de pile qui ont levé
     */
    public record FailureCounts(long probesRefused, long registrationFailures,
            long recordFailures, long tickCallsRejected, long statusUnreadable,
            long samplingFailures) {
    }

    private static void appendFailures(MetricSet set, FailureCounts counts) {
        if (counts == null) {
            return;
        }
        set.add(Metric.counter("rfx.instr.probes_refused", counts.probesRefused(),
                "Méthodes laissées sans sonde, le plafond d'unités suivies étant atteint."));
        set.add(Metric.counter("rfx.instr.registration_failures",
                counts.registrationFailures(),
                "Enregistrements de sonde en échec ; la méthode reste sans sonde."));
        set.add(Metric.counter("rfx.probes.record_failures", counts.recordFailures(),
                "Enregistrements de mesure qui n'ont pas pu être écrits, côté Java."));
        set.add(Metric.counter("rfx.tick.rejected_calls", counts.tickCallsRejected(),
                "Appels du cycle de tick refusés, hors du fil autoritatif ou hors séquence."));
        set.add(Metric.counter("rfx.status.unreadable", counts.statusUnreadable(),
                "Statuts natifs illisibles : ce qui en dépend manque dans ces relevés."));
        set.add(Metric.counter("rfx.profiler.sampling_failures", counts.samplingFailures(),
                "Prélèvements de pile en échec ; cinq de suite arrêtent l'échantillonnage."));
    }

    /**
     * Compteurs d'un cache tenu côté Java (C-32).
     *
     * <p>Le nom devient une étiquette de série : il est fixé par le code, jamais par une
     * donnée d'exécution (T-402).
     *
     * @param cache nom du cache
     * @param hits consultations qui ont servi
     * @param misses consultations qui n'ont rien donné
     * @param corrupt contenus trouvés abîmés (R-542)
     * @param bytes taille sur disque de ce qui sert ou vient d'être écrit, ou 0
     */
    public record CacheCounts(String cache, long hits, long misses, long corrupt, long bytes) {
    }

    /** Rien tant qu'un cache n'a pas été consulté. */
    private static void appendCaches(MetricSet set, List<CacheCounts> caches) {
        for (CacheCounts counts : caches) {
            if (counts.hits() + counts.misses() == 0) {
                continue;
            }
            String label = "{cache=" + counts.cache() + "}";
            set.add(Metric.counter("rfx.cache.hits" + label, counts.hits(),
                    "Consultations d'un cache qui ont servi."));
            set.add(Metric.counter("rfx.cache.misses" + label, counts.misses(),
                    "Consultations d'un cache qui n'ont rien donné."));
            set.add(Metric.counter("rfx.cache.corrupt" + label, counts.corrupt(),
                    "Contenus de cache trouvés abîmés, effacés (R-542)."));
            set.addIfMeasured(counts.bytes() > 0, () -> Metric.gauge("rfx.cache.bytes" + label,
                    counts.bytes(), "octets", "Taille sur disque de ce que le cache tient."));
        }
    }

    /**
     * Compteurs de C-04, tels que le mod les connaît.
     *
     * @param armed {@code true} si le transformateur est armé
     * @param classesSeen classes vues passer depuis l'armement
     * @param classesMissed classes passées avant l'armement, hors de portée (ADR-022)
     * @param methodsProbed méthodes portant une sonde
     * @param transformFailures échecs de transformation (FM-09)
     * @param probesRequested sondes demandées au natif
     * @param probesUnattributed sondes sur une classe sans mod propriétaire (C-41)
     */
    public record InstrumentationCounts(boolean armed, long classesSeen, long classesMissed,
            long methodsProbed, long transformFailures, long probesRequested,
            long probesUnattributed, long methodsDisabled) {
    }

    /**
     * Compteurs de C-41.
     *
     * @param mods mods inventoriés
     * @param modules modules connus
     * @param packages paquets connus
     * @param durationMs durée de la découverte (R-621)
     */
    public record DiscoveryCounts(int mods, int modules, int packages, long durationMs) {
    }

    /**
     * Compteurs de C-06.
     *
     * @param dispatched événements vus passer
     * @param knownTypes types distincts rencontrés
     * @param timed distributions chronométrées
     * @param abandoned chronométrages abandonnés
     */
    public record EventCounts(long dispatched, int knownTypes, long timed, long abandoned) {
    }

    /**
     * Compteurs de C-05 : échantillonnage de piles et découverte des trames inconnues.
     *
     * @param samplesTaken piles prélevées sur le fil autoritatif
     * @param samplesQueued échantillons attribués à une sonde et mis en file
     * @param samplesUnattributed échantillons qu'aucune sonde ne couvrait
     * @param samplesDropped échantillons perdus, le fil autoritatif ne drainant plus
     * @param unknownFrames méthodes distinctes vues s'exécuter sans sonde
     * @param unknownSamples échantillons ayant désigné une de ces méthodes
     * @param unknownDropped méthodes distinctes non apprises, le recensement étant plein
     */
    public record SamplingCounts(long samplesTaken, long samplesQueued,
            long samplesUnattributed, long samplesDropped, int unknownFrames,
            long unknownSamples, long unknownDropped) {
    }

    /**
     * Compteurs d'une garde d'accroche de C-01 (PARTIE 4.19, FM-02).
     *
     * <p>Le nom de l'accroche devient une étiquette de série. Il est fixé par le code —
     * sept gardes, nommées dans {@code RustForgeX} — et jamais par une donnée
     * d'exécution : la cardinalité reste bornée (T-402).
     *
     * @param hook nom de l'accroche
     * @param calls exécutions, réussies ou non
     * @param timedCalls exécutions chronométrées ({@code telemetry.enabled})
     * @param averageDurationNs durée moyenne d'une exécution chronométrée
     * @param errors échecs capturés
     * @param disabled {@code true} si l'accroche a été désactivée
     */
    public record HookCounts(String hook, long calls, long timedCalls, long averageDurationNs,
            long errors, boolean disabled) {
    }

    /** Détenteurs du verrou publiés par le natif ({@code LockUse::name}). */
    private static final String[] LOCK_HOLDERS = {"free", "tick", "probes", "registration",
            "analysis", "roots", "publication", "database", "report", "other"};

    private static void appendTick(MetricSet set, Map<String, Object> tick) {
        if (tick == null) {
            return;
        }
        set.add(Metric.counter("rfx.tick.count", longOf(tick, "ticks"),
                "Ticks dont la fenêtre a été ouverte et fermée (IF-02)."));
        set.add(Metric.counter("rfx.tick.unbalanced", longOf(tick, "unbalanced"),
                "Fenêtres de tick ouvertes sans fermeture correspondante."));
        set.add(Metric.counter("rfx.tick.invalid_transitions",
                longOf(tick, "invalid_transitions"),
                "Transitions d'état refusées par la machine du cycle de tick (SM-01)."));
        set.add(Metric.counter("rfx.tick.hook_budget_exceeded",
                longOf(tick, "hook_budget_exceeded"),
                "Accroches ayant dépassé leur budget de temps (INV-14)."));
        // Par accroche : un tick_end lent concentre les dépassements sur `end`, une
        // pause du ramasse-miettes les répartit au prorata des appels.
        for (String hook : new String[] {"begin", "phase", "end"}) {
            set.add(Metric.counter("rfx.tick.hook_budget_exceeded{hook=" + hook + "}",
                    longOf(tick, "hook_exceeded_" + hook),
                    "Dépassements du budget de temps par cette accroche du cycle de tick."));
        }
        set.add(Metric.counter("rfx.tick.hook_budget_exceeded_by_wait",
                longOf(tick, "hook_exceeded_by_wait"),
                "Dépassements dus à la seule attente du verrou avant le travail."));
        // Pour les dépassements du travail seul : le fil calculait-il, ou attendait-il
        // qu'on lui rende un cœur ? Absents d'un ancien statut.
        for (String where : new String[] {"on_cpu", "off_cpu"}) {
            String key = "work_overrun_" + where;
            set.addIfMeasured(tick.get(key) instanceof Number, () -> Metric.counter(
                    "rfx.tick.work_overrun{where=" + where + "}",
                    longOf(tick, key),
                    "Dépassements du travail seul, selon le temps processeur du fil de jeu."));
        }
        // Qui tenait le verrou à l'arrivée du fil de jeu ; « free » désigne une attente
        // qui ne vient pas d'un autre appel (fil préempté, ramasse-miettes).
        if (tick.get("wait_exceeded_holders") instanceof Map<?, ?> holders) {
            for (String holder : LOCK_HOLDERS) {
                set.addIfMeasured(holders.get(holder) instanceof Number, () -> Metric.counter(
                        "rfx.tick.wait_overrun{holder=" + holder + "}",
                        ((Number) holders.get(holder)).longValue(),
                        "Dépassements dus à l'attente, selon le détenteur du verrou à l'arrivée."));
            }
        }
        // Une prise longue comprend la préemption du fil qui tient le verrou : c'est ce
        // qu'attend le fil de jeu quand il arrive pendant elle.
        if (tick.get("long_lock_holds") instanceof Map<?, ?> longHolds
                && tick.get("worst_lock_hold_ns") instanceof Map<?, ?> worstHolds) {
            for (String holder : LOCK_HOLDERS) {
                if (holder.equals("free")) {
                    continue;
                }
                set.addIfMeasured(longHolds.get(holder) instanceof Number, () -> Metric.counter(
                        "rfx.lock.long_holds{holder=" + holder + "}",
                        ((Number) longHolds.get(holder)).longValue(),
                        "Prises du verrou du runtime plus longues que le budget d'une accroche."));
                // Une famille jamais passée n'a pas de pire durée.
                boolean held = worstHolds.get(holder) instanceof Number worst && worst.longValue() > 0;
                set.addIfMeasured(held, () -> Metric.gauge(
                        "rfx.lock.worst_hold_ns{holder=" + holder + "}",
                        ((Number) worstHolds.get(holder)).longValue(), "ns",
                        "Plus longue prise du verrou du runtime par cette famille d'appels."));
            }
        }
        // Rapportés au nombre de ticks et de dépassements de fin, ces deux cumuls disent
        // si les dépassements suivent la charge de la clôture.
        set.add(Metric.counter("rfx.tick.end_units", longOf(tick, "end_units_total"),
                "Unités relues par la clôture de tick, sur tous les ticks."));
        set.add(Metric.counter("rfx.tick.end_overrun_units",
                longOf(tick, "end_overrun_units"),
                "Unités relues par les clôtures ayant dépassé leur budget."));
        set.add(Metric.counter("rfx.tick.end_overrun_full_reviews",
                longOf(tick, "end_overrun_full_reviews"),
                "Clôtures en dépassement qui ont revu le niveau de toutes les unités."));
        addEndSteps(set, tick, "rfx.tick.end_ns",
                new String[] {"end_ns_total", "end_consolidate_ns_total", "end_adapt_ns_total"},
                "Temps passé dans la clôture de tick, sur tous les ticks.");
        addEndSteps(set, tick, "rfx.tick.end_overrun_ns",
                new String[] {"end_overrun_ns", "end_overrun_consolidate_ns",
                        "end_overrun_adapt_ns"},
                "Temps passé dans les clôtures ayant dépassé leur budget.");
        // Avant la première accroche mesurée, il n'y a pas de pire durée : rien n'est
        // publié plutôt qu'un zéro qui aurait l'air mesuré.
        boolean measured = tick.get("worst_hook") instanceof String hook && !hook.isEmpty();
        set.addIfMeasured(measured, () -> Metric.gauge(
                "rfx.tick.worst_hook_ns", longOf(tick, "worst_hook_ns"), "ns",
                "Pire durée d'une accroche du cycle de tick depuis le démarrage."));
    }

    private static final String[] END_STEPS = {"total", "consolidate", "adapt"};

    /**
     * Temps de la clôture de tick par étape ; {@code keys} suit l'ordre de {@link #END_STEPS}.
     * Le total comprend l'attente du verrou. Absent d'un ancien statut.
     */
    private static void addEndSteps(MetricSet set, Map<String, Object> tick, String name,
            String[] keys, String description) {
        for (int i = 0; i < END_STEPS.length; i++) {
            String key = keys[i];
            String label = name + "{step=" + END_STEPS[i] + "}";
            set.addIfMeasured(tick.get(key) instanceof Number,
                    () -> Metric.counter(label, longOf(tick, key), description));
        }
    }

    private static void appendProbes(MetricSet set, Map<String, Object> probes) {
        if (probes == null) {
            return;
        }
        set.add(Metric.counter("rfx.probes.records_consumed",
                longOf(probes, "records_consumed"),
                "Enregistrements de sonde lus par le natif."));
        set.add(Metric.counter("rfx.probes.records_lost", longOf(probes, "records_lost"),
                "Enregistrements perdus faute de place dans le tampon."));
        set.add(Metric.gauge("rfx.probes.native_bytes", longOf(probes, "native_bytes"),
                "octets", "Mémoire native détenue par les tampons de sonde."));
        set.add(Metric.gauge("rfx.probes.native_limit_bytes",
                longOf(probes, "native_limit_bytes"), "octets",
                "Plafond de mémoire native (memory.max_native_mb)."));
    }

    /**
     * Charge externe relevée pour l'ordonnanceur (C-17, R-421, ADR-046).
     *
     * <p>Zéro relevé veut dire « pas encore mesuré », jamais « aucune charge » : les
     * jauges n'apparaissent qu'après le premier relevé (R-660).
     */
    private static void appendScheduler(MetricSet set, Map<String, Object> scheduler) {
        if (scheduler == null) {
            return;
        }
        long reports = longOf(scheduler, "external_load_reports");
        set.add(Metric.counter("rfx.sched.external_load_reports", reports,
                "Relevés de charge externe reçus par le natif, un par seconde (R-421)."));
        set.addIfMeasured(reports > 0, () -> Metric.gauge("rfx.sched.external_runnable",
                longOf(scheduler, "external_runnable"), "fils",
                "Fils tiers ayant consommé au moins 10 % d'un cœur, au dernier relevé (R-421)."));
        set.addIfMeasured(reports > 0, () -> Metric.gauge("rfx.sched.external_runnable_max",
                longOf(scheduler, "external_runnable_max"), "fils",
                "Plus haut relevé de fils exécutables tiers depuis le démarrage."));
        appendPool(set, scheduler);
    }

    /**
     * Pool de l'ordonnanceur (C-17, ADR-061), qui exécute les travaux internes. Absent si
     * le pool n'a pas démarré : la base tourne alors sur un fil dédié.
     */
    private static void appendPool(MetricSet set, Map<String, Object> scheduler) {
        if (!Boolean.TRUE.equals(scheduler.get("running"))) {
            return;
        }
        set.add(Metric.gauge("rfx.sched.workers_active", longOf(scheduler, "workers_active"),
                "fils", "Workers actifs, après réduction pour sur-souscription (R-421)."));
        set.add(Metric.gauge("rfx.sched.queue_depth", longOf(scheduler, "queue_depth"),
                "tâches", "Tâches en attente dans les files d'injection."));
        set.add(Metric.counter("rfx.sched.executed", longOf(scheduler, "executed"),
                "Tâches exécutées par le pool."));
        set.add(Metric.counter("rfx.sched.steals", longOf(scheduler, "steals"),
                "Vols de travail entre workers."));
        set.add(Metric.counter("rfx.sched.rejected", longOf(scheduler, "rejected"),
                "Soumissions refusées : contre-pression (E-2401) ou exécution en série."));
        set.add(Metric.counter("rfx.sched.panics", longOf(scheduler, "panics"),
                "Tâches qui ont paniqué ; le worker a survécu (R-524)."));
        set.add(Metric.counter("rfx.sched.deadline_misses", longOf(scheduler, "deadline_misses"),
                "Tâches dont l'échéance est passée."));
    }

    /**
     * Base des unités de travail (C-09, ADR-049).
     *
     * <p>Rien n'est publié tant que la base n'est pas ouverte, hormis les échecs
     * d'ouverture (R-660). Les entrées relues n'ont de sens qu'une fois la relecture
     * terminée, la durée d'écriture qu'après la première écriture.
     */
    /**
     * Graphe d'appel (C-07, ADR-051).
     *
     * <p>Rien tant que la hiérarchie n'est pas déclarée : avant, aucun graphe ne peut
     * exister. La part d'appels non résolus n'a de sens qu'une fois un site rencontré.
     */
    private static void appendCallGraph(MetricSet set, Map<String, Object> analysis) {
        if (analysis == null || !Boolean.TRUE.equals(analysis.get("enabled"))) {
            return;
        }
        long hierarchy = longOf(analysis, "hierarchy_classes");
        set.add(Metric.gauge("rfx.callgraph.hierarchy_classes", hierarchy, "classes",
                "Classes de l'installation déclarées à l'analyse (nom, super-classe, "
                        + "drapeaux)."));
        set.add(Metric.counter("rfx.callgraph.budget_refusals",
                longOf(analysis, "budget_refusals"),
                "Refus du budget mémoire natif ; le premier arrête l'analyse (R-533)."));
        if (hierarchy == 0) {
            return;
        }
        long resolved = longOf(analysis, "resolved_calls");
        long unresolved = longOf(analysis, "unresolved_calls");
        long buildNs = longOf(analysis, "last_build_ns");
        set.add(Metric.counter("rfx.callgraph.graphs", longOf(analysis, "graphs"),
                "Graphes d'appel construits, un par unité chaude."));
        set.add(Metric.counter("rfx.callgraph.rounds", longOf(analysis, "rounds"),
                "Tours de construction, relances comprises quand une classe manquait."));
        set.add(Metric.counter("rfx.callgraph.nodes", longOf(analysis, "nodes"),
                "Méthodes, sommées sur tous les graphes."));
        set.add(Metric.counter("rfx.callgraph.resolved_calls", resolved,
                "Sites d'appel dont toutes les cibles sont connues."));
        set.add(Metric.counter("rfx.callgraph.unresolved_calls", unresolved,
                "Sites d'appel non résolus : interface, classe inconnue, réflexion..."));
        set.addIfMeasured(resolved + unresolved > 0, () -> Metric.ratio(
                "rfx.callgraph.unresolved_ratio", unresolved * 100.0 / (resolved + unresolved),
                "Part des sites d'appel non résolus (FM-15)."));
        set.add(Metric.counter("rfx.callgraph.truncated", longOf(analysis, "truncated"),
                "Graphes arrêtés par une borne : profondeur ou nombre de méthodes (R-340)."));
        set.add(Metric.counter("rfx.callgraph.reflection", longOf(analysis, "reflection"),
                "Graphes où un appel réflexif a été rencontré."));
        set.add(Metric.counter("rfx.callgraph.classes_provided",
                longOf(analysis, "classes_provided"),
                "Classes dont le bytecode a été lu pour l'analyse."));
        set.add(Metric.counter("rfx.callgraph.classes_absent",
                longOf(analysis, "classes_absent"),
                "Classes tenues pour inconnues : cibles de mixin, d'access transformer ou "
                        + "de coremod, illisibles."));
        set.addIfMeasured(buildNs > 0, () -> Metric.gauge("rfx.callgraph.build_ms",
                buildNs / 1_000_000.0, "ms", "Durée de la dernière construction, hors tick."));
        appendWorkloadProfiler(set, analysis);
    }

    /**
     * Profileur d'unités de travail (C-08, ADR-054) : descripteurs tirés des graphes.
     * Publié avec la hiérarchie, comme le graphe d'appel dont il dépend.
     */
    private static void appendWorkloadProfiler(MetricSet set, Map<String, Object> analysis) {
        set.add(Metric.gauge("rfx.analysis.queue_depth", longOf(analysis, "queue"), "unités",
                "Unités chaudes en attente d'analyse."));
        set.add(Metric.counter("rfx.analysis.completed", longOf(analysis, "completed"),
                "Descripteurs calculés, recalculs compris."));
        set.add(Metric.counter("rfx.analysis.truncated",
                longOf(analysis, "descriptors_truncated"),
                "Descripteurs tronqués par une borne ou par le budget : UNKNOWN (FM-16)."));
        set.add(Metric.gauge("rfx.analysis.cpu_ms", longOf(analysis, "step_ns") / 1_000_000.0,
                "ms", "Temps passé dans les pas d'analyse, mesuré à l'horloge monotone "
                        + "du fil d'analyse : borne haute du temps processeur."));
        set.add(Metric.gauge("rfx.analysis.descriptors", longOf(analysis, "descriptors"),
                "unités", "Descripteurs tenus à jour."));
        set.add(Metric.gauge("rfx.analysis.unknown", longOf(analysis, "descriptors_unknown"),
                "unités", "Descripteurs UNKNOWN : un fait manque, traité comme le pire cas "
                        + "(P-02)."));
        set.add(Metric.counter("rfx.analysis.descriptor_changes",
                longOf(analysis, "descriptor_changes"),
                "Changements significatifs d'un descripteur : drapeaux, ou confiance de 0,1."));
        set.add(Metric.counter("rfx.analysis.recomputes", longOf(analysis, "recomputes"),
                "Recalculs sur changement du bytecode de la méthode racine (R-350)."));
        set.add(Metric.counter("rfx.analysis.restored",
                longOf(analysis, "descriptors_restored"),
                "Descripteurs relus de workload.db au démarrage, sans nouvelle analyse "
                        + "(ADR-064)."));
        set.add(Metric.counter("rfx.analysis.restore_rejected",
                longOf(analysis, "restore_rejected"),
                "Analyses relues mais écartées : produites par un autre code d'analyse "
                        + "(ADR-064)."));
        appendDataflow(set, analysis);
        appendDependencies(set, analysis);
        appendThreads(set, analysis);
        appendDeterminism(set, analysis);
    }

    /** Stratégies, dans l'ordre de {@code StrategyKind} (DM-13). */
    private static final String[] STRATEGIES = {
        "JAVA_ONLY", "JAVA_BATCH", "JAVA_PARALLEL", "RUST_OFFLOAD", "RUST_BATCH",
        "RUST_PARALLEL", "RUST_TRANSFORMED", "RUST_NATIVE", "REJECT",
    };

    /** Motifs de rejet, dans l'ordre de {@code RejectReason} (DM-15). */
    private static final String[] REJECT_REASONS = {
        "UnknownSideEffect", "UnsafeSharedState", "OrderDependency", "ThreadAffinity",
        "NonDeterministicBehavior", "HighTransferCost", "HighSynchronizationCost",
        "UnresolvedJniDependency", "UnmodeledNativeCall", "InsufficientConfidence",
        "BudgetExceeded", "CompatibilityRule", "ValidationFailed", "RegressionDetected",
        "HardwareUnsuitable", "CacheInvalidated", "UserDisabled",
    };

    /** Règles de risque, R1 à R10 (C-14). */
    private static final String[] RISK_RULES = {
        "R1", "R2", "R3", "R4", "R5", "R6", "R7", "R8", "R9", "R10",
    };

    /** Verdicts de compatibilité, dans l'ordre de {@code Verdict} (C-33). */
    private static final String[] VERDICTS = {
        "ALLOW", "FORCE_PARALLEL", "FORCE_BATCH", "FORCE_SERIAL", "FORCE_JAVA", "DISABLE",
    };

    /** Bornes hautes des tranches de risque de correction. */
    private static final String[] CORRECTNESS_BUCKETS = {"0.05", "0.15", "0.30", "0.70", "1.00"};

    /**
     * Décisions calculées sur les unités décrites, non appliquées (C-14, C-15, C-33,
     * ADR-068). Une série par libellé non nul seulement : la cardinalité reste bornée par
     * les énumérations, et une série à zéro n'apprendrait rien.
     */
    private static void appendDecision(MetricSet set, Map<String, Object> decision) {
        if (decision == null) {
            return;
        }
        set.add(Metric.gauge("rfx.decision.evaluated", longOf(decision, "evaluated"), "unités",
                "Unités décrites dont la décision est calculée, non appliquée (M3)."));
        set.add(Metric.counter("rfx.decision.changes", longOf(decision, "changes"),
                "Changements de stratégie tenue depuis le démarrage (R-412)."));
        set.add(Metric.gauge("rfx.decision.oscillations", longOf(decision, "locked"), "unités",
                "Unités verrouillées sur JAVA_ONLY pour oscillation (FM-21, E-2201)."));
        set.add(Metric.counter("rfx.experiment.aa_runs", longOf(decision, "aa_runs"),
                "Comparaisons A/A conclues : deux bras identiques (ADR-069)."));
        set.add(Metric.counter("rfx.experiment.aa_false_gains",
                longOf(decision, "aa_false_gains"),
                "Comparaisons A/A conclues à un gain, toutes fausses : leur part doit rester"
                        + " de l'ordre de 5 %."));
        set.add(Metric.counter("rfx.experiment.ticks", longOf(decision, "aa_ticks"),
                "Ticks relevés intégrés à l'étalonnage A/A."));
        set.add(Metric.gauge("rfx.experiment.traced", longOf(decision, "traced"), "unités",
                "Unités relevées tick par tick pour la chaîne de mesure."));
        set.add(Metric.counter("rfx.experiment.trace_dropped", longOf(decision, "trace_dropped"),
                "Ticks perdus parce qu'un relevé était plein."));
        appendLabelled(set, decision.get("strategies"), STRATEGIES, "rfx.decision.count",
                "strategy", "unités", "Unités par stratégie retenue.");
        appendLabelled(set, decision.get("rejected"), REJECT_REASONS, "rfx.decision.rejected",
                "reason", "rejets", "Genres candidats rejetés pour ce motif (DM-15).");
        appendLabelled(set, decision.get("risk_rules"), RISK_RULES, "rfx.risk.blocked_by_rule",
                "rule", "unités", "Unités où cette règle de risque pose un plancher.");
        appendLabelled(set, decision.get("correctness"), CORRECTNESS_BUCKETS,
                "rfx.risk.distribution", "le", "unités",
                "Unités par tranche de risque de correction (borne haute incluse).");
        appendLabelled(set, decision.get("verdicts"), VERDICTS, "rfx.compat.verdicts",
                "verdict", "unités", "Unités par verdict de compatibilité.");
        set.add(Metric.gauge("rfx.compat.conflicting_transformers",
                longOf(decision, "conflicting_classes"), "classes",
                "Classes d'unités décrites dont le bytecode final est inconnu (R-552)."));
    }

    private static void appendLabelled(MetricSet set, Object values, String[] labels,
            String name, String label, String unit, String description) {
        if (!(values instanceof List<?> counts) || counts.size() != labels.length) {
            return;
        }
        for (int i = 0; i < labels.length; i++) {
            long count = counts.get(i) instanceof Long number ? number : 0L;
            if (count > 0) {
                set.add(Metric.gauge(name + "{" + label + "=" + labels[i] + "}", count, unit,
                        description));
            }
        }
    }

    /** Sources de non-déterminisme, dans l'ordre de leur discriminant (DM-10). */
    private static final String[] NONDET_SOURCES = {
        "shared_random", "system_time", "identity_hash", "hash_map_iteration",
        "thread_scheduling", "external_io", "native_call", "reflection", "unknown",
    };

    /**
     * Déterminisme des unités (C-13, ADR-058), d'après une recherche statique des
     * sources : aucune exécution en shadow n'est comparée.
     */
    private static void appendDeterminism(MetricSet set, Map<String, Object> analysis) {
        long descriptors = longOf(analysis, "descriptors");
        set.addIfMeasured(descriptors > 0, () -> Metric.gauge("rfx.det.deterministic_ratio",
                (double) longOf(analysis, "det_deterministic") / descriptors, "ratio",
                "Part des descripteurs sans source de non-déterminisme sur un graphe complet."));
        Object sources = analysis == null ? null : analysis.get("det_sources");
        if (!(sources instanceof List<?> counts) || counts.size() != NONDET_SOURCES.length) {
            return;
        }
        for (int i = 0; i < NONDET_SOURCES.length; i++) {
            long count = counts.get(i) instanceof Long number ? number : 0L;
            set.add(Metric.gauge("rfx.det.nondet_sources{source=" + NONDET_SOURCES[i] + "}",
                    count, "descriptors",
                    "Descripteurs dont l'analyse trouve cette source de non-déterminisme."));
        }
    }

    /**
     * Contraintes de fil des unités (C-12, ADR-057). L'exigence inconnue vaut exigence
     * (P-02) ; sans observation des rôles de fil, seule l'analyse statique compte.
     */
    private static void appendThreads(MetricSet set, Map<String, Object> analysis) {
        long descriptors = longOf(analysis, "descriptors");
        set.addIfMeasured(descriptors > 0, () -> Metric.gauge("rfx.thread.main_required_ratio",
                (double) longOf(analysis, "thread_main_required") / descriptors, "ratio",
                "Part des descripteurs qui exigent le fil autoritatif."));
        set.addIfMeasured(descriptors > 0, () -> Metric.gauge("rfx.thread.unknown_ratio",
                (double) longOf(analysis, "thread_unknown") / descriptors, "ratio",
                "Part des descripteurs dont l'exigence de fil est inconnue, traitée comme "
                        + "une exigence."));
    }

    /**
     * Dépendances entre unités (C-10, ADR-056), au niveau des domaines mémoire, toutes
     * les unités décrites étant supposées du même tick.
     */
    private static void appendDependencies(MetricSet set, Map<String, Object> analysis) {
        set.add(Metric.gauge("rfx.dep.edges", longOf(analysis, "dep_edges"), "dépendances",
                "Dépendances des unités décrites, vues de chacune."));
        set.add(Metric.gauge("rfx.dep.conflicts", longOf(analysis, "dep_conflicts"),
                "conflits", "Conflits d'écriture (WAW), vus de chaque unité."));
        set.add(Metric.gauge("rfx.dep.conservative_edges",
                longOf(analysis, "dep_conservative_edges"), "dépendances",
                "Dépendances ajoutées par sûreté : tout le tick, verrous d'identité inconnue."));
        set.add(Metric.counter("rfx.dep.analysis_ns", longOf(analysis, "dep_ns"),
                "Temps de calcul des dépendances, horloge monotone du fil d'analyse."));
    }

    /**
     * Analyse de flux de données (C-11, ADR-055) : effets des unités, composés le long de
     * leur graphe. {@code rfx.dataflow.mismatch} n'est pas publiée : la vérification
     * dynamique qui la produirait (R-382) n'existe pas encore.
     */
    private static void appendDataflow(MetricSet set, Map<String, Object> analysis) {
        long descriptors = longOf(analysis, "descriptors");
        set.addIfMeasured(descriptors > 0, () -> Metric.gauge("rfx.dataflow.exact_ratio",
                (double) longOf(analysis, "dataflow_exact") / descriptors, "ratio",
                "Part des descripteurs dont les écritures sont EXACT."));
        set.add(Metric.counter("rfx.dataflow.analysis_ns", longOf(analysis, "dataflow_ns"),
                "Temps de composition des effets, horloge monotone du fil d'analyse."));
    }

    private static void appendDb(MetricSet set, Map<String, Object> db) {
        if (db == null || !Boolean.TRUE.equals(db.get("enabled"))) {
            return;
        }
        set.add(Metric.counter("rfx.db.open_failures", longOf(db, "open_failures"),
                "Ouvertures échouées faute de fil d'écriture ; la base reste fermée."));
        if (!Boolean.TRUE.equals(db.get("open"))) {
            return;
        }
        long load = longOf(db, "load");
        long writes = longOf(db, "writes");
        set.add(Metric.gauge("rfx.db.load", load, "code",
                "Relecture : 0 en cours, 1 aucun fichier, 2 autre environnement, 3 fichier "
                        + "mis de côté, 4 relue, 5 lecture refusée."));
        set.addIfMeasured(load == 4, () -> Metric.gauge("rfx.db.loaded_entries",
                longOf(db, "loaded_entries"), "unités", "Unités de travail relues du fichier."));
        set.addIfMeasured(load == 4, () -> Metric.counter("rfx.db.load_rejected_entries",
                longOf(db, "rejected_entries"),
                "Entrées écartées à la relecture : leur code a changé (R-360)."));
        set.add(Metric.gauge("rfx.db.entries", longOf(db, "entries"), "unités",
                "Unités de travail dans la base."));
        set.add(Metric.gauge("rfx.db.memory_bytes", longOf(db, "estimated_bytes"), "octets",
                "Mémoire estimée de la base (cache.max_memory_mb)."));
        set.add(Metric.counter("rfx.db.evictions", longOf(db, "evictions"),
                "Unités de travail évincées de la base, les plus froides d'abord (R-362)."));
        set.add(Metric.gauge("rfx.db.pending", longOf(db, "pending"), "unités",
                "Unités découvertes, pas encore confiées au fil d'écriture."));
        set.add(Metric.counter("rfx.db.syncs", longOf(db, "syncs"),
                "Lots confiés au fil d'écriture."));
        set.add(Metric.counter("rfx.db.handed_back", longOf(db, "handed_back"),
                "Lots rendus, file pleine ; repris au cycle suivant."));
        set.add(Metric.counter("rfx.db.writes", writes, "Fichiers workload.db écrits."));
        set.add(Metric.counter("rfx.db.write_failures", longOf(db, "write_failures"),
                "Échecs d'écriture ; le premier désactive l'écriture (R-692)."));
        set.add(Metric.gauge("rfx.db.write_disabled",
                Boolean.TRUE.equals(db.get("disabled")) ? 1 : 0, "booléen",
                "1 si l'écriture est désactivée après un échec ; la base continue en mémoire."));
        set.addIfMeasured(writes > 0, () -> Metric.gauge("rfx.db.persist_ms",
                longOf(db, "persist_ms"), "ms",
                "Durée de la dernière écriture, encodage compris, hors du fil du jeu."));
    }

    /** Libellés du natif, dans l'ordre de leur code (PARTIE 5.5). */
    private static final java.util.List<String> PROFILER_LEVELS =
            java.util.List.of("OFF", "LIGHT", "NORMAL", "DEEP", "THROTTLED");

    private static void appendProfiler(MetricSet set, Map<String, Object> profiler) {
        if (profiler == null) {
            return;
        }
        set.add(Metric.counter("rfx.profiler.workloads_tracked",
                longOf(profiler, "workloads_tracked"),
                "Unités de travail suivies simultanément (C-05)."));
        set.add(Metric.counter("rfx.profiler.records_ingested",
                longOf(profiler, "records_ingested"),
                "Enregistrements intégrés aux mesures glissantes."));
        set.add(Metric.counter("rfx.profiler.records_unknown",
                longOf(profiler, "records_unknown"),
                "Enregistrements portant un identifiant de sonde inconnu."));
        set.add(Metric.counter("rfx.profiler.evictions", longOf(profiler, "evictions"),
                "Unités de travail évincées, la plus froide en premier."));
        set.add(Metric.counter("rfx.profiler.level_changes",
                longOf(profiler, "level_changes"),
                "Changements d'état du profiler (SM-02)."));
        // Un libellé inconnu ne devient pas un code : zéro voudrait dire OFF (R-660).
        int level = PROFILER_LEVELS.indexOf(profiler.get("level"));
        set.addIfMeasured(level >= 0, () -> Metric.gauge("rfx.profiler.level", level, "",
                "État du profiler : 0 OFF, 1 LIGHT, 2 NORMAL, 3 DEEP, 4 THROTTLED (SM-02)."));
        set.add(Metric.counter("rfx.profiler.call_capped", longOf(profiler, "call_capped"),
                "Sondes éteintes en ce moment pour trop d'appels par tick (ADR-038)."));
        set.add(Metric.ratio("rfx.profiler.overhead_pct",
                longOf(profiler, "overhead_pct_x100") / 100.0,
                "Coût du profilage estimé par ses propres compteurs, en part d'un cœur."));
        set.add(Metric.ratio("rfx.profiler.mspt_pct",
                longOf(profiler, "mspt_pct_x100") / 100.0,
                "Coût du profilage estimé, en part du temps de tick."));

        // La ligne de base de la PARTIE 12.4 ne vaut que si une pause a eu lieu. Zéro
        // mesure signifie « pas encore mesuré », jamais « coût nul » (R-660).
        long measurements = longOf(profiler, "baseline_measurements");
        set.add(Metric.counter("rfx.profiler.baseline_measurements", measurements,
                "Mises en pause ayant produit une mesure de coût (PARTIE 12.4)."));
        set.addIfMeasured(measurements > 0, () -> Metric.ratio(
                "rfx.profiler.baseline_overhead_pct",
                longOf(profiler, "baseline_overhead_pct_x100") / 100.0,
                "Coût du profilage réellement mesuré par mise en pause (PARTIE 12.4)."));
    }

    private static void appendInstrumentation(MetricSet set, InstrumentationCounts counts) {
        if (counts == null) {
            return;
        }
        set.add(Metric.gauge("rfx.instr.armed", counts.armed() ? 1 : 0, Metric.NO_UNIT,
                "1 si le transformateur de bytecode est armé, 0 sinon (ADR-017)."));
        set.add(Metric.counter("rfx.instr.classes_seen", counts.classesSeen(),
                "Classes soumises au transformateur depuis son armement."));
        set.add(Metric.counter("rfx.instr.classes_missed", counts.classesMissed(),
                "Classes passées avant l'armement, donc hors de portée à jamais "
                        + "(ADR-022)."));
        set.add(Metric.counter("rfx.instr.methods_probed", counts.methodsProbed(),
                "Méthodes portant effectivement une sonde."));
        set.add(Metric.counter("rfx.instr.transform_failures", counts.transformFailures(),
                "Transformations abandonnées sur erreur, classe rendue intacte (FM-09)."));
        set.add(Metric.counter("rfx.instr.probes_requested", counts.probesRequested(),
                "Identifiants de sonde demandés au runtime natif."));
        set.add(Metric.counter("rfx.instr.methods_disabled", counts.methodsDisabled(),
                "Méthodes laissées sans sonde par overrides.disable."));
        set.addIfMeasured(counts.probesRequested() > 0, () -> Metric.ratio(
                "rfx.discovery.unknown_owner_ratio",
                counts.probesUnattributed() * 100.0 / counts.probesRequested(),
                "Part des sondes posées sur une classe non rattachée à un mod (C-41). "
                        + "Porte sur les méthodes sondées, toutes, pas seulement les "
                        + "chaudes : ne prononce pas l'acceptance de la PARTIE 5.39."));
    }

    private static void appendDiscovery(MetricSet set, DiscoveryCounts counts) {
        if (counts == null) {
            return;
        }
        set.add(Metric.counter("rfx.discovery.mods", counts.mods(),
                "Mods inventoriés par C-41."));
        set.add(Metric.counter("rfx.discovery.modules", counts.modules(),
                "Modules Java distincts portant ces mods."));
        set.add(Metric.counter("rfx.discovery.packages", counts.packages(),
                "Paquets déclarés, tous mods confondus."));
        set.add(Metric.gauge("rfx.discovery.duration_ms", counts.durationMs(), "ms",
                "Durée de la découverte, hachages exclus (R-621, ADR-023)."));
    }

    private static void appendEvents(MetricSet set, EventCounts counts) {
        if (counts == null) {
            return;
        }
        set.add(Metric.counter("rfx.events.dispatched", counts.dispatched(),
                "Événements vus passer sur le bus Forge (C-06)."));
        set.add(Metric.counter("rfx.events.known_types", counts.knownTypes(),
                "Types d'événements distincts rencontrés."));
        set.add(Metric.counter("rfx.events.timed", counts.timed(),
                "Distributions chronométrées, une sur soixante-quatre."));
        set.add(Metric.counter("rfx.events.abandoned", counts.abandoned(),
                "Chronométrages abandonnés, distribution imbriquée trop profonde."));
    }

    /**
     * Échantillonnage de piles et découverte (C-05).
     *
     * <p>Le ratio de découverte est ce qui compte : il dit quelle part du temps du fil
     * autoritatif s'exécute dans des méthodes qu'aucune sonde ne couvre. C'est la mesure
     * du trou de couverture, celle qu'aucun compteur ne donnait avant.
     */
    private static void appendSampling(MetricSet set, SamplingCounts counts) {
        if (counts == null) {
            return;
        }
        set.add(Metric.counter("rfx.sampling.samples_taken", counts.samplesTaken(),
                "Piles prélevées sur le fil autoritatif (R-322)."));
        set.add(Metric.counter("rfx.sampling.samples_queued", counts.samplesQueued(),
                "Échantillons attribués à une sonde et mis en file."));
        set.add(Metric.counter("rfx.sampling.samples_unattributed",
                counts.samplesUnattributed(),
                "Échantillons qu'aucune sonde connue ne couvrait."));
        set.add(Metric.counter("rfx.sampling.samples_dropped", counts.samplesDropped(),
                "Échantillons perdus, le fil autoritatif ne drainant plus."));
        set.add(Metric.counter("rfx.discovery.unknown_frames", counts.unknownFrames(),
                "Méthodes distinctes vues s'exécuter sans porter de sonde (C-05)."));
        set.add(Metric.counter("rfx.discovery.unknown_samples", counts.unknownSamples(),
                "Échantillons ayant désigné une méthode chaude non sondée."));
        set.add(Metric.counter("rfx.discovery.unknown_frames_dropped",
                counts.unknownDropped(),
                "Méthodes distinctes non apprises, le recensement étant plein."));

        // Sans prélèvement, il n'y a pas de part à publier : zéro voudrait dire « tout
        // est sondé », ce qui est l'inverse de « on n'a pas regardé » (R-660).
        set.addIfMeasured(counts.samplesTaken() > 0, () -> Metric.ratio(
                "rfx.discovery.unknown_frame_ratio",
                counts.unknownSamples() * 100.0 / counts.samplesTaken(),
                "Part du temps du fil autoritatif passée dans une méthode candidate au "
                        + "sondage mais non sondée. C'est la mesure du trou de "
                        + "couverture (ADR-027)."));
    }

    private static void appendHooks(MetricSet set, List<HookCounts> hooks) {
        long disabled = 0;
        for (HookCounts hook : hooks) {
            String label = "{hook=" + hook.hook() + "}";
            set.add(Metric.counter("rfx.hook.calls" + label, hook.calls(),
                    "Exécutions de l'accroche, réussies ou non (C-01)."));
            set.add(Metric.counter("rfx.hook.errors" + label, hook.errors(),
                    "Exceptions capturées par la garde de l'accroche (FM-02)."));
            // Télémétrie coupée : la durée n'est pas mesurée, elle n'est donc pas publiée.
            set.addIfMeasured(hook.timedCalls() > 0, () -> Metric.gauge(
                    "rfx.hook.duration_ns" + label, hook.averageDurationNs(), "ns",
                    "Durée moyenne d'une exécution chronométrée de l'accroche."));
            if (hook.disabled()) {
                disabled++;
            }
        }
        if (!hooks.isEmpty()) {
            set.add(Metric.counter("rfx.hook.disabled", disabled,
                    "Accroches désactivées après cinq échecs ; le jeu continue sans elles."));
        }
    }

    private static long longOf(Map<String, Object> table, String key) {
        Object value = table == null ? null : table.get(key);
        return value instanceof Long number ? number : 0L;
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> mapOf(Map<String, Object> parent, String key) {
        Object value = parent == null ? null : parent.get(key);
        return value instanceof Map ? (Map<String, Object>) value : null;
    }
}
