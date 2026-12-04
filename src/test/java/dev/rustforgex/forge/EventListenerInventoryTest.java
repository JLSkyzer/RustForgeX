package dev.rustforgex.forge;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.ArrayList;
import java.util.List;
import net.minecraftforge.eventbus.api.BusBuilder;
import net.minecraftforge.eventbus.api.Event;
import net.minecraftforge.eventbus.api.EventPriority;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.eventbus.api.SubscribeEvent;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** C-06, étape 2, contre un vrai bus d'événements, hors du jeu. */
class EventListenerInventoryTest {

    /** Événement d'essai ; public avec un constructeur nu, comme Forge l'exige. */
    public static class Probe extends Event {
        /** Constructeur exigé par le bus. */
        public Probe() {
        }
    }

    /** Gestionnaires déclarés par annotation. */
    public static final class Annotated {
        final List<String> calls;

        Annotated(List<String> calls) {
            this.calls = calls;
        }

        /** Gestionnaire de priorité haute. */
        @SubscribeEvent(priority = EventPriority.HIGH)
        public void high(Probe event) {
            calls.add("high");
        }
    }

    private static List<String> expectedOrder(EventListenerInventory.Chain chain) {
        List<String> order = new ArrayList<>();
        for (EventListenerInventory.Handler handler : chain.handlers()) {
            order.add(handler.priority() + " " + handler.owner());
        }
        return order;
    }

    @Test
    @DisplayName("R-330 : l'ordre relevé est celui des appels, priorités mêlées")
    void theInventoryMatchesTheDispatchOrder() {
        IEventBus bus = BusBuilder.builder().build();
        List<String> calls = new ArrayList<>();
        bus.addListener(EventPriority.LOWEST, false, Probe.class, e -> calls.add("lowest"));
        bus.addListener(EventPriority.NORMAL, false, Probe.class, e -> calls.add("normal 1"));
        bus.register(new Annotated(calls));
        bus.addListener(EventPriority.NORMAL, false, Probe.class, e -> calls.add("normal 2"));
        bus.addListener(EventPriority.HIGHEST, false, Event.class, e -> calls.add("highest"));

        EventListenerInventory.Snapshot snapshot = EventListenerInventory.read(
                bus, List.of(Probe.class),
                internal -> internal.startsWith("dev/rustforgex/forge/") ? "here" : "unknown");

        assertTrue(snapshot.readable(), String.valueOf(snapshot.failure()));
        bus.post(new Probe());
        assertEquals(List.of("highest", "high", "normal 1", "normal 2", "lowest"), calls);
        EventListenerInventory.Chain chain = snapshot.chains().get(0);
        assertEquals(List.of("HIGHEST here", "HIGH here", "NORMAL here", "NORMAL here",
                "LOWEST here"), expectedOrder(chain));
        assertEquals(Annotated.class.getName(), chain.handlers().get(1).target());
        // Une lambda est rattachée à la classe qui l'a écrite, sans adresse de classe.
        String lambda = chain.handlers().get(2).target();
        assertTrue(lambda.startsWith(getClass().getName()), lambda);
        assertFalse(lambda.contains("/"), lambda);

        // La lecture n'a rien changé : même ordre au second envoi.
        calls.clear();
        bus.post(new Probe());
        assertEquals(List.of("highest", "high", "normal 1", "normal 2", "lowest"), calls);
    }

    @Test
    @DisplayName("Un bus illisible se dit, sans lever")
    void anUnreadableBusIsReported() {
        IEventBus other = (IEventBus) java.lang.reflect.Proxy.newProxyInstance(
                getClass().getClassLoader(), new Class<?>[] {IEventBus.class},
                (proxy, method, args) -> null);
        EventListenerInventory.Snapshot snapshot =
                EventListenerInventory.read(other, List.of(Probe.class), name -> name);
        assertFalse(snapshot.readable());
        assertTrue(snapshot.chains().isEmpty());
    }

    @Test
    @DisplayName("Le JSON échappe les chaînes et dit une priorité absente")
    void jsonIsEscaped() {
        String json = EventListenerInventory.toJson(new EventListenerInventory.Snapshot(null,
                List.of(new EventListenerInventory.Chain("a.\"B\"", List.of(
                        new EventListenerInventory.Handler(0, null, "m", "c\\d"))))));
        assertTrue(json.contains("\"a.\\\"B\\\"\""), json);
        assertTrue(json.contains("\"priority\":null"), json);
        assertTrue(json.contains("c\\\\d"), json);
        assertNull(new EventListenerInventory.Snapshot(null, List.of()).failure());
    }
}
