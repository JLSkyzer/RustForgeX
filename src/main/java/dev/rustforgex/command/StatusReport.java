package dev.rustforgex.command;

import dev.rustforgex.bootstrap.Bootstrap;
import dev.rustforgex.config.Configuration;
import dev.rustforgex.instrument.Instrumentation;
import net.minecraft.network.chat.Component;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * C-38 : composition du rapport affiché par {@code /rfx status}.
 *
 * <p>Cahier des charges : PARTIE 5.36. Test : T-420. Maturité : {@code STABLE}.
 *
 * <p>Aucun texte n'est codé en dur : chaque ligne est un {@link Component#translatable}
 * dont la clé est traduite dans {@code en_us.json} et {@code fr_fr.json}. La
 * composition est séparée de l'enregistrement de la commande afin d'être testable sans
 * démarrer Minecraft, et ne fait aucun appel natif : elle met en forme un statut déjà
 * lu, ce qui garantit que l'affichage ne peut pas bloquer le thread serveur (R-601).
 *
 * <p>Aucune valeur n'est inventée : un champ que la sonde n'a pas mesuré utilise une
 * clé « non mesuré » distincte, jamais un zéro qui passerait pour une mesure (R-660,
 * contrat agent 3.2).
 */
public final class StatusReport {

    /** Préfixe commun à toutes les clés de traduction du rapport. */
    public static final String KEY_PREFIX = "rustforgex.status.";

    private StatusReport() {
        throw new AssertionError("classe utilitaire, non instanciable");
    }

    /**
     * Compose les lignes du rapport.
     *
     * @param report rapport de démarrage produit par C-02
     * @param configuration configuration effective
     * @param nativeStatus statut décodé publié par le runtime natif, ou {@code null}
     *     si le runtime n'est pas actif
     * @param observeOnly {@code true} si C-01 a imposé l'observation seule
     * @return les lignes à afficher, jamais vides
     */
    public static List<Component> compose(
            Bootstrap.Report report,
            Configuration configuration,
            Map<String, Object> nativeStatus,
            boolean observeOnly) {
        return compose(report, configuration, nativeStatus, observeOnly, null);
    }

