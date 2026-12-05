package audit;

/**
 * Reference relue d'un conteneur local (audit de l'analyseur, constat 3) : ce qui a ete
 * range dans un tableau ou un objet local ressort par une lecture, et peut alors etre
 * publie. Chaque methode statique sans parametre est une racine.
 */
public class Containers {

    static Object sink;
    Object ref;

    static void publish(Object o) {
        Object[] t = new Object[1];
        t[0] = o;
        sink = t[0];
    }

    /** L'appele publie son parametre a travers un tableau local. */
    static void throughCallee() {
        int[] a = new int[1];
        publish(a);
        a[0] = 1;
    }

    /** La meme chose dans une seule methode, par un tableau. */
    static void throughArray() {
        int[] a = new int[1];
        Object[] t = new Object[1];
        t[0] = a;
        sink = t[0];
        a[0] = 1;
    }

    /** La meme chose par le champ d'un objet local. */
    static void throughField() {
        int[] a = new int[1];
        Containers holder = new Containers();
        holder.ref = a;
        sink = holder.ref;
        a[0] = 1;
    }

    static void publishFirst(Object[] t) {
        sink = t[0];
    }

    /** Le conteneur reste local, mais l'appele en sort ce qu'il contient. */
    static void calleeReadsContents() {
        int[] a = new int[1];
        Object[] t = new Object[1];
        t[0] = a;
        publishFirst(t);
        a[0] = 1;
    }

    static void forwardContents(Object[] t) {
        publishFirst(t);
    }

    /** La lecture a lieu deux appels plus bas. */
    static void calleeOfCalleeReadsContents() {
        int[] a = new int[1];
        Object[] t = new Object[1];
        t[0] = a;
        forwardContents(t);
        a[0] = 1;
    }

    static Object first(Object[] t) {
        return t[0];
    }

    /** L'appele rend un element ; l'appelant le publie. */
    static void calleeReturnsContents() {
        int[] a = new int[1];
        Object[] t = new Object[1];
        t[0] = a;
        sink = first(t);
        a[0] = 1;
    }

    /** Deux niveaux de conteneurs. */
    static void nested() {
        int[] a = new int[1];
        Object[] inner = new Object[1];
        inner[0] = a;
        Object[] outer = new Object[1];
        outer[0] = inner;
        sink = ((Object[]) outer[0])[0];
        a[0] = 1;
    }

    /** Rien n'est relu du conteneur : le tableau range reste local. */
    static void keptInside() {
        int[] a = new int[1];
        Object[] t = new Object[1];
        t[0] = a;
        a[0] = 1;
    }

    static void fill(Object[] t) {
        t[0] = null;
    }

    /** L'appele ecrit dans le conteneur sans rien en sortir. */
    static void calleeOnlyWrites() {
        int[] a = new int[1];
        Object[] t = new Object[1];
        t[0] = a;
        fill(t);
        a[0] = 1;
    }
}
