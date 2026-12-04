package dev.rustforgex.gametest;

import dev.rustforgex.forge.EventListenerInventory;
import dev.rustforgex.forge.EventObserver;
import java.util.List;
import net.minecraft.gametest.framework.GameTest;
import net.minecraft.gametest.framework.GameTestHelper;
import net.minecraftforge.event.TickEvent;
import net.minecraftforge.gametest.GameTestHolder;
import net.minecraftforge.gametest.PrefixGameTestTemplate;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * C-06, étape 2, dans le jeu : le module {@code eventbus} chargé par ModLauncher doit
 * rester lisible, ce qu'un test hors jeu ne montre pas.
 */
@GameTestHolder("rustforgex")
@PrefixGameTestTemplate(false)
public final class EventListenerGameTests {

    private static final Logger LOGGER = LoggerFactory.getLogger("rustforgex");

    private EventListenerGameTests() {
    }

    @GameTest(template = "empty")
    public static void theForgeBusListenersAreReadable(GameTestHelper helper) {
        EventListenerInventory.Snapshot snapshot = EventObserver.onForgeBus()
                .listeners(List.of(TickEvent.ServerTickEvent.class), name -> {
                    int slash = name.lastIndexOf('/');
                    return slash < 0 ? "unknown" : name.substring(0, slash);
                });
        helper.assertTrue(snapshot.readable(), "bus illisible : " + snapshot.failure());
        List<EventListenerInventory.Handler> handlers = snapshot.chains().get(0).handlers();
        LOGGER.info("GameTest C-06 : {} gestionnaires de ServerTickEvent : {}",
                handlers.size(), handlers);
        helper.assertTrue(!handlers.isEmpty(), "aucun gestionnaire de tick");
        helper.assertTrue(handlers.stream().allMatch(h -> h.priority() != null),
                "une priorité n'est pas marquée");
        helper.assertTrue(handlers.stream().noneMatch(h -> h.target().equals("unknown")),
                "un gestionnaire sans cible");
        helper.succeed();
    }
}
