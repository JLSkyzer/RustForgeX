package audit;

/**
 * References de methode virtuelles liees (audit de l'analyseur, constat 4) : le
 * receveur capture est garde par l'objet cree, qui peut sortir de la methode. javac 17
 * n'emet aucun controle de nullite pour `this::` : aucun appel au JDK ne masque le
 * constat.
 */
public class Bound {

    static Object sink;
    int value;

    private void hidden() {
    }

    void noop() {
    }

    /** Handle `REF_invokeVirtual` vers une methode de la classe. */
    void arm() {
        Runnable r = this::noop;
        sink = r;
    }

    static void boundVirtual() {
        Bound b = new Bound();
        b.arm();
        b.value = 1;
    }

    /** Handle vers une methode privee. */
    void armPrivate() {
        Runnable r = this::hidden;
        sink = r;
    }

    static void boundPrivate() {
        Bound b = new Bound();
        b.armPrivate();
        b.value = 1;
    }

    /** Une methode privee d'interface : le handle designe l'interface. */
    interface Hook {
        private void ping() {
        }

        default void hook() {
            Runnable r = this::ping;
            Bound.sink = r;
        }
    }

    static final class Hooked implements Hook {
        int value;
    }

    static void boundInterface() {
        Hooked h = new Hooked();
        h.hook();
        h.value = 1;
    }

    /** La capture sans publication : elle s'echappe quand meme (ADR-055). */
    Runnable ref() {
        return this::noop;
    }

    static void boundThenDropped() {
        Bound b = new Bound();
        b.ref();
        b.value = 1;
    }
}
