package dev.rustforgex.diag;

import java.util.Map;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * C-35 : consigne le passage du runtime natif en {@code HALTED} au moment où il a lieu.
 *
 * <p>Cahier des charges : PARTIE 19.6, R-523. Test : T-411. Décision : ADR-091. Maturité :
 * {@code STABLE}.
 *
 * <p>Le natif ne s'arrête qu'à force de panics. Le statut est relu après chaque panic
 * revenue par un code, et à intervalle fixe pour celles des points d'entrée à tableau, qui
 * n'en rendent pas (ADR-107). La lecture prend le verrou du runtime, elle
 * a donc lieu sur l'exécuteur fourni, une seule en attente à la fois.
 */
public final class HaltWatch {

    private static final String HALTED = "HALTED";

    private final Supplier<Map<String, Object>> status;
    private final Executor reader;
    private final Consumer<Incident> incidents;
    private final Runnable stop;
    private final AtomicBoolean pending = new AtomicBoolean();
    private volatile boolean recorded;

    /**
     * @param status relève du statut natif décodé ; peut lever ou rendre {@code null}
     * @param reader exécuteur de la lecture, hors du fil du jeu
     * @param incidents destinataire de l'incident
     */
    public HaltWatch(
            Supplier<Map<String, Object>> status, Executor reader, Consumer<Incident> incidents) {
        this(status, reader, incidents, () -> { });
    }

    /**
     * @param status relève du statut natif décodé ; peut lever ou rendre {@code null}
     * @param reader exécuteur de la lecture, hors du fil du jeu
     * @param incidents destinataire de l'incident
     * @param stop arrêt de ce que le côté Java fait tourner (PARTIE 5.27), appelé une fois
     */
    public HaltWatch(Supplier<Map<String, Object>> status, Executor reader,
            Consumer<Incident> incidents, Runnable stop) {
        this.status = status;
        this.reader = reader;
        this.incidents = incidents;
        this.stop = stop;
    }

    /**
     * Demande une relecture du statut : après une panic rapportée, et à intervalle fixe
     * (ADR-107). Ne lève jamais et ne bloque pas.
     */
    public void afterPanic() {
        if (recorded || !pending.compareAndSet(false, true)) {
            return;
        }
        try {
            reader.execute(this::check);
        } catch (RuntimeException e) {
            // Exécuteur refusé (arrêt de la JVM en cours) : rien à lire.
            pending.set(false);
        }
    }

    private void check() {
        // Libéré avant la lecture : une panic comptée après elle en redemande une.
        pending.set(false);
        try {
            Map<String, Object> now = status.get();
            if (recorded || now == null || !HALTED.equals(now.get("state"))) {
                return;
            }
            recorded = true;
            int panics = now.get("panics") instanceof Long n ? n.intValue() : 0;
            incidents.accept(Incident.runtimeHalted(panics));
            stop.run();
        } catch (RuntimeException | LinkageError e) {
            // Statut illisible : la panic elle-même est déjà consignée.
        }
    }
}
