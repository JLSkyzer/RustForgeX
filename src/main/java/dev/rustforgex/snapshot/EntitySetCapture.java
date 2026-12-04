package dev.rustforgex.snapshot;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * Capture d'un ensemble d'entités ({@code ENTITY_SET}), en colonnes : positions, vitesses,
 * boîtes, drapeaux et cibles, écrits dans un tampon fourni par l'appelant.
 *
 * <p>Composant : C-19. Cahier des charges : PARTIE 5.19, R-440, R-443, FM-26, FM-27,
 * T-280 à T-282, T-284. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}. Appelée par
 * personne en jeu.
 *
 * <p>Disposition (schéma 1, petit-boutiste) pour {@code n} entités demandées :
 * {@code u16} schéma, {@code u16} type (1), {@code i32} dimension, {@code i32} n,
 * {@code i32} présentes k ; puis des colonnes de {@code n} places : identifiant
 * ({@code i32}), douze colonnes {@code f64} (x, y, z, vitesse x, y, z, boîte min x, y, z,
 * max x, y, z), drapeaux ({@code i32}), cible ({@code i32}). Les {@code k} premières places
 * sont remplies, les suivantes sont nulles.
 *
 * <p>Une capture n'alloue rien. Une instance sert un seul fil à la fois.
 */
public final class EntitySetCapture {

    /** Octets par entité demandée. */
    public static final int BYTES_PER_ENTITY = 4 + 12 * 8 + 4 + 4;

    static final int HEADER_BYTES = 16;
    private static final int DOUBLE_COLUMNS = 12;

    private final EntityRow row = new EntityRow();

    /**
     * Capture les entités, dans l'ordre demandé, à la position courante de
     * {@code destination}.
     *
     * @param world le monde, lu sur son fil propriétaire
     * @param dimension indice de la dimension, recopié dans l'en-tête
     * @param entityIds les entités demandées
     * @param destination tampon petit-boutiste ; sa position n'avance qu'en cas de succès
     * @return l'issue
     * @throws IllegalArgumentException si le tampon n'est pas petit-boutiste
     */
    public CaptureStatus capture(
            EntitySource world, int dimension, int[] entityIds, ByteBuffer destination) {
        if (destination.order() != ByteOrder.LITTLE_ENDIAN) {
            throw new IllegalArgumentException("tampon petit-boutiste attendu");
        }
        if (!world.onOwnerThread()) {
            return CaptureStatus.OFF_THREAD;
        }
        int requested = entityIds.length;
        if (requested == 0) {
            return CaptureStatus.UNBOUNDED_REGION;
        }
        long total = HEADER_BYTES + (long) requested * BYTES_PER_ENTITY;
        if (destination.remaining() < total) {
            return CaptureStatus.BUDGET_EXCEEDED;
        }
        for (int id : entityIds) {
            if (!world.isPresent(id)) {
                return CaptureStatus.REGION_NOT_LOADED;
            }
        }
        int start = destination.position();
        int ids = start + HEADER_BYTES;
        int doubles = ids + 4 * requested;
        int flags = doubles + 8 * DOUBLE_COLUMNS * requested;
        int targets = flags + 4 * requested;
        int kept = 0;
        for (int id : entityIds) {
            if (world.read(id, row)) {
                destination.putInt(ids + 4 * kept, id);
                writeDoubles(destination, doubles + 8 * kept, 8 * requested);
                destination.putInt(flags + 4 * kept, row.flags);
                destination.putInt(targets + 4 * kept, row.target);
                kept++;
            }
        }
        // FM-26 : les places des entités exclues ne gardent rien de ce qui précédait.
        for (int free = kept; free < requested; free++) {
            destination.putInt(ids + 4 * free, 0);
            for (int column = 0; column < DOUBLE_COLUMNS; column++) {
                destination.putLong(doubles + 8 * (column * requested + free), 0L);
            }
            destination.putInt(flags + 4 * free, 0);
            destination.putInt(targets + 4 * free, 0);
        }
        destination.putShort(start, (short) SnapshotLayout.SCHEMA);
        destination.putShort(start + 2, (short) SnapshotLayout.KIND_ENTITY_SET);
        destination.putInt(start + 4, dimension);
        destination.putInt(start + 8, requested);
        destination.putInt(start + 12, kept);
        destination.position(start + (int) total);
        return CaptureStatus.OK;
    }

    private void writeDoubles(ByteBuffer destination, int offset, int stride) {
        destination.putDouble(offset, row.x);
        destination.putDouble(offset + stride, row.y);
        destination.putDouble(offset + 2 * stride, row.z);
        destination.putDouble(offset + 3 * stride, row.velocityX);
        destination.putDouble(offset + 4 * stride, row.velocityY);
        destination.putDouble(offset + 5 * stride, row.velocityZ);
        destination.putDouble(offset + 6 * stride, row.minX);
        destination.putDouble(offset + 7 * stride, row.minY);
        destination.putDouble(offset + 8 * stride, row.minZ);
        destination.putDouble(offset + 9 * stride, row.maxX);
        destination.putDouble(offset + 10 * stride, row.maxY);
        destination.putDouble(offset + 11 * stride, row.maxZ);
    }
}
