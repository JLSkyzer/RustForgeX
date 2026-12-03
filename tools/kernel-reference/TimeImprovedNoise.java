import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.Arrays;
import java.util.Random;

import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.synth.ImprovedNoise;

/**
 * Mesure le cout par point de l'ImprovedNoise REEL du jeu, sur la JVM, apres chauffe.
 * Meme distribution de points que `rfx-bench kernels` (petites coordonnees, y_scale nul).
 * Usage : java -cp <classpath> TimeImprovedNoise.java
 */
public class TimeImprovedNoise {
    public static void main(String[] args) {
        ImprovedNoise bruit = new ImprovedNoise(new LegacyRandomSource(42L));
        int n = 1 << 18;
        double[] xs = new double[n], ys = new double[n], zs = new double[n], out = new double[n];
        Random hasard = new Random(1);
        for (int i = 0; i < n; i++) {
            xs[i] = hasard.nextDouble() * 64; ys[i] = hasard.nextDouble() * 64; zs[i] = hasard.nextDouble() * 64;
        }
        double somme = 0;
        double[] ns = new double[25];
        for (int rep = 0; rep < ns.length; rep++) {
            long t0 = System.nanoTime();
            for (int i = 0; i < n; i++) out[i] = bruit.m_75327_(xs[i], ys[i], zs[i], 0.0, 0.0);
            ns[rep] = (System.nanoTime() - t0) / (double) n;
            somme += out[n / 2];
        }
        double[] chaud = Arrays.copyOfRange(ns, 10, ns.length); // les dix premieres sont la chauffe du JIT
        Arrays.sort(chaud);
        // Cout de marshalling d'un lot vers un tampon direct, SANS appel natif : ecrire trois doubles par
        // point (x, y, z) et relire un double (le resultat). C'est la part Java d'une traversee par lot.
        ByteBuffer entree = ByteBuffer.allocateDirect(n * 24).order(ByteOrder.nativeOrder());
        ByteBuffer sortie = ByteBuffer.allocateDirect(n * 8).order(ByteOrder.nativeOrder());
        double[] marsh = new double[25];
        double temoin = 0;
        for (int rep = 0; rep < marsh.length; rep++) {
            long t0 = System.nanoTime();
            for (int i = 0; i < n; i++) {
                int at = i * 24;
                entree.putDouble(at, xs[i]); entree.putDouble(at + 8, ys[i]); entree.putDouble(at + 16, zs[i]);
            }
            for (int i = 0; i < n; i++) out[i] = sortie.getDouble(i * 8);
            marsh[rep] = (System.nanoTime() - t0) / (double) n;
            temoin += out[n / 3];
        }
        double[] marshChaud = Arrays.copyOfRange(marsh, 10, marsh.length);
        Arrays.sort(marshChaud);
        System.out.printf("marshalling java (ecrire 3 doubles, relire 1) : %.1f ns/point (min), %.1f (mediane) [%f]%n",
                marshChaud[0], marshChaud[marshChaud.length / 2], temoin);
        System.out.printf("java : %.1f ns/point (min), %.1f (mediane), %.1f (max) sur %d lots de %d points [%f]%n",
                chaud[0], chaud[chaud.length / 2], chaud[chaud.length - 1], chaud.length, n, somme);
    }
}
