package dev.rustforgex.snapshot;

/**
 * Les deux premiers champs de toute capture. La disposition n'est ni persistée ni encore
 * lue par le côté natif : elle sera figée avec IF-05 (ADR-099).
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}.
 */
final class SnapshotLayout {

    static final int SCHEMA = 1;
    static final int KIND_ENTITY_SET = 1;
    static final int KIND_BLOCK_REGION = 2;

    private SnapshotLayout() {
    }
}
