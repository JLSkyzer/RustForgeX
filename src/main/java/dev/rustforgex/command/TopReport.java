package dev.rustforgex.command;

import dev.rustforgex.instrument.ProbeRegistry;
import net.minecraft.network.chat.ClickEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.HoverEvent;
import net.minecraft.network.chat.MutableComponent;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * C-38 : composition du rapport affiché par {@code /rfx top} (C-35).
 *
 * <p>Cahier des charges : PARTIE 5.33 et 5.36. Maturité : {@code STABLE}.
 *
 * <p>Séparé de la commande pour être testable sans démarrer Minecraft. Il ne fait
 * aucun appel natif : il met en forme un classement déjà lu.
 *
 * <h2>Un coût dit toujours d'où il vient</h2>
 *
 * <p>Quand aucune sonde n'est armée, la seule mesure disponible est l'échantillonnage
 * de piles (R-322), qui est statistique. Le classement porte donc la provenance de
 * chaque coût, et le rapport l'affiche. Un nombre sans sa provenance ne se compare pas.
 *
 * <h2>Ce qui n'est pas mesuré n'est pas affiché comme mesuré</h2>
 *
 * <p>Une unité sans aucune observation apparaît comme telle. Elle ne se voit pas
 * attribuer {@code 0 ns}, qui serait indiscernable d'une méthode réellement gratuite
 * (R-660).
 */
public final class TopReport {

    /** Préfixe commun à toutes les clés de traduction du rapport. */
    public static final String KEY_PREFIX = "rustforgex.top.";

    /** Nombre d'unités demandées par défaut. */
    public static final int DEFAULT_LIMIT = 15;

    private TopReport() {
        throw new AssertionError("classe utilitaire, non instanciable");
    }

    /**
     * Ce que la dernière session de chronométrage a réellement duré.
     *
     * <p>Le gouverneur coupe une session dès que le budget est dépassé (ADR-020). Sans
     * ce report, un opérateur à qui {@code /rfx profile 60} a promis soixante secondes
     * lit ensuite un classement vide, et rien ne lui dit que la fenêtre a été fermée au
     * bout de trois ticks — il conclut à une absence de couverture. Une campagne
     * entière l'a conclu à tort (ADR-030).
     *
     * @param requestedTicks durée demandée ; {@code 0} si aucune session n'a eu lieu
     * @param grantedTicks durée réellement obtenue
     * @param cancelled {@code true} si le gouverneur l'a coupée
     */
    public record Session(long requestedTicks, long grantedTicks, boolean cancelled) {
    }

    /**
     * Compose les lignes du rapport.
     *
     * @param top classement décodé, ou {@code null} s'il est indisponible
     * @param registry registre des sondes, pour retrouver les noms, ou {@code null}
     * @return les lignes à afficher, jamais vides
     */
    public static List<Component> lines(Map<String, Object> top, ProbeRegistry registry) {
        return lines(top, registry, null);
    }

    /**
     * Compose les lignes du rapport, en disant ce que le chronométrage a duré.
     *
     * @param top classement décodé, ou {@code null} s'il est indisponible
     * @param registry registre des sondes, pour retrouver les noms, ou {@code null}
     * @param session dernière session de chronométrage, ou {@code null} si inconnue
     * @return les lignes à afficher, jamais vides
     */
    public static List<Component> lines(Map<String, Object> top, ProbeRegistry registry,
            Session session) {
        if (top == null) {
            return List.of(Component.translatable(KEY_PREFIX + "unavailable"));
        }

        long tracked = longOf(top, "tracked");
        long measured = longOf(top, "measured");
        long tickNs = longOf(top, "tick_ns");
        List<Component> lines = new ArrayList<>();
        lines.add(Component.translatable(KEY_PREFIX + "summary", measured, tracked,
                Component.literal(milliseconds(tickNs))));

        if (measured == 0) {
            // Aligner des unités à zéro donnerait à croire qu'on a mesuré et trouvé
            // zéro. On n'a rien mesuré : c'est une information différente, et plus
            // utile — elle dit d'aller voir pourquoi.
            lines.add(Component.translatable(KEY_PREFIX + "nothing_measured"));
            appendSession(lines, session);
            return List.copyOf(lines);
        }

        Object entries = top.get("entries");
        if (entries instanceof List<?> list) {
            int rank = 0;
            for (Object element : list) {
                if (!(element instanceof Map<?, ?> raw)) {
                    continue;
                }
                @SuppressWarnings("unchecked")
                Map<String, Object> entry = (Map<String, Object>) raw;
                if (rankingCost(entry) == 0) {
                    // Le classement est décroissant : la première unité sans coût
                    // signale que toutes les suivantes n'en ont pas non plus.
                    break;
                }
                lines.add(describe(++rank, entry, registry, tickNs));
            }
        }
        appendSession(lines, session);
        return List.copyOf(lines);
    }

