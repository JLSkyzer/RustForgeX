import java.lang.reflect.Method;
import java.util.Arrays;

import net.minecraft.SharedConstants;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.NoiseSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.blending.Blender;

/**
 * Où part le temps du remplissage de bruit d'un chunk (voie A, ADR-082), sur le code RÉEL du
 * jeu, hors jeu : la boucle de {@code NoiseBasedChunkGenerator.doFill} est rejouée sur un
 * {@code NoiseChunk} de l'overworld vanilla, et chaque étape est chronométrée à part.
 *
 * <ul>
 *   <li>construction du {@code NoiseChunk} ;</li>
 *   <li>tranches de coins ({@code initializeForFirstCellX}, {@code advanceCellX}) : les valeurs
 *       des fonctions interpolées aux coins de cellule, calcul pur des coordonnées ;</li>
 *   <li>caches de cellule ({@code selectCellYZ}) ;</li>
 *   <li>boucle bloc par bloc : interpolation, aquifère, veines de minerai (le reste).</li>
 * </ul>
 *
 * Ni écriture dans les sections du chunk, ni cartes de hauteur, ni structures (marqueur de
 * Beardifier), ni mélange avec d'anciens chunks. Les noms sont ceux de production (SRG).
 *
 * <p>Usage : {@code java @cp.txt TimeNoiseFill.java [chunks] [graine]}.
 */
public class TimeNoiseFill {
    private static final int WARMUP_CHUNKS = 300;

    public static void main(String[] args) throws Exception {
        int chunks = args.length > 0 ? Integer.parseInt(args[0]) : 600;
        long seed = args.length > 1 ? Long.parseLong(args[1]) : 42L;
        SharedConstants.m_142977_();
        Bootstrap.m_135870_();
        HolderLookup.Provider registres = VanillaRegistries.m_255371_();
        NoiseGeneratorSettings reglages = registres.m_255025_(Registries.f_256932_)
                .m_255043_(NoiseGeneratorSettings.f_64432_)
                .m_203334_();
        RandomState etat = RandomState.m_255077_(
                registres.m_255325_(), NoiseGeneratorSettings.f_64432_, seed);

        Aquifer.FluidStatus lave = new Aquifer.FluidStatus(-54, Blocks.f_49991_.m_49966_());
        Aquifer.FluidStatus eau = new Aquifer.FluidStatus(63, Blocks.f_49990_.m_49966_());
        Aquifer.FluidPicker fluides = (x, y, z) -> y < -54 ? lave : eau;

        NoiseSettings bruit = reglages.f_64439_();
        int minY = bruit.f_158688_();
        int largeur = bruit.f_64512_() * 4;
        int hauteur = bruit.f_64513_() * 4;
        int cellulesY = bruit.f_64508_() / hauteur;

        Method bloc = NoiseChunk.class.getDeclaredMethod("m_209247_");
        bloc.setAccessible(true);
        java.lang.invoke.MethodHandle etatInterpole = java.lang.invoke.MethodHandles.lookup().unreflect(bloc);

        // Marqueur du jeu « aucune structure ici » (classe protégée : lu par réflexion).
        DensityFunctions.BeardifierOrMarker sansStructure = (DensityFunctions.BeardifierOrMarker)
                Class.forName("net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker")
                        .getEnumConstants()[0];

        double[][] mesures = new double[5][chunks];
        long temoin = 0;
        for (int n = -WARMUP_CHUNKS; n < chunks; n++) {
            // Des chunks voisins par paquets, des paquets éloignés : du terrain varié.
            int rang = n + WARMUP_CHUNKS;
            int chunkX = (rang / 64) * 97 - 400 + rang % 8;
            int chunkZ = (rang / 64) * 53 - 200 + (rang / 8) % 8;
            int x0 = chunkX * 16;
            int z0 = chunkZ * 16;
            long depart = System.nanoTime();
            NoiseChunk nc = new NoiseChunk(16 / largeur, etat, x0, z0, bruit,
                    sansStructure, reglages, fluides, Blender.m_190153_());
            long construit = System.nanoTime();
            long tranches = 0;
            long cellules = 0;
            long t = System.nanoTime();
            nc.m_188791_();
            tranches += System.nanoTime() - t;
            for (int cx = 0; cx < 16 / largeur; cx++) {
                t = System.nanoTime();
                nc.m_188749_(cx);
                tranches += System.nanoTime() - t;
                for (int cz = 0; cz < 16 / largeur; cz++) {
                    for (int cy = cellulesY - 1; cy >= 0; cy--) {
                        t = System.nanoTime();
                        nc.m_188810_(cy, cz);
                        cellules += System.nanoTime() - t;
                        for (int dy = hauteur - 1; dy >= 0; dy--) {
                            int y = minY + cy * hauteur + dy;
                            nc.m_209191_(y, (double) dy / hauteur);
                            for (int dx = 0; dx < largeur; dx++) {
                                nc.m_209230_(x0 + cx * largeur + dx, (double) dx / largeur);
                                for (int dz = 0; dz < largeur; dz++) {
                                    nc.m_209241_(z0 + cz * largeur + dz, (double) dz / largeur);
                                    Object resultat;
                                    try {
                                        resultat = (net.minecraft.world.level.block.state.BlockState)
                                                etatInterpole.invokeExact(nc);
                                    } catch (Throwable e) {
                                        throw new IllegalStateException(e);
                                    }
                                    temoin += resultat == null ? 1 : 0;
                                }
                            }
                        }
                    }
                }
                nc.m_188804_();
            }
            nc.m_209248_();
            long fin = System.nanoTime();
            if (n >= 0) {
                mesures[0][n] = (fin - depart) / 1e6;
                mesures[1][n] = (construit - depart) / 1e6;
                mesures[2][n] = tranches / 1e6;
                mesures[3][n] = cellules / 1e6;
                mesures[4][n] = (fin - construit - tranches - cellules) / 1e6;
            }
        }
        System.out.println(chunks + " chunks, graine " + seed + ", cellules " + largeur + "x" + hauteur
                + ", blocs par défaut " + temoin);
        String[] noms = {"total", "construction", "tranches de coins", "caches de cellule", "boucle par bloc"};
        double total = Arrays.stream(mesures[0]).sum();
        for (int i = 0; i < noms.length; i++) {
            double somme = Arrays.stream(mesures[i]).sum();
            double[] tri = mesures[i].clone();
            Arrays.sort(tri);
            System.out.printf("%-20s somme %8.0f ms  part %5.1f %%  médiane %6.2f ms  p90 %6.2f ms%n",
                    noms[i], somme, 100 * somme / total, tri[tri.length / 2], tri[tri.length * 9 / 10]);
        }
    }
}
