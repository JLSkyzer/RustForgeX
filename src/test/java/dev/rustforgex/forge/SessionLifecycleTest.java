package dev.rustforgex.forge;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

/** C-01 : quitter un monde sur un client n'arrête pas le runtime ; fermer le jeu, si. */
class SessionLifecycleTest {

    @Test
    void aDedicatedServerStopIsFinal() {
        SessionLifecycle server = new SessionLifecycle(false);
        server.serverStarting();
        assertFalse(server.gameShuttingDown(), "l'arrêt du serveur suit, il arrêtera");
        assertTrue(server.serverStopping());
    }

    @Test
    void leavingAWorldOnAClientKeepsTheRuntime() {
        SessionLifecycle client = new SessionLifecycle(true);
        client.serverStarting();
        assertFalse(client.serverStopping(), "premier monde quitté");
        client.serverStarting();
        assertFalse(client.serverStopping(), "second monde quitté");
    }

    @Test
    void closingTheClientFromTheMenuStopsAtOnce() {
        SessionLifecycle client = new SessionLifecycle(true);
        assertTrue(client.gameShuttingDown(), "aucun monde ouvert depuis le lancement");
        SessionLifecycle after = new SessionLifecycle(true);
        after.serverStarting();
        after.serverStopping();
        assertTrue(after.gameShuttingDown(), "après un monde quitté");
    }

    @Test
    void closingTheClientInsideAWorldWaitsForTheServerToStop() {
        SessionLifecycle client = new SessionLifecycle(true);
        client.serverStarting();
        assertFalse(client.gameShuttingDown(), "le serveur intégré tique encore");
        assertTrue(client.serverStopping(), "son arrêt est le dernier");
    }
}
