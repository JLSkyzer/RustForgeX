package dev.rustforgex.snapshot;

/**
 * Ce qu'une capture d'entités demande au monde, en lecture seule.
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}.
 */
public interface EntitySource {

    /** @return {@code true} sur le fil propriétaire du monde */
    boolean onOwnerThread();

    /** @return {@code true} si l'identifiant désigne une entité présente et chargée */
    boolean isPresent(int entityId);

    /**
     * Remplit {@code row} avec les valeurs de l'entité.
     *
     * @return {@code false} si l'entité a été retirée entre-temps (FM-26) ; {@code row} est
     *     alors ignorée
     */
    boolean read(int entityId, EntityRow row);
}
