package audit;

/**
 * Initialiseurs statiques qu'il est inutile d'explorer (ADR-114) : une unite dont les
 * effets sont deja inconnus n'a rien a en apprendre, mais ne doit pas pour autant les
 * perdre.
 */
public class Skips {

    static int count;
    static int[] shared = new int[1];

    interface Hook {
        void run();
    }

    /** Initialiseur aux effets connus. */
    static final class Clean {
        static int value;
        static {
            Skips.count = 1;
        }
    }

    /** Initialiseur qui rend l'unite inconnue : appel par une interface. */
    static final class Opaque {
        static int value;
        static {
            Hook hook = null;
            hook.run();
        }
    }

    /** Initialiseur qui prend un verrou, apres un appel qui rend l'unite inconnue. */
    static final class Locking {
        static int value;
        static {
            synchronized (Skips.shared) {
                Skips.shared[0] = 2;
            }
        }
    }

    static int clean() {
        return Clean.value;
    }

    static int unknownBeforeInitializer(Hook hook) {
        hook.run();
        return Locking.value;
    }

    static int unknownInsideInitializer() {
        return Opaque.value + Locking.value;
    }

    /** Le corps de la lambda ne s'execute pas ici : l'unite reste a explorer. */
    static int unknownInLambdaOnly(Hook hook) {
        Runnable later = () -> hook.run();
        return Clean.value;
    }
}
