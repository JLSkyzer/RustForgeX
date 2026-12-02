package dev.rustforgex.essai;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.logging.LogUtils;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import org.slf4j.Logger;

import javax.imageio.ImageIO;
import java.awt.Color;
import java.awt.Font;
import java.awt.Graphics2D;
import java.awt.RenderingHints;
import java.awt.image.BufferedImage;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/**
 * Le client se filme lui-même : à la fin de chaque image rendue, il copie son framebuffer,
 * puis des fils écrivent un PNG numéroté avec un bandeau de légende. Un encodeur assemble
 * ensuite les images en vidéo (méthode de la BDC : « Un client Minecraft se filme lui-même en
 * lisant son framebuffer à chaque frame rendue »).
 *
 * <p>Sur le fil de rendu, le strict minimum : copier les pixels. L'écriture et le dessin de la
 * légende partent sur un pool dont la file est bornée ; si l'écriture prend du retard, c'est le
 * jeu qui ralentit (politique {@code CallerRuns}), et aucune image n'est perdue.
 */
final class Film {

    private static final Logger LOGGER = LogUtils.getLogger();
    private static final long PERIODE_NS = 100_000_000L; // 10 images par seconde
    private static final int BANDEAU = 76;

    private final Path dossier;
    private final ThreadPoolExecutor pool = new ThreadPoolExecutor(3, 3, 0L, TimeUnit.MILLISECONDS,
            new ArrayBlockingQueue<>(24), new ThreadPoolExecutor.CallerRunsPolicy());
    private long prochainNs;
    private int images;

    Film(Path dossier) throws IOException {
        // L'écriture des légendes utilise AWT : jamais de fenêtre AWT, seulement du dessin.
        System.setProperty("java.awt.headless", "true");
        Files.createDirectories(dossier);
        this.dossier = dossier;
    }

    int images() {
        return images;
    }

    /** À appeler à chaque image rendue ; ne prend une image que toutes les 100 ms. */
    void capturer(Minecraft mc, String ligne1, String ligne2, String ligne3) {
        long maintenant = System.nanoTime();
        if (maintenant < prochainNs) {
            return;
        }
        // On avance l'horloge de 100 ms plutôt que de la recaler, pour garder la durée réelle ;
        // après un trou (chargement), on la recale.
        prochainNs = maintenant - prochainNs > 5 * PERIODE_NS ? maintenant + PERIODE_NS
                : prochainNs + PERIODE_NS;
        final int numero = ++images;
        final int largeur;
        final int hauteur;
        final int[] pixels;
        try (NativeImage image = Screenshot.takeScreenshot(mc.getMainRenderTarget())) {
            largeur = image.getWidth();
            hauteur = image.getHeight();
            pixels = image.makePixelArray();
        }
        pool.execute(() -> ecrire(pixels, largeur, hauteur, numero, ligne1, ligne2, ligne3));
    }

    private void ecrire(int[] pixels, int largeur, int hauteur, int numero, String l1, String l2,
            String l3) {
        try {
            BufferedImage image = new BufferedImage(largeur, hauteur, BufferedImage.TYPE_INT_RGB);
            image.setRGB(0, 0, largeur, hauteur, pixels, 0, largeur);
            Graphics2D g = image.createGraphics();
            try {
                g.setRenderingHint(RenderingHints.KEY_TEXT_ANTIALIASING,
                        RenderingHints.VALUE_TEXT_ANTIALIAS_ON);
                g.setColor(new Color(0, 0, 0, 175));
                g.fillRect(0, hauteur - BANDEAU, largeur, BANDEAU);
                g.setColor(Color.WHITE);
                g.setFont(new Font(Font.SANS_SERIF, Font.BOLD, 20));
                g.drawString(tronquer(l1, 110), 14, hauteur - BANDEAU + 24);
                g.setColor(new Color(190, 225, 255));
                g.setFont(new Font(Font.SANS_SERIF, Font.PLAIN, 16));
                g.drawString(tronquer(l2, 140), 14, hauteur - BANDEAU + 46);
                g.setColor(new Color(255, 225, 150));
                g.drawString(tronquer(l3, 140), 14, hauteur - BANDEAU + 66);
            } finally {
                g.dispose();
            }
            ImageIO.write(image, "png", dossier.resolve(String.format("f%05d.png", numero)).toFile());
        } catch (Throwable t) {
            LOGGER.warn("[rfxessai] image {} non écrite : {}", numero, t.toString());
        }
    }

    private static String tronquer(String texte, int max) {
        if (texte == null) {
            return "";
        }
        return texte.length() <= max ? texte : texte.substring(0, max - 1) + "…";
    }

    /** Attend la fin des écritures : à appeler avant de fermer le jeu. */
    void fermer() {
        pool.shutdown();
        try {
            if (!pool.awaitTermination(180, TimeUnit.SECONDS)) {
                LOGGER.warn("[rfxessai] des images restent à écrire après 180 s");
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
