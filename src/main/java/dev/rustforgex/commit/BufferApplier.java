package dev.rustforgex.commit;

import java.util.ArrayDeque;
import java.util.Deque;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * C-22, côté Java : applique les commandes d'un buffer, entier ou pas du tout.
 *
 * <p>Cahier des charges : PARTIE 5.22 (étapes 3 et 4, R-471 à R-473, FM-30, FM-31),
 * R-220, INV-02. Décision : ADR-097. Maturité : {@code EXPERIMENTAL}.
 *
 * <p>L'ordre des buffers, la péremption, les conflits et le budget se jugent côté natif
 * ({@code rfx_exec::commit}). <strong>Rien n'appelle cette classe</strong> : aucune
 * unité n'est déportée, IF-06 n'est pas branchée, et la première application au jeu
 * attend un accord explicite (ADR-073).
 */
public final class BufferApplier {

    /** Issue d'un buffer, à rapporter au natif (R-713). */
    public enum Outcome {
        /** Appliqué en entier. */
        APPLIED,
        /** Refusé avant tout effet : commande invalide, non chargée ou sans applicateur. */
        INVALID,
        /** Appel hors du fil autoritatif : rien n'a été lu ni écrit (INV-02). */
        OFF_THREAD,
        /** Un applicateur a levé ; tout ce qui avait été fait est défait (FM-31). */
        FAULT,
        /** Des effets partiels peuvent subsister : le workload repasse en Java (FM-30). */
        FATAL
    }

    private final WorldPort world;
    private final Consumer<Throwable> faults;
    private final Map<Class<?>, CommandApplier<GameCommand>> appliers = new HashMap<>();

    /**
     * Applicateur sans aucun genre enregistré.
     *
     * @param world le monde visé
     * @param faults reçoit les exceptions des applicateurs
     */
    BufferApplier(WorldPort world, Consumer<Throwable> faults) {
        this.world = world;
        this.faults = faults;
    }

    /**
     * @param world le monde visé
     * @param faults reçoit les exceptions des applicateurs
     * @return un applicateur des commandes de monde
     */
    public static BufferApplier forWorld(WorldPort world, Consumer<Throwable> faults) {
        BufferApplier applier = new BufferApplier(world, faults);
        applier.register(GameCommand.SetBlock.class, WorldAppliers.setBlock(world));
        applier.register(GameCommand.ScheduleTick.class, WorldAppliers.scheduleTick(world));
        applier.register(GameCommand.MarkChunkDirty.class, WorldAppliers.markChunkDirty(world));
        return applier;
    }

    @SuppressWarnings("unchecked")
    <C extends GameCommand> void register(Class<C> kind, CommandApplier<C> applier) {
        // Sûr : un applicateur n'est retrouvé que par la classe exacte de sa commande.
        appliers.put(kind, (CommandApplier<GameCommand>) applier);
    }

    /**
     * Applique un buffer. Toutes les commandes sont vérifiées avant la première
     * écriture ; ne lève pas pour une exception d'applicateur.
     *
     * @param commands les commandes du buffer, dans leur ordre
     * @return l'issue du buffer
     */
    public Outcome apply(List<GameCommand> commands) {
        if (!world.onAuthoritativeThread()) {
            return Outcome.OFF_THREAD;
        }
        try {
            if (!accepts(commands)) {
                return Outcome.INVALID;
            }
        } catch (RuntimeException | LinkageError e) {
            // Les contrôles sont sans effet : une exception ici ne laisse rien derrière.
            faults.accept(e);
            return Outcome.FAULT;
        }
        Deque<Runnable> undos = new ArrayDeque<>();
        for (GameCommand command : commands) {
            CommandApplier<GameCommand> applier = appliers.get(command.getClass());
            try {
                Runnable undo = applier.apply(command);
                if (undo != null) {
                    undos.push(undo);
                }
            } catch (RuntimeException | LinkageError | StackOverflowError e) {
                faults.accept(e);
                // Une commande non compensable est seule dans son buffer (R-473) : elle
                // a pu écrire à moitié, et rien ne la défait.
                boolean undone = applier.compensable(command);
                return compensate(undos) && undone ? Outcome.FAULT : Outcome.FATAL;
            }
        }
        return Outcome.APPLIED;
    }

    private boolean accepts(List<GameCommand> commands) {
        for (GameCommand command : commands) {
            CommandApplier<GameCommand> applier = appliers.get(command.getClass());
            if (applier == null || !applier.isLoaded(command) || !applier.validate(command)) {
                return false;
            }
            if (commands.size() > 1 && !applier.compensable(command)) {
                return false;
            }
        }
        return true;
    }

    /** Défait à rebours ; poursuit après une annulation qui lève. */
    private boolean compensate(Deque<Runnable> undos) {
        boolean complete = true;
        while (!undos.isEmpty()) {
            try {
                undos.pop().run();
            } catch (RuntimeException | LinkageError | StackOverflowError e) {
                faults.accept(e);
                complete = false;
            }
        }
        return complete;
    }
}
