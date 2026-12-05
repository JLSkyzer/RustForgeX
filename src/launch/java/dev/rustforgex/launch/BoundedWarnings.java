package dev.rustforgex.launch;

import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * Dit les premiers échecs d'une série, puis se tait en les laissant aux compteurs.
 *
 * <p>Composant : C-04 (transformation). Maturité : {@code STABLE}. Un défaut qui touche
 * une classe en touche souvent des milliers : sans borne, il noierait le journal ; sans
 * trace, personne ne saurait lequel c'est.
 */
final class BoundedWarnings {

    private final int limit;
    private final Consumer<String> warn;
    private final AtomicLong seen = new AtomicLong();

    BoundedWarnings(int limit, Consumer<String> warn) {
        this.limit = limit;
        this.warn = warn;
    }

    /** @param message construit seulement s'il doit être écrit */
    void report(Supplier<String> message) {
        long count = seen.incrementAndGet();
        if (count > limit) {
            return;
        }
        warn.accept(message.get() + (count == limit
                ? " Les échecs suivants sont seulement comptés (rfx.instr.transform_failures)."
                : ""));
    }
}