    /**
     * Ajoute, s'il y a lieu, ce que le dernier chronométrage a réellement duré.
     *
     * <p>Rien n'est dit quand la session est allée à son terme : c'est le cas normal, et
     * l'annoncer à chaque fois noierait le seul message qui compte.
     */
    private static void appendSession(List<Component> lines, Session session) {
        if (session == null || !session.cancelled() || session.requestedTicks() == 0) {
            return;
        }
        lines.add(Component.translatable(KEY_PREFIX + "profile_cancelled",
                session.grantedTicks(), session.requestedTicks()));
    }

    /**
     * Décrit une unité de travail en une ligne.
     *
     * <p>Le mod propriétaire vient en premier : qui exploite un serveur veut savoir quel
     * mod lui coûte, et agira sur ce mod — pas sur une classe. La part du tick vient
     * ensuite, parce que « 6 % du tick » dit quoi faire là où « 268 µs » ne dit rien.
     */
    private static Component describe(int rank, Map<String, Object> entry,
            ProbeRegistry registry, long tickNs) {
        int probeId = (int) longOf(entry, "probe_id");
        String name = registry == null ? null : registry.nameOf(probeId);
        String owner = registry == null ? null : registry.ownerOf(probeId);
        long cost = rankingCost(entry);

        return Component.translatable(KEY_PREFIX + "entry",
                rank,
                Component.literal(owner == null ? "?" : owner),
                explainable(name == null
                        ? Component.translatable(KEY_PREFIX + "unnamed", probeId)
                        : Component.literal(name), entry),
                Component.literal(share(cost, tickNs)),
                Component.literal(microseconds(cost)),
                source(entry),
                Component.literal(String.format(Locale.ROOT, "%.1f",
                        longOf(entry, "calls_per_tick_x100") / 100.0)),
                Component.literal(stringOf(entry, "heat")));
    }

    /**
     * Le nom d'une unité, qui propose {@code /rfx why} au clic (ADR-063) : l'opérateur
     * qui voit un coupable demande aussitôt pourquoi il n'est pas déporté.
     *
     * <p>La commande est proposée, pas exécutée : elle s'inscrit dans la barre de saisie.
     */
    private static Component explainable(MutableComponent name, Map<String, Object> entry) {
        String hex = stringOf(entry, "work_id_hex");
        if ("?".equals(hex)) {
            return name;
        }
        return name.withStyle(style -> style
                .withClickEvent(new ClickEvent(ClickEvent.Action.SUGGEST_COMMAND,
                        "/rfx why " + hex))
                .withHoverEvent(new HoverEvent(HoverEvent.Action.SHOW_TEXT,
                        Component.translatable(KEY_PREFIX + "why_hint", hex))));
    }

    /**
     * Coût qui ordonne le classement : la moyenne sur une fenêtre longue
     * ({@code window_ns_per_tick}, ADR-037), à défaut le coût instantané.
     *
     * <p>Afficher un autre chiffre que celui qui ordonne rendrait le classement
     * incompréhensible : une unité à 0 µs passerait devant une unité à 300 µs. Le repli
     * ne sert qu'avec un natif antérieur au schéma 2 du classement.
     *
     * @param entry une entrée décodée du classement
     * @return le coût par tick, en nanosecondes
     */
    public static long rankingCost(Map<String, Object> entry) {
        long window = longOf(entry, "window_ns_per_tick");
        return window > 0 ? window : longOf(entry, "cost_ns_per_tick");
    }

    /**
     * Part du tick prise par une unité.
     *
     * <p>Rendue vide tant qu'aucun tick n'a été clôturé : diviser par zéro ou choisir un
     * total plausible reviendrait à publier un chiffre que personne n'a mesuré (R-660).
     */
    static String share(long costNs, long tickNs) {
        if (tickNs == 0) {
            return "—";
        }
        return String.format(Locale.ROOT, "%.1f %%", costNs * 100.0 / tickNs);
    }

    /** Nanosecondes en millisecondes, ou une marque si le tick n'est pas connu. */
    private static String milliseconds(long nanos) {
        return nanos == 0 ? "—" : String.format(Locale.ROOT, "%.1f ms", nanos / 1_000_000.0);
    }

    /**
     * Provenance du coût, en clair.
     *
     * <p>Le natif sérialise l'énumération sous son nom Rust ; la traduire ici plutôt
     * que d'exposer {@code Probe} et {@code Sampling} évite de faire fuir un détail de
     * l'autre côté de la frontière dans une interface joueur.
     */
    static Component source(Map<String, Object> entry) {
        String raw = stringOf(entry, "source");
        return switch (raw) {
            case "Probe" -> Component.translatable(KEY_PREFIX + "source.probe");
            case "Sampling" -> Component.translatable(KEY_PREFIX + "source.sample");
            case "None" -> Component.literal("—");
            default -> Component.literal(raw);
        };
    }

    /** Nanosecondes en microsecondes, avec une décimale. */
    static String microseconds(long nanos) {
        return String.format(Locale.ROOT, "%.1f us", nanos / 1_000.0);
    }

    private static long longOf(Map<String, Object> table, String key) {
        Object value = table == null ? null : table.get(key);
        return value instanceof Long number ? number : 0L;
    }

    private static String stringOf(Map<String, Object> table, String key) {
        Object value = table == null ? null : table.get(key);
        return value instanceof String text ? text : "?";
    }
}
