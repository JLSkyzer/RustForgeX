import java.io.DataOutputStream;
import java.io.FileOutputStream;
import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Random;

import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.synth.ImprovedNoise;

/**
 * Reference de C-?? (noyaux natifs, ADR-082) : les sorties de l'ImprovedNoise REEL du jeu.
 *
 * Construit trois bruits (trois graines) par le constructeur du jeu, lit par reflexion leur table
 * de permutation et leurs decalages, puis note la valeur que le jeu rend pour des points choisis.
 * Le noyau Rust doit rendre exactement les memes bits.
 *
 * Usage : java -cp <classpath> ReferenceImprovedNoise.java <sortie.bin>
 * Classpath : le jar client SRG de Forge 1.20.1 (Install/libraries/net/minecraft/client/...-srg.jar)
 * plus Guava 3x, fastutil 8, mojang logging, slf4j, log4j, DataFixerUpper, commons-lang3, gson,
 * commons-io, brigadier, joml, netty, icu4j, authlib, tous dans Install/libraries (Mth et Util
 * les chargent a l'initialisation).
 * Les noms sont ceux du jeu en production (SRG) : m_75327_ est noise(x, y, z, yScale, yFudge).
 */
public class ReferenceImprovedNoise {
    static final long[] SEEDS = {0L, 42L, -7046029254386353131L};
    static final int POINTS = 1500;

    public static void main(String[] args) throws Exception {
        ByteBuffer out = ByteBuffer.allocate(64 << 20).order(ByteOrder.LITTLE_ENDIAN);
        out.putInt(0x4B4E4F49); // "IONK"
        out.putInt(SEEDS.length);
        Random hasard = new Random(20261203L);
        for (long seed : SEEDS) {
            ImprovedNoise bruit = new ImprovedNoise(new LegacyRandomSource(seed));
            Field table = ImprovedNoise.class.getDeclaredField("f_75324_");
            table.setAccessible(true);
            byte[] p = (byte[]) table.get(bruit);
            out.put(p);
            out.putDouble(bruit.f_75321_).putDouble(bruit.f_75322_).putDouble(bruit.f_75323_);
            out.putInt(POINTS);
            for (int i = 0; i < POINTS; i++) {
                double x, y, z, yScale = 0.0, yFudge = 0.0;
                switch (i % 7) {
                    case 0 -> { x = hasard.nextDouble() * 4 - 2; y = hasard.nextDouble() * 4 - 2; z = hasard.nextDouble() * 4 - 2; }
                    case 1 -> { x = (hasard.nextDouble() - 0.5) * 60000; y = (hasard.nextDouble() - 0.5) * 600; z = (hasard.nextDouble() - 0.5) * 60000; }
                    case 2 -> { x = Math.floor(hasard.nextDouble() * 50 - 25); y = Math.floor(hasard.nextDouble() * 50 - 25); z = Math.floor(hasard.nextDouble() * 50 - 25); }
                    case 3 -> { x = Math.nextDown(Math.floor(hasard.nextDouble() * 50)); y = Math.nextUp(Math.floor(hasard.nextDouble() * 50)); z = Math.floor(hasard.nextDouble() * 50) - 0.0; }
                    case 4 -> {
                        x = hasard.nextDouble() * 100 - 50; y = hasard.nextDouble() * 100 - 50; z = hasard.nextDouble() * 100 - 50;
                        yScale = 0.5 + hasard.nextDouble() * 3; yFudge = hasard.nextDouble() * 3 - 1;
                    }
                    case 5 -> {
                        // Juste sous un palier de l'etagement vertical : c'est la que la constante
                        // 1.0E-7F du jeu decide du palier, donc des bits.
                        double[] ecarts = {1e-9, 1e-8, 5e-8, 9e-8, 1.1e-7, 3e-7, 1e-6, 1.000000005e-7, 1.000000004e-7, 1.000000007e-7};
                        double echelle = (i / 7) % 2 == 0 ? 0.25 : 0.5;
                        double cible = 3 * echelle - ecarts[(i / 7) % ecarts.length];
                        x = hasard.nextDouble() * 10; z = hasard.nextDouble() * 10;
                        y = 8 + cible - bruit.f_75322_ - 8;
                        yScale = echelle; yFudge = -1.0;
                    }
                    default -> {
                        x = hasard.nextGaussian() * 1000; y = hasard.nextGaussian() * 100; z = hasard.nextGaussian() * 1000;
                        yScale = 0.125 * (1 + hasard.nextInt(8)); yFudge = hasard.nextInt(3) == 0 ? -1.0 : y;
                    }
                }
                double valeur = bruit.m_75327_(x, y, z, yScale, yFudge);
                out.putDouble(x).putDouble(y).putDouble(z).putDouble(yScale).putDouble(yFudge).putDouble(valeur);
            }
        }
        out.flip();
        byte[] octets = new byte[out.remaining()];
        out.get(octets);
        Files.write(Path.of(args[0]), octets);
        System.out.println("ecrit " + octets.length + " octets dans " + args[0]);
    }
}
