package audit;

import java.util.function.Supplier;

/**
 * Initialisation statique implicite (audit de l'analyseur, constat 6) : `new`,
 * `getstatic`, `putstatic` et `invokestatic` peuvent executer le `<clinit>` de la classe
 * visee. Chaque initialiseur ecrit un element d'un tableau partage.
 */
public class Inits {

    static int[] shared = new int[1];

    static final class Read {
        static int value;
        static {
            Inits.shared[0] = 1;
        }
    }

    static final class Written {
        static int value;
        static {
            Inits.shared[0] = 2;
        }
    }

    static final class Built {
        static {
            Inits.shared[0] = 3;
        }
    }

    static final class Called {
        static {
            Inits.shared[0] = 4;
        }

        static void run() {
        }
    }

    static class Parent {
        static {
            Inits.shared[0] = 5;
        }
    }

    static final class Child extends Parent {
    }

    /** Une methode par defaut : initialiser une classe qui l'implemente l'initialise. */
    interface Marked {
        int MARK = Inits.shared[0] = 6;

        default void touch() {
        }
    }

    static final class Marker implements Marked {
        static void run() {
        }
    }

    static void callMarker() {
        Marker.run();
    }

    static Runnable referenceStatic() {
        return Called::run;
    }

    static Supplier<Object> referenceConstructor() {
        return Built::new;
    }

    static int readStatic() {
        return Read.value;
    }

    static void writeStatic() {
        Written.value = 1;
    }

    static void construct() {
        new Built();
    }

    static void callStatic() {
        Called.run();
    }

    static void constructChild() {
        new Child();
    }
}
