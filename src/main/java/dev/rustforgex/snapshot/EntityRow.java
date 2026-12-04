package dev.rustforgex.snapshot;

/**
 * Les valeurs d'une entité, dans un objet réemployé d'une entité à l'autre pour que la
 * capture n'alloue rien. Aucune référence à un objet du jeu (R-440).
 *
 * <p>Composant : C-19. Décision : ADR-099. Maturité : {@code EXPERIMENTAL}.
 */
public final class EntityRow {

    /** L'entité touche le sol. */
    public static final int ON_GROUND = 1;
    /** L'entité est dans l'eau. */
    public static final int IN_WATER = 2;
    /** L'entité est en vie. */
    public static final int ALIVE = 4;
    /** L'entité est un {@code Mob} : elle peut avoir une cible. */
    public static final int MOB = 8;

    public double x;
    public double y;
    public double z;
    public double velocityX;
    public double velocityY;
    public double velocityZ;
    public double minX;
    public double minY;
    public double minZ;
    public double maxX;
    public double maxY;
    public double maxZ;
    public int flags;
    /** Identifiant de l'entité visée, ou -1. */
    public int target;
}