    /**
     * Compose le rapport, en y ajoutant l'état de l'instrumentation (C-04).
     *
     * <p>{@code instrumentation} vaut {@code null} quand le runtime n'est pas actif :
     * il n'y a alors personne pour armer le transformateur, et l'objet n'existe pas.
     * Ce n'est pas une anomalie, et le rapport ne doit pas l'afficher comme telle.
     *
     * @param report rapport de démarrage
     * @param configuration configuration effective
     * @param nativeStatus statut natif décodé, ou {@code null}
     * @param observeOnly {@code true} en mode observation seule
     * @param instrumentation état de l'instrumentation, ou {@code null}
     * @return les lignes à afficher
     */
    public static List<Component> compose(
            Bootstrap.Report report,
            Configuration configuration,
            Map<String, Object> nativeStatus,
            boolean observeOnly,
            Instrumentation.View instrumentation) {

        List<Component> lines = new ArrayList<>();
        lines.add(Component.translatable(KEY_PREFIX + "title"));
        lines.add(Component.translatable(KEY_PREFIX + "state", stateLabel(report, observeOnly)));
        lines.add(Component.translatable(KEY_PREFIX + "mode", configuration.mode()));
        lines.add(Component.translatable(KEY_PREFIX + "startup", report.durationMs()));

        if (report.code() != null) {
            lines.add(Component.translatable(
                    KEY_PREFIX + "cause", report.code().id(), report.code().description()));
        }
        if (report.library() != null) {
            lines.add(Component.translatable(
                    KEY_PREFIX + "binary", report.library().getFileName().toString()));
        }

        if (nativeStatus == null) {
            lines.add(Component.translatable(KEY_PREFIX + "native_inactive"));
            return lines;
        }

        lines.add(Component.translatable(KEY_PREFIX + "abi",
                longValue(nativeStatus, "abi_version"), stringValue(nativeStatus, "native_version")));
        lines.add(Component.translatable(KEY_PREFIX + "panics", longValue(nativeStatus, "panics")));
        appendSubsystems(lines, nativeStatus);

        Map<String, Object> hardware = mapValue(nativeStatus, "hardware");
        Map<String, Object> coverage = mapValue(nativeStatus, "probe_coverage");
        if (hardware != null) {
            appendHardware(lines, hardware, coverage);
        }

        Map<String, Object> tick = mapValue(nativeStatus, "tick");
        if (tick != null) {
            lines.add(Component.translatable(KEY_PREFIX + "ticks",
                    longValue(tick, "ticks"), longValue(tick, "unbalanced")));
            // Une transition refusée ou un hook trop long ne sont pas des anomalies
            // de fonctionnement : ils ne s'affichent que lorsqu'ils se produisent.
            if (longValue(tick, "invalid_transitions") > 0 || longValue(tick, "hook_budget_exceeded") > 0) {
                lines.add(Component.translatable(KEY_PREFIX + "tick_anomalies",
                        longValue(tick, "invalid_transitions"),
                        longValue(tick, "hook_budget_exceeded")));
            }
            // Ce qui rend le compteur interprétable : quelle accroche dépasse, et de
            // combien au pire (un tick_end lent ou une pause du ramasse-miettes).
            if (longValue(tick, "hook_budget_exceeded") > 0) {
                Object worst = tick.get("worst_hook");
                lines.add(Component.translatable(KEY_PREFIX + "tick_hooks",
                        longValue(tick, "hook_exceeded_begin"),
                        longValue(tick, "hook_exceeded_phase"),
                        longValue(tick, "hook_exceeded_end"),
                        Component.literal(String.format(java.util.Locale.ROOT, "%.1f",
                                longValue(tick, "worst_hook_ns") / 1_000.0)),
                        Component.literal(worst instanceof String name && !name.isEmpty()
                                ? name : "?")));
            }
        }

        appendInstrumentation(lines, instrumentation);

        Map<String, Object> probes = mapValue(nativeStatus, "probes");
        if (probes != null) {
            lines.add(Component.translatable(KEY_PREFIX + "probes",
                    longValue(probes, "records_consumed"), longValue(probes, "records_lost")));
            lines.add(Component.translatable(KEY_PREFIX + "native_memory",
                    longValue(probes, "native_bytes") / 1024L,
                    longValue(probes, "native_limit_bytes") / (1024L * 1024L)));
        }

        Map<String, Object> profiler = mapValue(nativeStatus, "profiler");
        if (profiler != null) {
            appendProfiler(lines, profiler);
        }

        Object components = nativeStatus.get("components");
        if (components instanceof List<?> list && !list.isEmpty()) {
            lines.add(Component.translatable(KEY_PREFIX + "components"));
            for (Object element : list) {
                if (element instanceof Map<?, ?> component) {
                    lines.add(describeComponent(component));
                }
            }
        }
        return lines;
    }

    /** Une ligne par sous-système ayant connu une panic native (R-523, ADR-110). */
    private static void appendSubsystems(List<Component> lines, Map<String, Object> status) {
        if (!(status.get("subsystems") instanceof List<?> faults)) {
            return;
        }
        for (Object element : faults) {
            if (element instanceof Map<?, ?> fault) {
                String key = Boolean.TRUE.equals(fault.get("disabled"))
                        ? "subsystem_disabled" : "subsystem_panics";
                lines.add(Component.translatable(KEY_PREFIX + key,
                        Component.translatable("rustforgex.subsystem." + fault.get("name")),
                        String.valueOf(fault.get("panics")),
                        String.valueOf(fault.get("last_entry"))));
            }
        }
    }

