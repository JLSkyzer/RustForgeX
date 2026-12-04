package dev.rustforgex.forge;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.UnaryOperator;
import net.minecraftforge.eventbus.api.EventListenerHelper;
import net.minecraftforge.eventbus.api.EventPriority;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.eventbus.api.IEventListener;

/**
 * C-06, étape 2 : pour un type d'événement, quels gestionnaires, dans quel ordre, à
 * quelle priorité et de quel mod.
 *
 * <p>Composant : C-06. Cahier des charges : PARTIE 5.6 (étapes 1 et 3), R-330, INV-12.
 * Conception : {@code docs/design/C-06-event-observer.md}. Décision : ADR-098.
 * Maturité : {@code EXPERIMENTAL}.
 *
 * <p><strong>Lecture seule.</strong> Deux champs privés d'{@code EventBus} sont lus
 * ({@code busID} et la table des cibles enregistrées) ; rien n'est enveloppé, ajouté ni
 * retiré. Le reste passe par l'API publique : le tableau ordonné d'une
 * {@code ListenerList} porte lui-même les repères de priorité. Si une version
 * d'{@code eventbus} change ses champs, le relevé se dit illisible et rien d'autre n'en
 * souffre.
 */
public final class EventListenerInventory {

    /**
     * Un gestionnaire à sa place.
     *
     * @param position rang dans l'ordre d'appel, à partir de 0
     * @param priority priorité, ou {@code null} si le bus ne la marque pas
     * @param owner mod de la cible enregistrée, {@code unknown} faute de mieux
     * @param target classe de la cible enregistrée (objet, classe ou lambda), ou
     *     {@code unknown}
     */
    public record Handler(int position, EventPriority priority, String owner, String target) {
    }

    /**
     * Les gestionnaires d'un type d'événement.
     *
     * @param eventType nom de la classe d'événement
     * @param handlers dans l'ordre d'appel
     */
    public record Chain(String eventType, List<Handler> handlers) {
    }

    /**
     * Le relevé d'un bus.
     *
     * @param failure ce qui a empêché de lire, ou {@code null}
     * @param chains une chaîne par type demandé ; vide si le bus est illisible
     */
    public record Snapshot(String failure, List<Chain> chains) {

        /** @return {@code true} si le bus a pu être lu */
        public boolean readable() {
            return failure == null;
        }
    }

    private static final String UNKNOWN = "unknown";

    private EventListenerInventory() {
    }

    /**
     * Relève les gestionnaires des types donnés. Ne lève pas pour un bus illisible.
     *
     * @param bus bus à lire
     * @param eventTypes types d'événements, en général ceux que l'étape 1 a vus passer
     * @param ownerOf mod d'une classe, par son nom interne
     * @return le relevé
     */
    public static Snapshot read(
            IEventBus bus, List<Class<?>> eventTypes, UnaryOperator<String> ownerOf) {
        try {
            int busId = (Integer) field(bus, "busID");
            Map<IEventListener, Object> targets = targets((Map<?, ?>) field(bus, "listeners"));
            List<Chain> chains = new ArrayList<>(eventTypes.size());
            for (Class<?> type : eventTypes) {
                IEventListener[] ordered =
                        EventListenerHelper.getListenerList(type).getListeners(busId);
                chains.add(new Chain(type.getName(), handlers(ordered, targets, ownerOf)));
            }
            return new Snapshot(null, List.copyOf(chains));
        } catch (ReflectiveOperationException | RuntimeException | LinkageError e) {
            return new Snapshot(e.getClass().getSimpleName() + " : " + e.getMessage(),
                    List.of());
        }
    }

    private static Object field(Object bus, String name) throws ReflectiveOperationException {
        Field field = bus.getClass().getDeclaredField(name);
        field.setAccessible(true);
        return field.get(bus);
    }

    /** Retourne la table du bus : de chaque auditeur vers ce qui l'a enregistré. */
    private static Map<IEventListener, Object> targets(Map<?, ?> registered) {
        Map<IEventListener, Object> targets = new IdentityHashMap<>();
        for (Map.Entry<?, ?> entry : registered.entrySet()) {
            for (Object listener : (List<?>) entry.getValue()) {
                targets.put((IEventListener) listener, entry.getKey());
            }
        }
        return targets;
    }

    private static List<Handler> handlers(IEventListener[] ordered,
            Map<IEventListener, Object> targets, UnaryOperator<String> ownerOf) {
        List<Handler> handlers = new ArrayList<>(ordered.length);
        EventPriority priority = null;
        for (IEventListener listener : ordered) {
            // Le bus glisse la priorité elle-même dans la chaîne, avant ses auditeurs.
            if (listener instanceof EventPriority marker) {
                priority = marker;
                continue;
            }
            Object target = targets.get(listener);
            String name = target == null ? UNKNOWN : className(target);
            String owner = target == null ? UNKNOWN : ownerOf.apply(name.replace('.', '/'));
            handlers.add(new Handler(handlers.size(), priority, owner, name));
        }
        return List.copyOf(handlers);
    }

    /** Classe d'une cible, sans le suffixe d'adresse d'une classe cachée (lambda). */
    private static String className(Object target) {
        Class<?> type = target instanceof Class<?> declared ? declared : target.getClass();
        String name = type.getName();
        int hidden = name.indexOf('/');
        return hidden < 0 ? name : name.substring(0, hidden);
    }

    /**
     * @param snapshot un relevé
     * @return le relevé en JSON, une chaîne par ligne
     */
    public static String toJson(Snapshot snapshot) {
        StringBuilder json = new StringBuilder("{\"schema\":1,\"failure\":");
        json.append(snapshot.failure() == null ? "null" : quote(snapshot.failure()));
        json.append(",\"events\":[");
        String separator = "\n";
        for (Chain chain : snapshot.chains()) {
            json.append(separator).append("{\"type\":").append(quote(chain.eventType()))
                    .append(",\"handlers\":[");
            String between = "";
            for (Handler handler : chain.handlers()) {
                json.append(between)
                        .append("{\"position\":").append(handler.position())
                        .append(",\"priority\":")
                        .append(handler.priority() == null
                                ? "null" : quote(handler.priority().name()))
                        .append(",\"owner\":").append(quote(handler.owner()))
                        .append(",\"target\":").append(quote(handler.target()))
                        .append('}');
                between = ",";
            }
            json.append("]}");
            separator = ",\n";
        }
        return json.append("\n]}\n").toString();
    }

    private static String quote(String text) {
        StringBuilder quoted = new StringBuilder("\"");
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '"' || c == '\\') {
                quoted.append('\\').append(c);
            } else if (c < 0x20) {
                quoted.append(String.format(java.util.Locale.ROOT, "\\u%04x", (int) c));
            } else {
                quoted.append(c);
            }
        }
        return quoted.append('"').toString();
    }
}
