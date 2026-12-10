package dev.rustforgex.essai;

import com.mojang.logging.LogUtils;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.GenericDirtMessageScreen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.core.BlockPos;
import net.minecraft.network.chat.ClickEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.TextColor;
import net.minecraft.network.chat.contents.TranslatableContents;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.util.RandomSource;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.MobSpawnType;
import net.minecraftforge.client.event.ClientChatReceivedEvent;
import net.minecraftforge.client.event.InputEvent;
import net.minecraftforge.client.event.ScreenEvent;
import net.minecraftforge.common.MinecraftForge;
import net.minecraftforge.event.TickEvent;
import net.minecraftforge.eventbus.api.EventPriority;
import net.minecraftforge.eventbus.api.SubscribeEvent;
import org.slf4j.Logger;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.List;
import java.util.Locale;

/**
 * Automate qui joue un scénario d'essai, image par image.
 *
 * <p>Chaque image rendue ({@code RenderTickEvent}) fait avancer une file d'étapes ; une étape
 * a une action et une pause. L'automate n'attend jamais sans borne : une limite de temps
 * globale ferme le jeu et dit pourquoi. Tout ce qu'il constate est écrit au fil de l'eau
 * (journal, chat, bilan), pour rester lisible même si le jeu tombe.
 *
 * <p>Les préparatifs (cheats, mobs) passent par le serveur intégré ; ce que l'essai mesure
 * passe par le chemin du joueur : commandes tapées, chat lu.
 *
 * <p>Deux modes de décor : la grotte du monde de test (par défaut), ou un chantier bâti en
 * altitude par une liste de commandes ({@code rfxessai.chantier}).
 */
final class Pilote {

    private static final Logger LOGGER = LogUtils.getLogger();

    /** Une étape : son nom, ce qu'elle fait, et le temps de pause qui la suit. */
    private record Etape(String nom, long pauseMs, Runnable action) {
    }

    private final String scenario;
    /** Dossier du monde à rouvrir dans le scénario « deux-mondes ». */
    private final String monde = System.getProperty("rfxessai.monde", "rfx-essai");
    private final Path sortie;
    private final Path chantier = chemin("rfxessai.chantier");
    private final long chauffeS = lire("rfxessai.chauffe", 300);
    private final long profilS = lire("rfxessai.profil", 60);
    private final long sautsDemandes = lire("rfxessai.sauts", 0);
    private final long limiteNs = lire("rfxessai.limite", 2400) * 1_000_000_000L;
    private final long debutNs = System.nanoTime();
    private final Deque<Etape> etapes = new ArrayDeque<>();
    private final Deque<String> flux = new ArrayDeque<>();
    private final List<String> suggestions = new ArrayList<>();
    private final List<String> faits = new ArrayList<>();
    private final List<String> erreursChantier = new ArrayList<>();
    private final List<String> legendeTop = new ArrayList<>();

    private boolean enMonde;
    /** Le monde a été quitté par le scénario : à rouvrir depuis le menu, étapes conservées. */
    private boolean aRouvrir;
    private boolean rouvert;
    private long quitteNs;
    private boolean dansEtape;
    private boolean fini;
    private boolean enChantier;
    private long entreeNs;
    private long prochainNs;
    private long prochainFluxNs;
    private long prochainStatsNs;
    private String echec;
    private String etapeCourante = "";
    private int saut;
    private int collecteTop;
    private Film film;
    private long debutFilmNs;

    /** Position du joueur une fois le chantier posé : l'origine des vues et de l'enclos. */
    private volatile double[] ancre;
    private volatile double tickMs;
    private volatile int entites;

    private Pilote(String scenario) {
        this.scenario = scenario;
        String dossier = System.getProperty("rfxessai.sortie");
        this.sortie = dossier != null && !dossier.isBlank()
                ? Path.of(dossier)
                : Minecraft.getInstance().gameDirectory.toPath().resolve("rfx-essai").resolve("sortie");
    }

    /** Active le pilote : il s'abonne au bus d'événements de Forge. */
    static void demarrer(String scenario) {
        Pilote pilote = new Pilote(scenario);
        MinecraftForge.EVENT_BUS.register(pilote);
        pilote.journal("pilote armé, scénario « " + scenario + " », sortie " + pilote.sortie
                + (pilote.chantier != null ? ", chantier " + pilote.chantier : ""));
    }

