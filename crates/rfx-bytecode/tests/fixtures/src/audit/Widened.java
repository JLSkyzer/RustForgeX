package audit;

/**
 * Plus de sources que la borne n'en garde : la valeur devient inconnue, et ce qu'elle
 * pouvait etre doit rester tenu pour echappe.
 */
public class Widened {

    static Object sink;

    static int selector;

    static void merged() {
        int k = selector;
        int[] a = new int[1];
        Object o;
        switch (k) {
            case 0: o = a; break;
            case 1: o = new Object(); break;
            case 2: o = new Object(); break;
            case 3: o = new Object(); break;
            case 4: o = new Object(); break;
            case 5: o = new Object(); break;
            default: o = new Object(); break;
        }
        sink = o;
        a[0] = 1;
    }

    static Object pick(Object p, int k) {
        switch (k) {
            case 0: return p;
            case 1: return new Object();
            case 2: return new Object();
            case 3: return new Object();
            case 4: return new Object();
            case 5: return new Object();
            default: return new Object();
        }
    }

    /** L'appele rend son parametre parmi trop de valeurs. */
    static void returnedAmongMany() {
        int[] a = new int[1];
        sink = pick(a, 0);
        a[0] = 1;
    }

    static void publishOneOf(Object p, int k) {
        Object o;
        switch (k) {
            case 0: o = p; break;
            case 1: o = new Object(); break;
            case 2: o = new Object(); break;
            case 3: o = new Object(); break;
            case 4: o = new Object(); break;
            case 5: o = new Object(); break;
            default: o = new Object(); break;
        }
        sink = o;
    }

    /** L'appele publie son parametre parmi trop de valeurs. */
    static void calleePublishesAmongMany() {
        int[] a = new int[1];
        publishOneOf(a, 0);
        a[0] = 1;
    }

    static Object[] wrapTwice(Object p) {
        Object[] in = new Object[1];
        in[0] = p;
        Object[] out = new Object[1];
        out[0] = in;
        return out;
    }

    /** L'appele rend un objet qui en contient un autre, qui contient le parametre. */
    static void returnedNested() {
        int[] a = new int[1];
        sink = wrapTwice(a);
        a[0] = 1;
    }

    static Object[] wrapReversed(Object p) {
        Object[] in = new Object[1];
        Object[] out = new Object[1];
        out[0] = in;
        in[0] = p;
        return out;
    }

    /** La meme chose, les deux rangements dans l'ordre inverse. */
    static void returnedNestedReversed() {
        int[] a = new int[1];
        sink = wrapReversed(a);
        a[0] = 1;
    }
}