    /**
     * Ajoute les lignes décrivant l'instrumentation du bytecode (C-04).
     *
     * <p>Un transformateur qui ne pose aucune sonde et un transformateur absent
     * produisent le même silence dans le reste du rapport : le profiler suit zéro unité
     * de travail dans les deux cas. Cette ligne est ce qui les distingue, et c'est la
     * raison d'être de {@link Instrumentation.State}.
     *
     * <p>Quand l'instrumentation n'est pas armée, le message dit ce qui manque
     * <strong>et</strong> que le jeu n'est pas affecté.
     */
    private static void appendInstrumentation(
            List<Component> lines, Instrumentation.View instrumentation) {
        if (instrumentation == null) {
            return;
        }
        if (!instrumentation.armed()) {
            lines.add(Component.translatable(KEY_PREFIX + "instrumentation_inactive",
                    instrumentation.state().name()));
            return;
        }
        lines.add(Component.translatable(KEY_PREFIX + "instrumentation",
                instrumentation.classesSeen(), instrumentation.methodsProbed()));

        // Un échec de transformation n'est pas le fonctionnement normal : il ne
        // s'affiche que lorsqu'il se produit (FM-09).
        long failures = instrumentation.transformFailures();
        if (failures > 0) {
            lines.add(Component.translatable(
                    KEY_PREFIX + "instrumentation_failures", failures));
        }
    }

    /**
     * Ajoute les lignes décrivant le profiler (C-05).
     *
     * <p>Le coût du profilage n'est affiché que lorsqu'il a effectivement été mesuré :
     * un profiler qui n'a rien vu passer afficherait sinon « 0,00 % », ce qui se lirait
     * comme une mesure alors que ce n'en est pas une (R-660).
     */
    private static void appendProfiler(List<Component> lines, Map<String, Object> profiler) {
        lines.add(Component.translatable(KEY_PREFIX + "profiler",
                stringValue(profiler, "level"),
                longValue(profiler, "workloads_tracked")));

        boolean measured = longValue(profiler, "records_ingested") > 0
                || longValue(profiler, "samples_ingested") > 0;
        lines.add(measured
                ? Component.translatable(KEY_PREFIX + "profiler_overhead",
                        percent(longValue(profiler, "overhead_pct_x100")),
                        percent(longValue(profiler, "mspt_pct_x100")))
                : Component.translatable(KEY_PREFIX + "profiler_overhead_unknown"));

        appendBaseline(lines, profiler);

        // Évictions, collisions et enregistrements orphelins ne sont pas le
        // fonctionnement normal : ils ne s'affichent que lorsqu'ils se produisent.
        long evictions = longValue(profiler, "evictions");
        long collisions = longValue(profiler, "collisions");
        long unknown = longValue(profiler, "records_unknown");
        if (evictions > 0 || collisions > 0 || unknown > 0) {
            lines.add(Component.translatable(
                    KEY_PREFIX + "profiler_anomalies", evictions, collisions, unknown));
        }
    }

    /**
     * Ajoute la ligne du coût mesuré par mise en pause (PARTIE 12.4, R-770).
     *
     * <p>C'est la seule ligne qui réponde vraiment à « combien est-ce que je coûte ? ».
     * Les compteurs de la ligne précédente ne voient que le temps passé dans le code
     * natif ; celle-ci compare la durée d'un tick avec et sans profilage, et voit donc
     * aussi le coût des appels injectés dans le bytecode.
     *
     * <p>Tant qu'aucune pause n'a abouti, la ligne annonce l'attente et le nombre de
     * ticks restants. Elle n'annonce jamais un coût nul : ne pas savoir n'est pas la
     * même chose que ne rien coûter.
     */
    private static void appendBaseline(List<Component> lines, Map<String, Object> profiler) {
        long measurements = longValue(profiler, "baseline_measurements");
        if (measurements == 0) {
            lines.add(Component.translatable(KEY_PREFIX + "profiler_baseline_pending",
                    longValue(profiler, "baseline_ticks_until_pause")));
            return;
        }
        lines.add(Component.translatable(KEY_PREFIX + "profiler_baseline",
                micros(longValue(profiler, "baseline_overhead_ns")),
                percent(longValue(profiler, "baseline_overhead_pct_x100")),
                longValue(profiler, "baseline_cycles"),
                longValue(profiler, "baseline_tick")));
    }

    /**
     * Met en forme une durée en nanosecondes, exprimée en microsecondes.
     *
     * <p>La microseconde est l'échelle du surcoût d'un tick : l'afficher en
     * nanosecondes donnerait six chiffres illisibles, en millisecondes un zéro.
     */
    private static String micros(long nanos) {
        return String.format(Locale.ROOT, "%d.%03d", nanos / 1_000L, nanos % 1_000L);
    }

