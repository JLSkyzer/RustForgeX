package dev.rustforgex.commit;

/**
 * R-220 : un applicateur, pour un genre de commande.
 *
 * <p>Composant : C-22. Décision : ADR-097. Maturité : {@code EXPERIMENTAL}.
 *
 * @param <C> genre de commande appliqué
 */
public interface CommandApplier<C extends GameCommand> {

    /** @return {@code true} si tout ce que la commande touche est chargé (R-471) */
    boolean isLoaded(C command);

    /** @return {@code true} si la commande est applicable telle quelle ; sans effet */
    boolean validate(C command);

    /**
     * @return {@code true} si ce genre sait être annulé, y compris après un échec en
     *     cours d'application (R-473) ; dans le doute, {@code false}
     */
    boolean compensable(C command);

    /**
     * Applique la commande.
     *
     * @return de quoi l'annuler, ou {@code null} si elle ne s'annule pas
     */
    Runnable apply(C command);
}
