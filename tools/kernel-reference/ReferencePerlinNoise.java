import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Random;

import it.unimi.dsi.fastutil.doubles.DoubleArrayList;
import it.unimi.dsi.fastutil.doubles.DoubleList;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.synth.ImprovedNoise;
import net.minecraft.world.level.levelgen.synth.PerlinNoise;

/**
 * Reference du noyau `PerlinNoise` (somme d'octaves, ADR-082) : les sorties du PerlinNoise REEL.
 *
 * Construit plusieurs PerlinNoise par la fabrique du jeu (m_230525_), lit par reflexion leurs
 * octaves (table, decalages), amplitudes et facteurs, puis note ce que le jeu rend pour des
 * points choisis, `flat` compris. Memes conventions et memes noms de production (SRG) que
 * ReferenceImprovedNoise. Classpath : voir cette classe.
 *
 * Usage : java -cp <classpath> ReferencePerlinNoise.java <sortie.bin>
 */
public class ReferencePerlinNoise {
    static final int POINTS = 1200;

    record Cas(String nom, RandomSource source, int premiere, double[] amplitudes) {}

    static Field champ(Class<?> c, String nom) throws Exception {
        Field f = c.getDeclaredField(nom);
        f.setAccessible(true);
        return f;
    }

    public static void main(String[] args) throws Exception {
        Cas[] cas = {
            new Cas("legacy -6 : 1 1 0 .5 2", new LegacyRandomSource(7L), -6, new double[] {1, 1, 0, 0.5, 2}),
            new Cas("xoroshiro -3 : 1", new XoroshiroRandomSource(1234567L), -3, new double[] {1}),
            new Cas("xoroshiro -9 : 1 2 3 0 0 1 4", new XoroshiroRandomSource(-99L), -9, new double[] {1, 2, 3, 0, 0, 1, 4}),
            new Cas("legacy -2 : 0 0 1", new LegacyRandomSource(-1L), -2, new double[] {0, 0, 1}),
        };
        ByteBuffer out = ByteBuffer.allocate(64 << 20).order(ByteOrder.LITTLE_ENDIAN);
        out.putInt(0x4B4C5250); // "PRLK"
        out.putInt(cas.length);
        Random hasard = new Random(20261204L);
        for (Cas c : cas) {
            PerlinNoise perlin = PerlinNoise.m_230525_(c.source(), c.premiere(), new DoubleArrayList(c.amplitudes()));
            ImprovedNoise[] octaves = (ImprovedNoise[]) champ(PerlinNoise.class, "f_75390_").get(perlin);
            DoubleList amplitudes = (DoubleList) champ(PerlinNoise.class, "f_75391_").get(perlin);
            double valeurBasse = champ(PerlinNoise.class, "f_75392_").getDouble(perlin);
            double entreeBasse = champ(PerlinNoise.class, "f_75393_").getDouble(perlin);
            Field table = champ(ImprovedNoise.class, "f_75324_");
            out.putInt(octaves.length);
            for (int i = 0; i < octaves.length; i++) {
                ImprovedNoise o = octaves[i];
                out.put((byte) (o == null ? 0 : 1));
                if (o != null) {
                    out.put((byte[]) table.get(o));
                    out.putDouble(o.f_75321_).putDouble(o.f_75322_).putDouble(o.f_75323_);
                }
                out.putDouble(amplitudes.getDouble(i));
            }
            out.putDouble(valeurBasse).putDouble(entreeBasse);
            out.putInt(POINTS);
            for (int i = 0; i < POINTS; i++) {
                double x, y, z, yScale = 0.0, yFudge = 0.0;
                boolean plat = false;
                switch (i % 6) {
                    case 0 -> { x = hasard.nextDouble() * 8 - 4; y = hasard.nextDouble() * 8 - 4; z = hasard.nextDouble() * 8 - 4; }
                    case 1 -> { x = (hasard.nextDouble() - 0.5) * 2e8; y = (hasard.nextDouble() - 0.5) * 2e4; z = (hasard.nextDouble() - 0.5) * 2e8; }
                    case 2 -> { x = hasard.nextGaussian() * 500; y = hasard.nextGaussian() * 80; z = hasard.nextGaussian() * 500; plat = true; }
                    case 3 -> {
                        x = hasard.nextDouble() * 200 - 100; y = hasard.nextDouble() * 200 - 100; z = hasard.nextDouble() * 200 - 100;
                        yScale = 0.5 + hasard.nextDouble() * 2; yFudge = hasard.nextDouble() * 4 - 1;
                    }
                    case 4 -> {
                        // Pile sur une borne d'enroulement : 2^24 fois une puissance de deux, les deux signes.
                        x = 16777216.0 * Math.pow(2, hasard.nextInt(9) - 4) * (hasard.nextBoolean() ? 1 : -1);
                        y = hasard.nextDouble() * 64;
                        z = 16777216.0 * Math.pow(2, hasard.nextInt(9) - 4) * (hasard.nextBoolean() ? 1 : -1);
                        if (i % 12 == 4) { x = 3.3554432E7 * (hasard.nextInt(5) - 2) + hasard.nextDouble(); z = -3.3554432E7 * (hasard.nextInt(5) - 2) - hasard.nextDouble(); }
                    }
                    case 99 -> { x = 3.3554432E7 * (hasard.nextInt(5) - 2) + hasard.nextDouble(); y = hasard.nextDouble() * 64; z = -3.3554432E7 * (hasard.nextInt(5) - 2) - hasard.nextDouble(); }
                    default -> { x = Math.floor(hasard.nextDouble() * 64 - 32); y = Math.floor(hasard.nextDouble() * 64 - 32); z = Math.floor(hasard.nextDouble() * 64 - 32); }
                }
                double valeur = perlin.m_75417_(x, y, z, yScale, yFudge, plat);
                out.putDouble(x).putDouble(y).putDouble(z).putDouble(yScale).putDouble(yFudge);
                out.put((byte) (plat ? 1 : 0)).putDouble(valeur);
            }
        }
        out.flip();
        byte[] octets = new byte[out.remaining()];
        out.get(octets);
        Files.write(Path.of(args[0]), octets);
        System.out.println("ecrit " + octets.length + " octets dans " + args[0]);
    }
}
