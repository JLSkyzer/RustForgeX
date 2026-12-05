package dev.rustforgex.bridge;

import java.util.Map;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * Lit un statut natif sans jamais lever, et compte ceux qu'il n'a pas pu lire.
 *
 * <p>Composant : C-27 (frontière), pour C-34. Maturité : {@code STABLE}.
 *
 * <p>Un statut manquant fait disparaître en silence les métriques, les résumés de fin et
 * les diagnostics qui en sortent : chaque échec est compté, et le premier est dit.
 */
public final class StatusDecoder {

    private final Consumer<String> warn;
    private final AtomicLong unreadable = new AtomicLong();

    /**
     * @param warn destinataire de l'avertissement, appelé une seule fois
     */
    public StatusDecoder(Consumer<String> warn) {
        this.warn = warn;
    }

    /**
     * @param read relève du blob de statut ; peut lever ou rendre {@code null}
     * @return la table décodée, ou {@code null} si le statut est illisible
     */
    public Map<String, Object> decode(Supplier<byte[]> read) {
        try {
            byte[] blob = read.get();
            if (blob == null || blob.length == 0) {
                return failed("le natif n'a rien rendu");
            }
            Object value = CborReader.decode(blob);
            if (!(value instanceof Map<?, ?>)) {
                return failed(blob.length + " octets qui ne forment pas une table");
            }
            @SuppressWarnings("unchecked")
            Map<String, Object> table = (Map<String, Object>) value;
            return table;
        } catch (CborReader.InvalidCbor | RuntimeException | LinkageError e) {
            return failed(e.toString());
        }
    }

    /** @return les statuts demandés et restés illisibles */
    public long unreadable() {
        return unreadable.get();
    }

    private Map<String, Object> failed(String cause) {
        if (unreadable.incrementAndGet() == 1L) {
            warn.accept("Statut natif illisible (" + cause + ") : les métriques et les "
                    + "diagnostics qui en dépendent manqueront. Les suivants sont comptés sans "
                    + "être répétés ici ; le jeu tourne normalement.");
        }
        return null;
    }
}