    /**
     * Met en forme un pourcentage transmis en centièmes.
     *
     * <p>Le blob de statut ne transporte que des entiers : le lecteur CBOR ne décode
     * volontairement aucun flottant.
     */
    private static String percent(long hundredths) {
        return String.format(Locale.ROOT, "%d.%02d", hundredths / 100L, hundredths % 100L);
    }

    /** Libellé d'état, sous forme de composant traduit. */
    private static Component stateLabel(Bootstrap.Report report, boolean observeOnly) {
        if (observeOnly) {
            return Component.translatable("rustforgex.state.observe_only");
        }
        return switch (report.state()) {
            case READY -> Component.translatable("rustforgex.state.ready");
            case DEGRADED -> Component.translatable("rustforgex.state.degraded");
            case DISABLED -> Component.translatable("rustforgex.state.disabled");
            default -> Component.literal(report.state().name());
        };
    }

    /** Ajoute les lignes décrivant la machine, en distinguant mesuré et non mesuré. */
    private static void appendHardware(
            List<Component> lines, Map<String, Object> hardware, Map<String, Object> coverage) {

        lines.add(Component.translatable(KEY_PREFIX + "cores",
                longValue(hardware, "physical_cores"), longValue(hardware, "logical_cores")));

        if (measured(coverage, "mem_total")) {
            long bytes = longValue(hardware, "mem_total_bytes");
            lines.add(Component.translatable(
                    KEY_PREFIX + "memory", bytes / (1024L * 1024L * 1024L)));
        } else {
            lines.add(Component.translatable(KEY_PREFIX + "memory_unknown"));
        }

        // Un champ non sondé n'est pas affiché du tout : mieux vaut une ligne absente
        // qu'une ligne annonçant zéro.
        if (measured(coverage, "l3")) {
            lines.add(Component.translatable(KEY_PREFIX + "l3", longValue(hardware, "l3_bytes") / 1024L));
        }
        if (measured(coverage, "numa")) {
            lines.add(Component.translatable(KEY_PREFIX + "numa", longValue(hardware, "numa_nodes")));
        }

        Map<String, Object> simd = mapValue(hardware, "simd");
        if (simd != null) {
            List<String> sets = new ArrayList<>();
            for (String name : List.of("sse2", "avx2", "avx512", "neon")) {
                if (Boolean.TRUE.equals(simd.get(name))) {
                    sets.add(name.toUpperCase(Locale.ROOT));
                }
            }
            lines.add(sets.isEmpty()
                    ? Component.translatable(KEY_PREFIX + "simd_none")
                    : Component.translatable(KEY_PREFIX + "simd", String.join(" ", sets)));
        }

        lines.add(measured(coverage, "ffi_call")
                ? Component.translatable(KEY_PREFIX + "ffi_call", longValue(hardware, "jni_call_ns"))
                : Component.translatable(KEY_PREFIX + "ffi_call_unknown"));
        lines.add(measured(coverage, "ffi_transfer")
                ? Component.translatable(
                        KEY_PREFIX + "ffi_transfer", longValue(hardware, "ffi_batch_ns_per_kb"))
                : Component.translatable(KEY_PREFIX + "ffi_transfer_unknown"));
    }

    private static Component describeComponent(Map<?, ?> component) {
        Component state = Boolean.TRUE.equals(component.get("active"))
                ? Component.translatable(KEY_PREFIX + "component_active")
                : Component.translatable(KEY_PREFIX + "component_inactive");
        return Component.translatable(KEY_PREFIX + "component",
                String.valueOf(component.get("id")),
                String.valueOf(component.get("name")),
                String.valueOf(component.get("maturity")),
                state);
    }

    private static boolean measured(Map<String, Object> coverage, String key) {
        return coverage != null && Boolean.TRUE.equals(coverage.get(key));
    }

    private static long longValue(Map<String, Object> table, String key) {
        Object v = table == null ? null : table.get(key);
        return v instanceof Long n ? n : 0L;
    }

    private static String stringValue(Map<String, Object> table, String key) {
        Object v = table == null ? null : table.get(key);
        return v instanceof String s ? s : "?";
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> mapValue(Map<String, Object> parent, String key) {
        Object v = parent == null ? null : parent.get(key);
        return v instanceof Map ? (Map<String, Object>) v : null;
    }
}
