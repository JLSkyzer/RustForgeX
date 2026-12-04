package dev.rustforgex.commit;

/**
 * Les applicateurs des commandes de monde.
 *
 * <p>Composant : C-22. Décision : ADR-097. Maturité : {@code EXPERIMENTAL}.
 */
final class WorldAppliers {

    /** Priorités de {@code TickPriority}, de la plus haute à la plus basse. */
    private static final int HIGHEST_PRIORITY = -3;
    private static final int LOWEST_PRIORITY = 3;

    private WorldAppliers() {
    }

    /**
     * Un bloc posé réveille ses voisins et appelle du code de mods : rien de cela ne se
     * défait. La commande n'est donc pas compensable, et doit être seule dans son buffer
     * (R-473). Les huit chunks voisins sont exigés chargés : une mise à jour de voisin
     * au bord d'un chunk lirait sinon un chunk absent et le chargerait (R-471).
     */
    static CommandApplier<GameCommand.SetBlock> setBlock(WorldPort world) {
        return new CommandApplier<>() {
            @Override
            public boolean isLoaded(GameCommand.SetBlock c) {
                for (int dx = -1; dx <= 1; dx++) {
                    for (int dz = -1; dz <= 1; dz++) {
                        if (!world.isChunkLoaded(
                                c.dimension(), (c.x() >> 4) + dx, (c.z() >> 4) + dz)) {
                            return false;
                        }
                    }
                }
                return true;
            }

            @Override
            public boolean validate(GameCommand.SetBlock c) {
                return world.isInWorld(c.dimension(), c.x(), c.y(), c.z())
                        && world.isKnownState(c.stateId())
                        && c.flags() >= 0 && c.flags() <= 0xFF;
            }

            @Override
            public boolean compensable(GameCommand.SetBlock c) {
                return false;
            }

            @Override
            public Runnable apply(GameCommand.SetBlock c) {
                world.setBlock(c.dimension(), c.x(), c.y(), c.z(), c.stateId(), c.flags());
                return null;
            }
        };
    }

    /** Une mise à jour programmée ne se retire pas par l'API publique : non compensable. */
    static CommandApplier<GameCommand.ScheduleTick> scheduleTick(WorldPort world) {
        return new CommandApplier<>() {
            @Override
            public boolean isLoaded(GameCommand.ScheduleTick c) {
                return world.isChunkLoaded(c.dimension(), c.x() >> 4, c.z() >> 4);
            }

            @Override
            public boolean validate(GameCommand.ScheduleTick c) {
                return world.isInWorld(c.dimension(), c.x(), c.y(), c.z())
                        && c.delay() >= 0
                        && c.priority() >= HIGHEST_PRIORITY && c.priority() <= LOWEST_PRIORITY;
            }

            @Override
            public boolean compensable(GameCommand.ScheduleTick c) {
                return false;
            }

            @Override
            public Runnable apply(GameCommand.ScheduleTick c) {
                world.scheduleTick(c.dimension(), c.x(), c.y(), c.z(), c.delay(), c.priority());
                return null;
            }
        };
    }

    /**
     * Marquer un chunk à sauvegarder ne change rien à son contenu : une marque de trop
     * fait au plus réécrire un chunk identique. L'annulation est donc vide.
     */
    static CommandApplier<GameCommand.MarkChunkDirty> markChunkDirty(WorldPort world) {
        return new CommandApplier<>() {
            @Override
            public boolean isLoaded(GameCommand.MarkChunkDirty c) {
                return world.isChunkLoaded(c.dimension(), c.chunkX(), c.chunkZ());
            }

            @Override
            public boolean validate(GameCommand.MarkChunkDirty c) {
                return true;
            }

            @Override
            public boolean compensable(GameCommand.MarkChunkDirty c) {
                return true;
            }

            @Override
            public Runnable apply(GameCommand.MarkChunkDirty c) {
                world.markChunkDirty(c.dimension(), c.chunkX(), c.chunkZ());
                return () -> { };
            }
        };
    }
}
