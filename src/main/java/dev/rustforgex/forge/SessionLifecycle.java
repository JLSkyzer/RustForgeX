package dev.rustforgex.forge;

/**
 * C-01 : dit quand l'arrêt d'un serveur est celui du processus.
 *
 * <p>Cahier des charges : PARTIE 5.1. Maturité : {@code STABLE}.
 *
 * <p>Sur un serveur dédié, l'arrêt du serveur termine le jeu. Sur un client, Forge émet le
 * même événement à chaque monde quitté : le runtime doit alors rester en place, car rien
 * ne pourrait le relancer — les sondes déjà posées dans les classes chargées portent les
 * identifiants de ce runtime-ci. Il ne s'arrête qu'à la fermeture du jeu, après le serveur
 * intégré si un monde est encore ouvert.
 */
public final class SessionLifecycle {

    private final boolean client;
    private boolean serverRunning;
    private boolean closing;

    /** @param client {@code true} sur un client, serveur intégré compris */
    public SessionLifecycle(boolean client) {
        this.client = client;
    }

    /** Un serveur, dédié ou intégré, démarre. */
    public synchronized void serverStarting() {
        serverRunning = true;
    }

    /** @return {@code true} si le runtime doit s'arrêter avec ce serveur */
    public synchronized boolean serverStopping() {
        serverRunning = false;
        return !client || closing;
    }

    /**
     * Le jeu se ferme.
     *
     * @return {@code true} si le runtime doit s'arrêter maintenant : client sans serveur
     *     en marche, aucun autre événement ne viendra
     */
    public synchronized boolean gameShuttingDown() {
        closing = true;
        return client && !serverRunning;
    }
}
