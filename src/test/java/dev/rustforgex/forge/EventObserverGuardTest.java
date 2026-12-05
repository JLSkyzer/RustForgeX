package dev.rustforgex.forge;

import static org.junit.jupiter.api.Assertions.assertDoesNotThrow;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import net.minecraftforge.eventbus.api.BusBuilder;
import net.minecraftforge.eventbus.api.Event;
import net.minecraftforge.eventbus.api.IEventBus;
import org.junit.jupiter.api.DisplayName;
import org.junit.jupiter.api.Test;

/** C-06, FM-02 : un défaut de l'observation ne remonte jamais dans la distribution de Forge. */
class EventObserverGuardTest {

    /** Événement d'un mod dont l'interrogation échoue. */
    public static class Hostile extends Event {
        @Override
        public boolean hasResult() {
            throw new IllegalStateException("événement d'un mod");
        }
    }

    @Test
    @DisplayName("Une exception à la clôture est comptée, puis l'observation se retire")
    void aFailingListenerNeverBreaksTheDispatch() {
        IEventBus bus = BusBuilder.builder().build();
        EventObserver observer = new EventObserver(bus);
        observer.start();
        // En jeu, le premier tick serveur ; le construire demanderait Minecraft.
        observer.recognize(Thread.currentThread());

        for (int i = 0; i < HookGuard.DISABLE_THRESHOLD; i++) {
            assertDoesNotThrow(() -> bus.post(new Hostile()), "passage " + i);
        }
        assertEquals(HookGuard.DISABLE_THRESHOLD, observer.guard().failures());
        assertTrue(observer.guard().disabled());

        long seen = observer.table().dispatched();
        assertDoesNotThrow(() -> bus.post(new Hostile()));
        assertEquals(seen, observer.table().dispatched(), "plus rien n'est observé");
        assertEquals(HookGuard.DISABLE_THRESHOLD, observer.guard().failures());
    }
}
