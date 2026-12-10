package dev.rustforgex.diag;

import com.mojang.logging.LogUtils;

import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Consumer;

/**
 * C-35, C-27 : suit les pannes par sous-système que publie le natif, les journalise avec
 * leur contexte et arrête côté Java ce qui est désactivé.
 *
 * <p>Cahier des charges : R-523. Décision : ADR-110. Maturité : {@code STABLE}.
 */
public final class SubsystemWatch {

    private static final org.slf4j.Logger LOGGER = LogUtils.getLogger();

    private final Consumer<String> stop;
    private final Map<String, Long> seen = new HashMap<>();
    private final Set<String> disabled = ConcurrentHashMap.newKeySet();

    /**
     * @param stop arrête côté Java le sous-système nommé ; appelé une fois par nom
     */
    public SubsystemWatch(Consumer<String> stop) {
        this.stop = stop;
    }

    /**
     * Lit la liste {@code subsystems} d'un statut natif décodé.
     *
     * @param status statut, ou {@code null} s'il est indisponible
     */
    public synchronized void observe(Map<String, Object> status) {
        if (status == null || !(status.get("subsystems") instanceof List<?> faults)) {
            return;
        }
        for (Object element : faults) {
            if (element instanceof Map<?, ?> fault && fault.get("name") instanceof String name) {
                observe(name, fault);
            }
        }
    }

    /**
     * @param name nom du sous-système
     * @return {@code true} s'il a été vu désactivé
     */
    public boolean disabled(String name) {
        return disabled.contains(name);
    }

    private void observe(String name, Map<?, ?> fault) {
        long panics = fault.get("panics") instanceof Long n ? n : 0L;
        if (panics > seen.getOrDefault(name, 0L)) {
            seen.put(name, panics);
            LOGGER.warn("RUSTFORGE-X : {} panic(s) native(s) dans le sous-système « {} », la "
                    + "dernière au point d'entrée {} : {}. Le jeu n'est pas affecté.",
                    panics, name, fault.get("last_entry"), fault.get("last_message"));
        }
        if (!Boolean.TRUE.equals(fault.get("disabled")) || !disabled.add(name)) {
            return;
        }
        LOGGER.warn("RUSTFORGE-X : sous-système « {} » désactivé pour la partie après {} "
                + "panics (runtime.panic_threshold). Les autres continuent, le jeu tourne "
                + "normalement.", name, panics);
        try {
            stop.accept(name);
        } catch (RuntimeException | LinkageError e) {
            // Le natif refuse déjà ses appels : le jeu continue même si l'arrêt échoue.
            LOGGER.warn("RUSTFORGE-X : arrêt du sous-système « {} » incomplet ({}). Le jeu "
                    + "n'est pas affecté.", name, e.toString());
        }
    }
}