    private static long lire(String cle, long defaut) {
        try {
            return Long.parseLong(System.getProperty(cle, Long.toString(defaut)).trim());
        } catch (NumberFormatException e) {
            return defaut;
        }
    }

    private static Path chemin(String cle) {
        String valeur = System.getProperty(cle);
        return valeur == null || valeur.isBlank() ? null : Path.of(valeur.trim());
    }

    // ------------------------------------------------------------------ journal

    private synchronized void ecrire(String fichier, String ligne) {
        try {
            Files.createDirectories(sortie);
            Files.writeString(sortie.resolve(fichier), ligne + System.lineSeparator(),
                    StandardCharsets.UTF_8, StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        } catch (IOException e) {
            LOGGER.warn("[rfxessai] écriture impossible dans {} : {}", fichier, e.toString());
        }
    }

    private String instant() {
        return String.format(Locale.ROOT, "%7.1f s", (System.nanoTime() - debutNs) / 1e9);
    }

    private void journal(String message) {
        ecrire("journal.log", instant() + " | " + message);
        LOGGER.info("[rfxessai] {}", message);
    }

    // ------------------------------------------------------------------ chat

    private static String sansCodes(String texte) {
        return texte.replaceAll("§.", "");
    }

    /** Une réponse d'échec de commande : en rouge, ou l'un des messages usuels de Brigadier. */
    private static boolean echecDeCommande(Component message, String texte) {
        TextColor couleur = message.getStyle().getColor();
        if (couleur != null && couleur.getValue() == ChatFormatting.RED.getColor()) {
            return true;
        }
        return texte.startsWith("Unknown block type") || texte.startsWith("Unknown or incomplete")
                || texte.startsWith("Incorrect argument") || texte.contains("is not loaded")
                || texte.startsWith("Could not set") || texte.startsWith("Expected ");
    }

    @SubscribeEvent
    public void surChat(ClientChatReceivedEvent evenement) {
        Component message = evenement.getMessage();
        String texte = message.getString();
        ecrire("chat.log", instant() + " | " + texte);
        if (enChantier && echecDeCommande(message, texte)) {
            synchronized (erreursChantier) {
                if (erreursChantier.size() < 60) {
                    erreursChantier.add(texte);
                }
            }
            journal("ERREUR DE COMMANDE : " + texte);
        }
        String net = sansCodes(texte);
        synchronized (legendeTop) {
            if (net.contains("Costliest workloads")) {
                legendeTop.clear();
                collecteTop = 4;
            } else if (collecteTop > 0 && !net.isBlank()) {
                legendeTop.add(net.trim());
                collecteTop--;
            }
        }
        List<String> trouvees = new ArrayList<>();
        collecter(message, trouvees);
        synchronized (suggestions) {
            suggestions.addAll(trouvees);
        }
    }

    /** Commandes proposées au clic dans un message : c'est ainsi que `/rfx top` donne ses identifiants. */
    private static void collecter(Component composant, List<String> sortie) {
        ClickEvent clic = composant.getStyle().getClickEvent();
        if (clic != null && clic.getAction() == ClickEvent.Action.SUGGEST_COMMAND) {
            sortie.add(clic.getValue());
        }
        if (composant.getContents() instanceof TranslatableContents traduit) {
            for (Object argument : traduit.getArgs()) {
                if (argument instanceof Component enfant) {
                    collecter(enfant, sortie);
                }
            }
        }
        for (Component frere : composant.getSiblings()) {
            collecter(frere, sortie);
        }
    }

    // ------------------------------------------------------------------ actions

    private static void commande(String texte) {
        Minecraft mc = Minecraft.getInstance();
        if (mc.player == null) {
            throw new IllegalStateException("pas de joueur pour taper /" + texte);
        }
        mc.player.connection.sendCommand(texte);
    }

    private static MinecraftServer serveur() {
        MinecraftServer serveur = Minecraft.getInstance().getSingleplayerServer();
        if (serveur == null) {
            throw new IllegalStateException("pas de serveur intégré");
        }
        return serveur;
    }

    /** Étape qui tape une commande et note ce qu'elle a demandé. */
    private Etape taper(String texte, long pauseMs) {
        return new Etape("commande /" + texte, pauseMs, () -> {
            faits.add("/" + texte);
            commande(texte);
        });
    }

    /** Autorise les commandes de niveau 3 (`/rfx`) dans le monde ouvert, sans écrire d'`ops.json`. */
    private void autoriserCommandes() {
        MinecraftServer serveur = serveur();
        serveur.execute(() -> {
            serveur.getPlayerList().setAllowCheatsForAllPlayers(true);
            for (ServerPlayer joueur : serveur.getPlayerList().getPlayers()) {
                serveur.getCommands().sendCommands(joueur);
            }
            journal("commandes autorisées pour tous les joueurs du monde");
        });
    }

    /** Fait apparaître des mobs autour du joueur : de l'activité réaliste (cerveaux, déplacements). */
    private void peupler(int villageois, int vaches) {
        MinecraftServer serveur = serveur();
        serveur.execute(() -> {
            ServerPlayer joueur = serveur.getPlayerList().getPlayers().get(0);
            ServerLevel niveau = joueur.serverLevel();
            BlockPos centre = joueur.blockPosition();
            RandomSource hasard = niveau.getRandom();
            int v = 0;
            int c = 0;
            for (int i = 0; i < villageois; i++) {
                BlockPos pos = centre.offset(hasard.nextInt(33) - 16, 1, hasard.nextInt(33) - 16);
                if (EntityType.VILLAGER.spawn(niveau, pos, MobSpawnType.COMMAND) != null) {
                    v++;
                }
            }
            for (int i = 0; i < vaches; i++) {
                BlockPos pos = centre.offset(hasard.nextInt(33) - 16, 1, hasard.nextInt(33) - 16);
                if (EntityType.COW.spawn(niveau, pos, MobSpawnType.COMMAND) != null) {
                    c++;
                }
            }
            journal("mobs apparus : " + v + " villageois sur " + villageois + ", " + c
                    + " vaches sur " + vaches);
        });
    }

    /** Lit la position du joueur : l'origine du chantier, une fois posé. */
    private void ancrer() {
        MinecraftServer serveur = serveur();
        serveur.execute(() -> {
            ServerPlayer joueur = serveur.getPlayerList().getPlayers().get(0);
            ancre = new double[] {joueur.getX(), joueur.getY(), joueur.getZ()};
            journal(String.format(Locale.ROOT, "ancre du chantier : %.1f %.1f %.1f",
                    ancre[0], ancre[1], ancre[2]));
        });
    }

    /**
     * Relit le chantier Create dans le monde : un bloc posé par une commande refusée en silence
     * ou jamais tické ne se verrait pas autrement. Journalise, pour le moteur de chaque rangée
     * et pour le premier et le dernier arbre de transmission, l'identifiant du bloc, la classe
     * de son bloc-entité et sa vitesse de rotation (`getSpeed`, par réflexion : le pilote ne
     * dépend pas de Create).
     */
    private void relireChantier() {
        double[] a = ancre;
        if (a == null) {
            throw new IllegalStateException("chantier non ancré");
        }
        MinecraftServer serveur = serveur();
        serveur.execute(() -> {
            ServerLevel niveau = serveur.getPlayerList().getPlayers().get(0).serverLevel();
            int[] rangees = {-36, -27, -18, -9};
            int tournent = 0;
            int lus = 0;
            for (int z : rangees) {
                int[] xs = {-38, 0, 37};
                for (int x : xs) {
                    BlockPos pos = BlockPos.containing(a[0] + x, a[1], a[2] + z);
                    var etat = niveau.getBlockState(pos);
                    var entite = niveau.getBlockEntity(pos);
                    String vitesse = "sans bloc-entité";
                    if (entite != null) {
                        try {
                            vitesse = String.valueOf(entite.getClass().getMethod("getSpeed").invoke(entite));
                            lus++;
                            if (!vitesse.equals("0.0")) {
                                tournent++;
                            }
                        } catch (ReflectiveOperationException e) {
                            vitesse = "pas de getSpeed sur " + entite.getClass().getName();
                        }
                    }
                    journal("chantier relu : " + pos.toShortString() + " " + etat.getBlock().builtInRegistryHolder().key().location()
                            + " vitesse " + vitesse);
                }
            }
            String bilan = "chantier relu : " + tournent + " bloc(s) cinétique(s) en rotation sur " + lus + " lus";
            journal(bilan);
            faits.add(bilan);
        });
    }

    /** Les mobs vont dans l'enclos du chantier : x 42..78, z -38..38 autour de l'ancre. */
    private void peuplerEnclos(int villageois, int vaches, int moutons, int poules) {
        double[] a = ancre;
        if (a == null) {
            throw new IllegalStateException("chantier non ancré");
        }
        MinecraftServer serveur = serveur();
        serveur.execute(() -> {
            ServerLevel niveau = serveur.getPlayerList().getPlayers().get(0).serverLevel();
            RandomSource hasard = niveau.getRandom();
            int[] comptes = new int[4];
            EntityType<?>[] types = {EntityType.VILLAGER, EntityType.COW, EntityType.SHEEP,
                    EntityType.CHICKEN};
            int[] demandes = {villageois, vaches, moutons, poules};
            for (int t = 0; t < types.length; t++) {
                for (int i = 0; i < demandes[t]; i++) {
                    BlockPos pos = BlockPos.containing(a[0] + 43 + hasard.nextInt(35), a[1],
                            a[2] - 37 + hasard.nextInt(75));
                    if (types[t].spawn(niveau, pos, MobSpawnType.COMMAND) != null) {
                        comptes[t]++;
                    }
                }
            }
            journal("enclos peuplé : " + comptes[0] + "/" + villageois + " villageois, " + comptes[1]
                    + "/" + vaches + " vaches, " + comptes[2] + "/" + moutons + " moutons, "
                    + comptes[3] + "/" + poules + " poules");
        });
    }

    /** Déplace le joueur loin : de nouveaux chunks se génèrent, c'est le travail réel d'un modpack. */
    private Etape sauter(long pauseMs) {
        // Valeur figée à la construction : l'étape s'exécute bien plus tard.
        final int numero = ++saut;
        final String texte = numero == 1 && chantier == null
                // Spectateur : aucun dégât si un saut tombe dans la roche.
                ? "gamemode spectator"
                : "tp @s ~48 ~ ~" + (numero % 2 == 0 ? "32" : "-32");
        return new Etape("saut " + numero, pauseMs, () -> {
            faits.add("/" + texte);
            commande(texte);
        });
    }

    /** Une vue de caméra, en coordonnées relatives à l'ancre du chantier. */
    private Etape vue(String nom, double dx, double dy, double dz, int lacet, int tangage,
            long pauseMs) {
        return new Etape("vue : " + nom, pauseMs, () -> {
            double[] a = ancre;
            if (a == null) {
                throw new IllegalStateException("chantier non ancré");
            }
            commande(String.format(Locale.ROOT, "tp @s %.1f %.1f %.1f %d %d", a[0] + dx, a[1] + dy,
                    a[2] + dz, lacet, tangage));
        });
    }

    /** Tape `/rfx why` pour les `n` premières unités proposées, d'après le dernier `/rfx top`. */
    private void interroger(int n) {
        List<String> pourquoi = new ArrayList<>();
        synchronized (suggestions) {
            for (String s : suggestions) {
                if (s.startsWith("/rfx why ") && !pourquoi.contains(s)) {
                    pourquoi.add(s);
                }
            }
            suggestions.clear();
        }
        journal(pourquoi.size() + " unité(s) proposée(s) par /rfx top");
        List<Etape> suite = new ArrayList<>();
        for (int i = 0; i < Math.min(n, pourquoi.size()); i++) {
            suite.add(taper(pourquoi.get(i).substring(1), 4_000));
        }
        // Les étapes ajoutées passent avant le reste de la file, dans l'ordre.
        for (int i = suite.size() - 1; i >= 0; i--) {
            etapes.addFirst(suite.get(i));
        }
    }

    // ------------------------------------------------------------------ chantier

    /** Charge les commandes du chantier : elles partent ensuite à un débit mesuré. */
    private void chargerChantier() {
        try {
            for (String ligne : Files.readAllLines(chantier, StandardCharsets.UTF_8)) {
                String propre = ligne.trim();
                if (!propre.isEmpty() && !propre.startsWith("#")) {
                    flux.add(propre);
                }
            }
        } catch (IOException e) {
            throw new IllegalStateException("chantier illisible : " + chantier + " : " + e);
        }
        enChantier = true;
        journal(flux.size() + " commandes de chantier à envoyer");
        faits.add("chantier : " + flux.size() + " commandes");
    }

    /** Étape qui se rejoue elle-même tant que le chantier n'a pas fini de partir. */
    private Etape attendreChantier() {
        return new Etape("fin du chantier", 500, () -> {
            if (!flux.isEmpty()) {
                etapes.addFirst(attendreChantier());
            } else if (enChantier) {
                enChantier = false;
                int n;
                synchronized (erreursChantier) {
                    n = erreursChantier.size();
                }
                journal("chantier envoyé en entier, " + n + " erreur(s) de commande");
            }
        });
    }

    private void envoyerFlux(long maintenant) {
        if (flux.isEmpty() || maintenant < prochainFluxNs) {
            return;
        }
        // Quelques commandes par image, au plus toutes les 40 ms : le serveur les traite à son rythme.
        for (int i = 0; i < 5 && !flux.isEmpty(); i++) {
            commande(flux.pollFirst());
        }
        prochainFluxNs = maintenant + 40_000_000L;
    }

    private void ajouterChantier() {
        etapes.add(new Etape("lire le chantier", 500, this::chargerChantier));
        etapes.add(attendreChantier());
        etapes.add(new Etape("ancrer le chantier", 3_000, this::ancrer));
        etapes.add(new Etape("peupler l'enclos", 5_000, () -> peuplerEnclos(120, 120, 60, 40)));
    }

    // ------------------------------------------------------------------ film

    private void demarrerFilm() {
        try {
            film = new Film(sortie.resolve("film"));
        } catch (IOException e) {
            throw new IllegalStateException("film impossible : " + e);
        }
        debutFilmNs = System.nanoTime();
        Minecraft.getInstance().options.hideGui = true;
        journal("film démarré");
    }

    private void arreterFilm() {
        if (film == null) {
            return;
        }
        Minecraft.getInstance().options.hideGui = false;
        film.fermer();
        journal("film terminé : " + film.images() + " images");
        faits.add("film : " + film.images() + " images");
        film = null;
    }

    private void mettreAJourStats(MinecraftServer serveur, long maintenant) {
        if (maintenant < prochainStatsNs) {
            return;
        }
        prochainStatsNs = maintenant + 2_000_000_000L;
        serveur.execute(() -> {
            int n = 0;
            for (ServerLevel niveau : serveur.getAllLevels()) {
                for (Entity ignoree : niveau.getAllEntities()) {
                    n++;
                }
            }
            entites = n;
            tickMs = serveur.getAverageTickTime();
        });
    }

    private void legendeFilm(Minecraft mc, long maintenant) {
        String ligne1 = "RUSTFORGE-X dans un modpack de 347 mods : " + etapeCourante;
        String ligne2 = String.format(Locale.ROOT,
                "serveur du jeu : %.1f ms par tick | %d entités | film : %.0f s", tickMs, entites,
                (maintenant - debutFilmNs) / 1e9);
        String ligne3;
        synchronized (legendeTop) {
            ligne3 = legendeTop.isEmpty() ? "" : "/rfx top : " + String.join("  |  ", legendeTop);
        }
        film.capturer(mc, ligne1, ligne2, ligne3);
    }

    // ------------------------------------------------------------------ scénarios

    private void construire() {
        switch (scenario) {
            case "essai" -> {
                etapes.add(new Etape("autoriser les commandes", 3_000, this::autoriserCommandes));
                etapes.add(taper("rfx status", 3_000));
                if (chantier != null) {
                    ajouterChantier();
                } else {
                    etapes.add(new Etape("peupler le monde", 5_000, () -> peupler(120, 120)));
                }
                // Les relevés intermédiaires datent les pertes de sondes : après le montage,
                // après la chauffe, puis après les classements, avant le profilage.
                etapes.add(taper("rfx status", 3_000));
                etapes.add(new Etape("chauffe " + chauffeS + " s", chauffeS * 1_000, () -> { }));
                if (chantier != null) {
                    etapes.add(new Etape("relire le chantier", 2_000, this::relireChantier));
                }
                etapes.add(taper("rfx status", 3_000));
                etapes.add(taper("rfx top 20", 4_000));
                etapes.add(new Etape("interroger 3 unités", 0, () -> interroger(3)));
                etapes.add(taper("rfx status", 3_000));
                etapes.add(taper("rfx profile " + profilS, 2_000));
                if (chantier == null) {
                    etapes.add(sauter(3_000));
                    long sauts = Math.max(2, profilS / 6);
                    for (long i = 0; i < sauts; i++) {
                        etapes.add(sauter(6_000));
                    }
                    etapes.add(new Etape("fin de session de profilage", 8_000, () -> { }));
                } else {
                    // Sur le chantier, le joueur reste en place : les machines continuent de tourner.
                    etapes.add(new Etape("profilage " + profilS + " s", (profilS + 8) * 1_000, () -> { }));
                }
                etapes.add(taper("rfx top 20", 4_000));
                etapes.add(new Etape("interroger 3 unités", 0, () -> interroger(3)));
                etapes.add(taper("rfx report", 5_000));
                etapes.add(taper("rfx status", 3_000));
                if (chantier != null && sautsDemandes > 0) {
                    // Génération de monde réelle : ce qui compte pour un joueur qui explore.
                    for (long i = 0; i < sautsDemandes; i++) {
                        etapes.add(sauter(6_000));
                    }
                    etapes.add(taper("rfx top 20", 4_000));
                    etapes.add(taper("rfx report", 5_000));
                    etapes.add(taper("rfx status", 3_000));
                }
            }
            case "film" -> {
                if (chantier == null) {
                    echec = "le scénario film demande un chantier (rfxessai.chantier)";
                    break;
                }
                etapes.add(new Etape("autoriser les commandes", 3_000, this::autoriserCommandes));
                ajouterChantier();
                etapes.add(new Etape("laisser les machines démarrer", 20_000, () -> { }));
                etapes.add(taper("rfx status", 3_000));
                etapes.add(new Etape("début du film", 1_000, this::demarrerFilm));
                etapes.add(vue("les réseaux Create", -22, 15, -66, 0, 20, 16_000));
                etapes.add(vue("les anneaux de trémies et les fours", -64, 16, 4, -90, 22, 16_000));
                etapes.add(vue("les horloges à observateurs", 0, 14, 62, 180, 22, 12_000));
                etapes.add(vue("l'enclos des mobs", 60, 22, 62, 180, 30, 14_000));
                etapes.add(taper("rfx top 20", 10_000));
                etapes.add(new Etape("fin du film", 1_000, this::arreterFilm));
            }
            case "reprise" -> {
                etapes.add(new Etape("autoriser les commandes", 3_000, this::autoriserCommandes));
                etapes.add(taper("rfx status", 3_000));
                etapes.add(new Etape("attente " + chauffeS + " s", chauffeS * 1_000, () -> { }));
                etapes.add(taper("rfx top 20", 4_000));
                etapes.add(taper("rfx report", 5_000));
                etapes.add(taper("rfx status", 3_000));
            }
            case "demarrage" -> {
                etapes.add(new Etape("autoriser les commandes", 3_000, this::autoriserCommandes));
                etapes.add(taper("rfx status", 3_000));
                etapes.add(new Etape("attente " + chauffeS + " s", chauffeS * 1_000, () -> { }));
            }
            case "deux-mondes" -> {
                // Un monde quitté puis rouvert dans la même session : le runtime doit
                // continuer de mesurer dans le second.
                for (int monde = 1; monde <= 2; monde++) {
                    etapes.add(new Etape("autoriser les commandes", 3_000, this::autoriserCommandes));
                    etapes.add(taper("rfx status", 3_000));
                    etapes.add(new Etape("peupler le monde " + monde, 5_000, () -> peupler(40, 40)));
                    etapes.add(new Etape("chauffe " + chauffeS + " s", chauffeS * 1_000, () -> { }));
                    etapes.add(taper("rfx top 20", 4_000));
                    etapes.add(taper("rfx report", 5_000));
                    etapes.add(taper("rfx status", 3_000));
                    if (monde == 1) {
                        etapes.add(new Etape("quitter le monde", 1_000, this::quitterLeMonde));
                    }
                }
            }
            default -> echec = "scénario inconnu : " + scenario;
        }
    }

    /** Comme le bouton « Sauvegarder et quitter » du menu de pause. */
    private void quitterLeMonde() {
        Minecraft mc = Minecraft.getInstance();
        enMonde = false;
        aRouvrir = true;
        quitteNs = System.nanoTime();
        mc.tell(() -> {
            if (mc.level != null) {
                mc.level.disconnect();
            }
            mc.clearLevel(new GenericDirtMessageScreen(Component.translatable("menu.savingLevel")));
            mc.setScreen(new TitleScreen());
            quitteNs = System.nanoTime();
            journal("monde quitté, retour au menu");
        });
    }

    // ------------------------------------------------------------------ souris

    /**
     * Le jeu se croit inactif : `MouseHandler.grabMouse()` ne capture alors jamais la souris
     * (BDC : « Sur Minecraft 1.20.1 un client qui se croit inactif ne capture jamais la
     * souris »). Le poste reste utilisable pendant l'essai, y compris en bureau à distance
     * plein écran. Le pilote joue ses scénarios par code, jamais par la souris.
     */
    private static void libererSouris() {
        Minecraft mc = Minecraft.getInstance();
        mc.setWindowActive(false);
        if (mc.mouseHandler.isMouseGrabbed()) {
            mc.mouseHandler.releaseMouse();
        }
    }

    @SubscribeEvent(priority = EventPriority.HIGHEST)
    public void sourisLibreImage(TickEvent.RenderTickEvent evenement) {
        libererSouris();
    }

    @SubscribeEvent(priority = EventPriority.HIGHEST)
    public void sourisLibreTick(TickEvent.ClientTickEvent evenement) {
        libererSouris();
    }

    /** Posté par `setScreen` avant la capture qui suit la fermeture d'un écran. */
    @SubscribeEvent(priority = EventPriority.HIGHEST)
    public void sourisLibreFermeture(ScreenEvent.Closing evenement) {
        libererSouris();
    }

    /** Un clic dans le monde capturerait la souris : il est annulé, le pilote n'en fait pas. */
    @SubscribeEvent(priority = EventPriority.HIGHEST)
    public void sourisLibreClic(InputEvent.MouseButton.Pre evenement) {
        if (Minecraft.getInstance().screen == null) {
            evenement.setCanceled(true);
        }
    }

    // ------------------------------------------------------------------ boucle

    @SubscribeEvent
    public void surImage(TickEvent.RenderTickEvent evenement) {
        if (evenement.phase != TickEvent.Phase.END || fini) {
            return;
        }
        Minecraft mc = Minecraft.getInstance();
        // Un jeu qui perd le focus se met en pause : l'essai ne mesurerait plus rien.
        if (mc.options != null) {
            mc.options.pauseOnLostFocus = false;
        }
        long maintenant = System.nanoTime();
        if (maintenant - debutNs > limiteNs) {
            terminer("limite de temps atteinte (" + limiteNs / 1_000_000_000L + " s)");
            return;
        }
        if (!enMonde) {
            attendreMonde(mc, maintenant);
            return;
        }
        MinecraftServer serveur = mc.getSingleplayerServer();
        if (serveur != null) {
            mettreAJourStats(serveur, maintenant);
        }
        if (film != null) {
            legendeFilm(mc, maintenant);
        }
        // Quelques secondes de marge avant de fermer des écrans, le temps que le chargement finisse.
        if (mc.screen != null && maintenant - entreeNs > 10_000_000_000L) {
            journal("écran fermé : " + mc.screen.getClass().getName());
            mc.setScreen(null);
        }
        try {
            envoyerFlux(maintenant);
        } catch (Throwable t) {
            terminer("chantier : " + t);
            return;
        }
        if (dansEtape || maintenant < prochainNs || maintenant - entreeNs < 20_000_000_000L) {
            return;
        }
        Etape etape = etapes.pollFirst();
        if (etape == null) {
            terminer(null);
            return;
        }
        dansEtape = true;
        try {
            etapeCourante = etape.nom();
            journal("étape : " + etape.nom());
            etape.action().run();
        } catch (Throwable t) {
            echec = "étape « " + etape.nom() + " » : " + t;
            journal("ÉCHEC " + echec);
            terminer(echec);
            return;
        } finally {
            dansEtape = false;
        }
        prochainNs = System.nanoTime() + etape.pauseMs() * 1_000_000L;
    }

    private void attendreMonde(Minecraft mc, long maintenant) {
        if (aRouvrir) {
            // Quinze secondes au menu : le temps que le serveur quitté ait fini d'écrire.
            if (!rouvert && mc.level == null && maintenant - quitteNs > 15_000_000_000L) {
                rouvert = true;
                journal("réouverture du monde " + monde);
                mc.createWorldOpenFlows().loadLevel(new TitleScreen(), monde);
            }
            if (!rouvert) {
                return;
            }
        }
        if (mc.level == null || mc.player == null) {
            return;
        }
        MinecraftServer serveur = mc.getSingleplayerServer();
        if (serveur == null || !serveur.isReady()) {
            return;
        }
        enMonde = true;
        entreeNs = maintenant;
        journal("en jeu après " + String.format(Locale.ROOT, "%.1f", (maintenant - debutNs) / 1e9)
                + " s");
        if (aRouvrir) {
            aRouvrir = false;
            return;
        }
        construire();
        if (echec != null) {
            terminer(echec);
        }
    }

    private void terminer(String raison) {
        if (fini) {
            return;
        }
        fini = true;
        arreterFilm();
        double duree = (System.nanoTime() - debutNs) / 1e9;
        StringBuilder json = new StringBuilder();
        json.append("{\n  \"scenario\": ").append(texte(scenario));
        json.append(",\n  \"duree_s\": ").append(String.format(Locale.ROOT, "%.1f", duree));
        json.append(",\n  \"entree_en_jeu\": ").append(enMonde);
        json.append(",\n  \"echec\": ").append(raison == null ? "null" : texte(raison));
        json.append(",\n  \"etapes_restantes\": ").append(etapes.size());
        json.append(",\n  \"commandes_chantier_non_envoyees\": ").append(flux.size());
        synchronized (erreursChantier) {
            json.append(",\n  \"erreurs_de_commande\": [");
            for (int i = 0; i < erreursChantier.size(); i++) {
                json.append(i == 0 ? "" : ", ").append(texte(erreursChantier.get(i)));
            }
            json.append("]");
        }
        json.append(",\n  \"commandes\": [");
        for (int i = 0; i < faits.size(); i++) {
            json.append(i == 0 ? "" : ", ").append(texte(faits.get(i)));
        }
        json.append("]\n}\n");
        try {
            Files.createDirectories(sortie);
            Files.writeString(sortie.resolve("termine.json"), json, StandardCharsets.UTF_8);
        } catch (IOException e) {
            LOGGER.warn("[rfxessai] bilan non écrit : {}", e.toString());
        }
        journal(raison == null ? "scénario terminé, fermeture du jeu"
                : "scénario interrompu (" + raison + "), fermeture du jeu");
        Minecraft.getInstance().stop();
    }

    private static String texte(String valeur) {
        StringBuilder b = new StringBuilder("\"");
        for (char c : valeur.toCharArray()) {
            switch (c) {
                case '"' -> b.append("\\\"");
                case '\\' -> b.append("\\\\");
                case '\n' -> b.append("\\n");
                case '\r' -> b.append("\\r");
                case '\t' -> b.append("\\t");
                default -> b.append(c < 0x20 ? String.format("\\u%04x", (int) c) : String.valueOf(c));
            }
        }
        return b.append('"').toString();
    }
}
