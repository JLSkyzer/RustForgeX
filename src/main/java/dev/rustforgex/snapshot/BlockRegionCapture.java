package dev.rustforgex.snapshot;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * Capture d'une boîte de blocs ({@code BLOCK_REGION}) : une palette d'identifiants d'état et
 * un indice par bloc, écrits dans un tampon fourni par l'appelant.
 *
 * <p>Composant : C-19. Cahier des charges : PARTIE 5.19, R-440, R-443, FM-27, T-280 à
 * T-282, T-284. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}. Appelée par personne
 * en jeu.
 *
 * <p>Disposition (schéma 1, petit-boutiste) : {@code u16} schéma, {@code u16} type (2),
 * {@code i32} dimension, {@code i32} minX, minY, minZ, {@code u8} côtés x, y, z,
 * {@code u8} zéro, {@code u32} taille de la palette, la palette ({@code i32} par état), puis
 * un {@code u16} par bloc dans l'ordre y, z, x (x varie le plus vite).
 *
 * <p>Les brouillons sont alloués une fois : une capture en régime établi n'alloue rien.
 * Une instance sert un seul fil à la fois.
 */
public final class BlockRegionCapture {

    /** Côté maximal d'une boîte (PARTIE 5.19). */
    public static final int MAX_SIDE = 32;

    /** Taille maximale d'une capture, en-tête compris : 128 Kio. */
    public static final int MAX_BYTES = 128 * 1024;

    static final int HEADER_BYTES = 28;

    /** Au-delà, la position n'est plus dans le monde, et les sommes pourraient déborder. */
    private static final int MAX_HORIZONTAL = 30_000_000;

    private static final int MAX_CELLS = MAX_SIDE * MAX_SIDE * MAX_SIDE;
    private static final int SLOTS = 2 * MAX_CELLS;

    private final char[] indices = new char[MAX_CELLS];
    private final int[] palette = new int[MAX_CELLS];
    private final int[] slotState = new int[SLOTS];
    private final int[] slotIndex = new int[SLOTS];
    /** Une case n'est occupée que si elle porte le numéro de la capture en cours. */
    private final long[] slotCapture = new long[SLOTS];
    private long captureNumber;
    private int paletteSize;

    /**
     * Capture la boîte à la position courante de {@code destination}.
     *
     * @param world le monde, lu sur son fil propriétaire
     * @param dimension indice de la dimension, recopié dans l'en-tête
     * @param box la boîte demandée
     * @param destination tampon petit-boutiste ; sa position n'avance qu'en cas de succès
     * @return l'issue
     * @throws IllegalArgumentException si le tampon n'est pas petit-boutiste
     */
    public CaptureStatus capture(
            BlockSource world, int dimension, BlockBox box, ByteBuffer destination) {
        if (destination.order() != ByteOrder.LITTLE_ENDIAN) {
            throw new IllegalArgumentException("tampon petit-boutiste attendu");
        }
        if (!world.onOwnerThread()) {
            return CaptureStatus.OFF_THREAD;
        }
        CaptureStatus shape = shapeOf(world, box);
        if (shape != CaptureStatus.OK) {
            return shape;
        }
        int cells = box.sizeX() * box.sizeY() * box.sizeZ();
        // La plus petite capture possible a un seul état : en deçà, inutile de lire.
        if (destination.remaining() < HEADER_BYTES + 4 + 2 * cells) {
            return CaptureStatus.BUDGET_EXCEEDED;
        }
        if (!loaded(world, box)) {
            return CaptureStatus.REGION_NOT_LOADED;
        }
        read(world, box);
        int total = HEADER_BYTES + 4 * paletteSize + 2 * cells;
        if (total > MAX_BYTES) {
            return CaptureStatus.TOO_LARGE;
        }
        if (destination.remaining() < total) {
            return CaptureStatus.BUDGET_EXCEEDED;
        }
        write(dimension, box, cells, destination);
        destination.position(destination.position() + total);
        return CaptureStatus.OK;
    }

    private static CaptureStatus shapeOf(BlockSource world, BlockBox box) {
        if (box.sizeX() <= 0 || box.sizeY() <= 0 || box.sizeZ() <= 0) {
            return CaptureStatus.UNBOUNDED_REGION;
        }
        if (box.sizeX() > MAX_SIDE || box.sizeY() > MAX_SIDE || box.sizeZ() > MAX_SIDE) {
            return CaptureStatus.TOO_LARGE;
        }
        if (box.minX() < -MAX_HORIZONTAL || box.minX() > MAX_HORIZONTAL
                || box.minZ() < -MAX_HORIZONTAL || box.minZ() > MAX_HORIZONTAL
                || box.minY() < world.minBuildHeight()
                || box.minY() > world.maxBuildHeight() - box.sizeY()) {
            return CaptureStatus.OUT_OF_WORLD;
        }
        return CaptureStatus.OK;
    }

    /** Tous les chunks de la boîte, avant la première lecture. */
    private static boolean loaded(BlockSource world, BlockBox box) {
        int lastX = (box.minX() + box.sizeX() - 1) >> 4;
        int lastZ = (box.minZ() + box.sizeZ() - 1) >> 4;
        for (int cx = box.minX() >> 4; cx <= lastX; cx++) {
            for (int cz = box.minZ() >> 4; cz <= lastZ; cz++) {
                if (!world.isChunkLoaded(cx, cz)) {
                    return false;
                }
            }
        }
        return true;
    }

    private void read(BlockSource world, BlockBox box) {
        captureNumber++;
        paletteSize = 0;
        int cell = 0;
        for (int y = 0; y < box.sizeY(); y++) {
            for (int z = 0; z < box.sizeZ(); z++) {
                for (int x = 0; x < box.sizeX(); x++) {
                    indices[cell++] = (char) indexOf(world.stateIdAt(
                            box.minX() + x, box.minY() + y, box.minZ() + z));
                }
            }
        }
    }

    /** L'indice de l'état dans la palette, ajouté s'il est nouveau. */
    private int indexOf(int state) {
        int slot = (state * 0x9E37_79B9) >>> (Integer.numberOfLeadingZeros(SLOTS) + 1);
        while (slotCapture[slot] == captureNumber) {
            if (slotState[slot] == state) {
                return slotIndex[slot];
            }
            slot = (slot + 1) & (SLOTS - 1);
        }
        slotCapture[slot] = captureNumber;
        slotState[slot] = state;
        slotIndex[slot] = paletteSize;
        palette[paletteSize] = state;
        return paletteSize++;
    }

    private void write(int dimension, BlockBox box, int cells, ByteBuffer destination) {
        int start = destination.position();
        destination.putShort(start, (short) SnapshotLayout.SCHEMA);
        destination.putShort(start + 2, (short) SnapshotLayout.KIND_BLOCK_REGION);
        destination.putInt(start + 4, dimension);
        destination.putInt(start + 8, box.minX());
        destination.putInt(start + 12, box.minY());
        destination.putInt(start + 16, box.minZ());
        destination.put(start + 20, (byte) box.sizeX());
        destination.put(start + 21, (byte) box.sizeY());
        destination.put(start + 22, (byte) box.sizeZ());
        destination.put(start + 23, (byte) 0);
        destination.putInt(start + 24, paletteSize);
        int offset = start + HEADER_BYTES;
        for (int i = 0; i < paletteSize; i++) {
            destination.putInt(offset, palette[i]);
            offset += 4;
        }
        for (int i = 0; i < cells; i++) {
            destination.putShort(offset, (short) indices[i]);
            offset += 2;
        }
    }
}
