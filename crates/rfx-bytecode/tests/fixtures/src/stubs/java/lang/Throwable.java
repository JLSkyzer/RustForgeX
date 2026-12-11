package java.lang;

/**
 * Bouchon ecrit pour ce projet : un `Throwable` dont le constructeur ne publie pas `this`
 * (comme celui du JDK avec `writableStackTrace = false`). Aucun code du JDK n'est repris.
 */
public class Throwable {
    public Throwable() {
    }
}
