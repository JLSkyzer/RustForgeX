package audit;

/**
 * Exception levee puis rattrapee dans la meme methode (audit de l'analyseur, constat 9) :
 * la valeur levee ressort par le gestionnaire, ou elle peut etre publiee. Le bouchon
 * `java/lang/Throwable` de `classes/stubs` rend son constructeur lisible.
 */
public class Caught {

    static Object sink;

    static void catchThrowable() {
        Flaw f = new Flaw();
        try {
            throw f;
        } catch (Throwable t) {
            sink = t;
        }
        f.value = 1;
    }

    static void catchAndStore() {
        Flaw f = new Flaw();
        Object[] box = new Object[1];
        try {
            throw f;
        } catch (Throwable t) {
            box[0] = t;
        }
        sink = box[0];
        f.value = 1;
    }

    static void raise(Flaw f) {
        try {
            throw f;
        } catch (Throwable t) {
            sink = t;
        }
    }

    /** L'appele leve son parametre et le rattrape lui-meme. */
    static void calleeCatches() {
        Flaw f = new Flaw();
        raise(f);
        f.value = 1;
    }
}

class Flaw extends Throwable {
    int value;
}
