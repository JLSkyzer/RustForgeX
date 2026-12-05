package audit;

/**
 * Methodes `ACC_SYNCHRONIZED` (audit de l'analyseur, constat 7) : elles prennent un
 * verrou sans aucun `monitorenter` dans leur code.
 */
public class Synced {

    static int total;

    synchronized void instance() {
    }

    static synchronized void statics() {
        total = 1;
    }

    /** La methode synchronisee est appelee, sur un objet partage ou local. */
    static void callsStatics() {
        statics();
    }

    static void callsInstance() {
        Synced s = new Synced();
        s.instance();
    }

    /** Temoin : aucun verrou. */
    static void plain() {
        total = 2;
    }
}
