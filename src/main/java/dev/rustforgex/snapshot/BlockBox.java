package dev.rustforgex.snapshot;

/**
 * Une boîte de blocs demandée : son coin le plus bas et ses côtés. La validité se juge à
 * la capture, qui répond par un statut plutôt que par une exception.
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}.
 */
public record BlockBox(int minX, int minY, int minZ, int sizeX, int sizeY, int sizeZ) {
}
