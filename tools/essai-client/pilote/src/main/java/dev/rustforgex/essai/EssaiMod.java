package dev.rustforgex.essai;

import net.minecraftforge.api.distmarker.Dist;
import net.minecraftforge.fml.common.Mod;
import net.minecraftforge.fml.loading.FMLEnvironment;

/**
 * Pilote d'essai de RUSTFORGE-X.
 *
 * <p>Le pilote joue un scénario dans un client Minecraft sans intervention humaine : il
 * attend l'entrée en jeu, crée de l'activité, tape des commandes {@code /rfx}, lit leur
 * réponse dans le chat, puis ferme le jeu proprement. Méthode : notes de la BDC « Un agent
 * pilote seul un client Minecraft par un mod de développement ».
 *
 * <p><b>Inerte par défaut.</b> Sans la propriété système {@code rfxessai.scenario}, ce mod
 * ne s'abonne à rien : le laisser dans {@code mods/} ne change rien au jeu.
 */
@Mod(EssaiMod.MOD_ID)
public final class EssaiMod {

    /** Identifiant du mod. */
    public static final String MOD_ID = "rfxessai";

    /** Nom de la propriété système qui active le pilote et choisit le scénario. */
    public static final String PROPRIETE = "rfxessai.scenario";

    public EssaiMod() {
        String scenario = System.getProperty(PROPRIETE);
        if (scenario == null || scenario.isBlank()) {
            return;
        }
        // Le pilote touche aux classes du client : jamais chargé sur un serveur dédié.
        if (FMLEnvironment.dist == Dist.CLIENT) {
            Pilote.demarrer(scenario.trim());
        }
    }
}
