package dev.rustforgex;

import dev.rustforgex.bootstrap.Bootstrap;
import com.mojang.logging.LogUtils;
import dev.rustforgex.bridge.CborReader;
import dev.rustforgex.bridge.NativeBridge;
import dev.rustforgex.bridge.StatusDecoder;
import dev.rustforgex.command.DiscoveryReport;
import dev.rustforgex.command.StatusReport;
import dev.rustforgex.config.Configuration;
import dev.rustforgex.forge.EventDispatchTable;
import dev.rustforgex.forge.EventListenerInventory;
import dev.rustforgex.forge.EventObserver;
import dev.rustforgex.diag.ErrorCode;
import dev.rustforgex.diag.Incident;
import dev.rustforgex.diag.IncidentRecorder;
import dev.rustforgex.diag.HaltWatch;
import dev.rustforgex.diag.SubsystemWatch;
import dev.rustforgex.forge.ForgeVersions;
import dev.rustforgex.forge.HookGuard;
import dev.rustforgex.forge.ModDiscovery;
import dev.rustforgex.forge.ModSource;
import dev.rustforgex.telemetry.Anonymizer;
import dev.rustforgex.telemetry.MetricSet;
import dev.rustforgex.telemetry.MetricsJson;
import dev.rustforgex.telemetry.Telemetry;
import dev.rustforgex.forge.TickCycle;
import dev.rustforgex.instrument.Instrumentation;
import dev.rustforgex.instrument.ModOwnerResolver;
import dev.rustforgex.instrument.ProbeRegistry;
import dev.rustforgex.instrument.RfxProbes;
import dev.rustforgex.instrument.ProbeSink;
import dev.rustforgex.instrument.StackSampler;
import dev.rustforgex.instrument.UnknownFrameIndex;
import dev.rustforgex.analysis.CallGraphLink;
import dev.rustforgex.analysis.ModuleLayerLibrary;
import dev.rustforgex.db.WorkloadDbLink;
import dev.rustforgex.sched.ExternalLoadReporter;
import dev.rustforgex.sched.ExternalLoadSensor;
import net.minecraft.network.chat.Component;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.function.IntConsumer;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import java.util.concurrent.Executors;

/**
 * État global de RUSTFORGE-X côté Java.
 *
 * <p>Composants : C-01 (intégration), C-02 (démarrage), C-38 (statut).
 * Maturité : {@code STABLE}.
 *
 * <p>Point unique de rassemblement entre la configuration, le rapport de démarrage et
 * le runtime natif. Tout le reste du mod passe par ici plutôt que d'appeler la
 * frontière directement.
 *
 * <p>Aucune méthode ne lève d'exception : un mod d'optimisation qui empêche le jeu de
 * démarrer est pire que pas de mod du tout.
 */
public final class RfxRuntime {

    private static final org.slf4j.Logger LOGGER = LogUtils.getLogger();

    /**
     * Code du niveau de sonde le plus profond, tel que le natif le décode.
     *
     * <p>Trois : {@code OFF}, {@code COUNTER}, {@code TIMED}, {@code DEEP}. Une session
     * de diagnostic demande le maximum — l'opérateur veut des durées par appel, c'est
     * tout l'objet de sa demande.
     */
    private static final int DEEP_PROBE_LEVEL = 3;

    private static volatile RfxRuntime instance;

    private final Configuration configuration;
    private final Bootstrap.Report report;
    private final boolean observeOnly;
    private final NativeBridge bridge;
    private final TickCycle tickCycle;
    private final ProbeSink probeSink;
    private final Instrumentation instrumentation;

    /**
     * Relevé de charge externe pour l'ordonnanceur (R-421, ADR-046), ou {@code null} si
     * le runtime natif n'est pas actif.
     */
    private final ExternalLoadReporter loadReporter;

    /**
     * Base des unités de travail (C-09, ADR-049), ou {@code null} si le runtime natif
     * n'est pas actif ou si {@code cache.enabled} vaut {@code false}. Démarrée quand
     * l'inventaire des mods est connu, par {@link #discoverMods}.
     */
    private final WorkloadDbLink dbLink;

    /**
     * Graphe d'appel (C-07, ADR-051), ou {@code null} si le runtime natif n'est pas
     * actif, si {@code analysis.enabled} vaut {@code false}, si rien n'est sondé — sans
     * sonde, aucune unité ne devient chaude — ou si le mod n'est pas dans une couche de
     * modules. Démarré avec l'inventaire des mods, par {@link #discoverMods} : le jeu a
     * fini de charger, la lecture des archives ne le retarde pas.
     */
    private final CallGraphLink callGraphLink;

    /**
     * Inventaire des mods, ou {@code null} tant que la découverte n'a pas eu lieu.
     *
     * <p>{@code volatile} : dressé sur le fil de chargement, lu depuis le fil serveur
     * quand une commande le demande.
     */
    private volatile ModDiscovery modDiscovery;

    /** Source de l'inventaire, pour attribuer les gestionnaires d'événements (C-06). */
    private volatile ModSource modSource;

    /**
     * Racine de travail, {@code <gameDir>/rustforgex}.
     *
     * <p>Retenue pour deux usages : écrire les rapports sous {@code reports/}, et servir
     * de racine à l'anonymisation (R-571) — c'est le chemin qu'un rapport ne doit pas
     * révéler.
     */
    private final Path root;
    private final EventObserver eventObserver;

    /** Consignation des incidents dans {@code crash/} (C-35, T-411). */
    private final IncidentRecorder incidents;
    private final HaltWatch haltWatch;
    /** Arrête côté Java ce que le natif a désactivé après des panics (ADR-110). */
    private final SubsystemWatch subsystemWatch;
    private final StatusDecoder statusDecoder;

    /**
     * Gardes des accroches de C-01, pour leurs métriques.
     *
     * <p>{@code volatile} : rattachées sur le fil de chargement, lues depuis le fil
     * serveur quand une commande relève les métriques.
     */
    private volatile List<HookGuard> hooks = List.of();

    private RfxRuntime(
            Path root,
            Configuration configuration,
            Bootstrap.Report report,
            boolean observeOnly,
            NativeBridge bridge,
            boolean clientSide,
            Map<String, String> versions,
            ModSource mods) {
        this.root = root;
        // Avant tout le reste : un incident peut survenir dès le premier tick, et le
        // relevé des métriques qu'il déclenche tolère un runtime incomplet.
        this.incidents = new IncidentRecorder(root.resolve("crash"), versions, this::metrics,
                Anonymizer.ofSystem(root), REPORT_WRITER,
                configuration.getBoolean("diagnostics.report_on_incident"));
        this.subsystemWatch = new SubsystemWatch(this::stopSubsystem);
        this.haltWatch = new HaltWatch(
                this::watchedStatus, REPORT_WRITER, this::recordIncident, this::halt);
        this.statusDecoder = new StatusDecoder(LOGGER::warn);
        this.configuration = configuration;
        this.report = report;
        this.observeOnly = observeOnly;
        this.bridge = bridge;
        // Le cycle de tick et le puits de sondes n'existent que si le runtime natif
        // tourne : sans lui, aucune fenêtre à ouvrir, et surtout aucun appel à émettre
        // à chaque tick.
        boolean live = !observeOnly && report.ready();
        this.probeSink = live ? new ProbeSink(bridge, report.handle()) : null;
        this.tickCycle = live
                ? new TickCycle(bridge, report.handle(),
                        clientSide ? TickCycle.SIDE_CLIENT : TickCycle.SIDE_SERVER, probeSink)
                : null;
        if (tickCycle != null) {
            // Seule E-3001 est un incident : les autres refus du cycle de tick sont des
            // transitions refusées, comptées par `rejectedCalls` et sans trace à garder.
            tickCycle.onNativeError(panicsFrom("tick"));
            // Un arrêt venu des points d'entrée à tableau ne revient par aucun code.
            tickCycle.onHaltCheck(haltWatch::afterPanic);
        }
        if (probeSink != null) {
            probeSink.onNativeError(panicsFrom("probeBufferFlush"));
        }

        this.loadReporter = live
                ? new ExternalLoadReporter(new ExternalLoadSensor(), bridge, report.handle(),
                        panicsFrom("schedReportExternalLoad"))
                : null;
        if (loadReporter != null) {
            loadReporter.start();
        }

        this.dbLink = live && configuration.getBoolean("cache.enabled")
                ? new WorkloadDbLink(bridge, report.handle(), root.resolve("cache"), versions,
                        panicsFrom("dbSync"))
                : null;

        // C-05 avant C-04 : le profiler plafonne la profondeur des sondes, et une
        // sonde enregistrée alors qu'il est encore à l'arrêt serait armée à OFF.
        if (live) {
            bridge.profilerStart(report.handle());
        }
        this.instrumentation =
                Instrumentation.arm(live ? bridge : null, report.handle(), clientSide, mods,
                        configuration.getSelectors("overrides.disable"));
        if (instrumentation.registry() != null) {
            instrumentation.registry().onNativeError(panicsFrom("workloadRegister"));
        }

        // Sans cet appel, le bytecode injecté s'exécute et sort à sa première ligne :
        // `RfxProbes.enter` teste le puits avant tout, et un puits nul rend chaque
        // sonde inerte. La table des niveaux, elle, était bien transmise à chaque
        // tick — d'où un système qui semblait armé, publiait 2 647 méthodes sondées,
        // et ne mesurait que par échantillonnage de piles.
        //
        // Après l'armement, et pas avant : c'est lui qui distribue les identifiants
        // dont la table des niveaux est indexée.
        if (probeSink != null && instrumentation.armed()) {
            // Table vide : à cet instant aucune classe n'a encore été transformée, donc
            // aucune unité de travail n'existe. Aller la chercher ici ne rapporterait
            // rien et consommerait la table en attente. C'est `TickCycle`, à chaque fin
            // de tick, qui la livre — et il le fait dès le premier.
            RfxProbes.install(probeSink, new byte[0]);
        }

        // L'échantillonnage n'a de sens que si des sondes existent : c'est le registre
        // qui sait à quelle méthode répond chaque identifiant (PARTIE 5.5, R-322).
        if (tickCycle != null && instrumentation.registry() != null
                && StackSampler.samplingAllowed()) {
            // Un quart du budget de profilage (H-07) : sous la charge où il coûte, c'est le
            // poste dominant (ADR-036), et il doit laisser de la place aux sondes.
            double budget = configuration.getLong("profiler.cpu_budget_pct") / 100.0 / 4.0;
            tickCycle.enableSampling(instrumentation.registry().frameIndex(), budget);
        }

        // La couche du mod est celle du jeu : ses ancêtres portent les bibliothèques et
        // le JDK. Hors d'une couche (tests), la hiérarchie serait incomplète : rien.
        ModuleLayer gameLayer = RfxRuntime.class.getModule().getLayer();
        this.callGraphLink = live && configuration.getBoolean("analysis.enabled")
                && instrumentation.armed() && gameLayer != null
                ? new CallGraphLink(bridge, report.handle(),
                        () -> ModuleLayerLibrary.of(gameLayer),
                        (int) configuration.getLong("analysis.cpu_budget_pct"),
                        panicsFrom("analysisStep"),
                        configuration.getBoolean("cache.enabled")
                                ? root.resolve("cache").resolve("hierarchy.bin")
                                : null)
                : null;

        // C-06, étape 1 : observer le bus sans y toucher. Aucun auditeur tiers n'est
        // enveloppé, donc aucun risque pour R-330 ; le coût, lui, reste à mesurer.
        this.eventObserver = live ? EventObserver.onForgeBus(this::recordIncident) : null;
        if (eventObserver != null) {
            eventObserver.start();
        }
    }

    /**
     * Démarre le runtime : configuration, vérification de Forge, puis C-02.
     *
     * @param root racine de travail, {@code <gameDir>/rustforgex}
     * @param clientSide {@code true} côté client, {@code false} côté serveur dédié
     * @param forgeVersion version rapportée par Forge, pour FM-01
     * @param versions versions de l'installation, reprises dans les dumps d'incident
     * @param mods inventaire du chargeur
     * @return l'instance démarrée
     */
    public static synchronized RfxRuntime start(
            Path root, boolean clientSide, String forgeVersion, Map<String, String> versions,
            ModSource mods) {
        return start(root, loadConfiguration(root), clientSide, forgeVersion, versions, mods);
    }

    /**
     * Charge la configuration sans rien démarrer.
     *
     * <p>Séparée du démarrage parce qu'une décision se lit dans la configuration
     * <em>avant</em> qu'il y ait un runtime : {@code instrumentation.early_arm} dit à
     * quel moment démarrer, et ne peut donc pas être lue par ce qui a déjà démarré.
     *
     * @param root racine de travail, {@code <gameDir>/rustforgex}
     * @return la configuration effective, porteuse de ses avertissements
     */
    public static Configuration loadConfiguration(Path root) {
        return Configuration.load(root.resolve(Configuration.FILE_PATH), System::getProperty);
    }

    /**
     * Démarre le runtime avec une configuration déjà lue.
     *
     * @param root racine de travail
     * @param configuration configuration effective, telle que rendue par
     *     {@link #loadConfiguration(Path)}
     * @param clientSide {@code true} côté client
     * @param forgeVersion version rapportée par Forge, pour FM-01
     * @param versions versions de l'installation, reprises dans les dumps d'incident
     * @param mods inventaire du chargeur
     * @return l'instance démarrée
     */
    public static synchronized RfxRuntime start(
            Path root, Configuration configuration, boolean clientSide, String forgeVersion,
            Map<String, String> versions, ModSource mods) {
        // FM-01 : une version de Forge hors plage n'empêche pas le jeu de tourner ;
        // elle interdit toute transformation (E-1001, mode observation seule).
        boolean observeOnly = !ForgeVersions.isSupported(forgeVersion);

        Bootstrap.Report report;
        if (observeOnly) {
            report = new Bootstrap.Report(
                    Bootstrap.State.DEGRADED,
                    ErrorCode.FORGE_OUT_OF_RANGE,
                    "Version de Forge « " + forgeVersion + " » hors de la plage supportée "
                            + ForgeVersions.readableRange()
                            + " : RUSTFORGE-X reste en observation seule.",
                    0, null, 0, List.of());
        } else {
            report = Bootstrap.start(Bootstrap.Context.real(root, configuration, clientSide));
        }

        instance = new RfxRuntime(
                root, configuration, report, observeOnly, NativeBridge.real(), clientSide,
                versions, mods);
        return instance;
    }

    /** @return l'instance courante, ou {@code null} si le mod n'a pas encore démarré */
    public static RfxRuntime instance() {
        return instance;
    }

    /** @return la configuration effective */
    public Configuration configuration() {
        return configuration;
    }

    /** @return le rapport de démarrage produit par C-02 */
    public Bootstrap.Report report() {
        return report;
    }

    /** @return {@code true} si le runtime natif est actif */
    public boolean active() {
        return !observeOnly && report.ready();
    }

    /**
     * Cycle de tick, ou {@code null} si le runtime natif n'est pas actif.
     *
     * @return le pilote de la fenêtre de tick (IF-02)
     */
    public TickCycle tickCycle() {
        return tickCycle;
    }

    /**
     * Observateur du bus d'événements (C-06, étape 1).
     *
     * @return l'observateur, ou {@code null} si le runtime natif n'est pas actif
     */
    public EventObserver eventObserver() {
        return eventObserver;
    }

    /**
     * Dresse l'inventaire des mods (C-41), une fois pour la durée de la partie.
     *
     * <p>Appelé à {@code FMLLoadCompleteEvent} : plus tôt, la liste de Forge est
     * incomplète ; plus tard, des classes auraient déjà été sondées sans propriétaire.
     *
     * @param source d'où viennent les mods, injectable pour les tests
     * @return l'inventaire dressé, jamais {@code null}
     */
    public synchronized ModDiscovery discoverMods(ModSource source) {
        ModDiscovery found = ModDiscovery.from(source);
        this.modDiscovery = found;
        this.modSource = source;
        // L'environnement de la base comprend l'ensemble des mods : elle s'ouvre ici.
        if (dbLink != null) {
            dbLink.start(found.mods());
        }
        if (callGraphLink != null) {
            callGraphLink.start();
        }
        return found;
    }

    /**
     * Inventaire des mods (C-41).
     *
     * @return l'inventaire, ou {@code null} si la découverte n'a pas encore eu lieu
     */
    public ModDiscovery modDiscovery() {
        return modDiscovery;
    }

    /**
     * Relève les métriques du runtime (C-34).
     *
     * <p>Un appel natif — celui du statut — puis une mise en forme. À n'appeler ni dans
     * un tick ni dans une boucle (INV-14).
     *
     * @return le recueil, jamais {@code null}
     */
    public MetricSet metrics() {
        Instrumentation instr = instrumentation;
        ProbeRegistry registry = instr == null ? null : instr.registry();
        ModDiscovery discovery = modDiscovery;
        EventObserver observer = eventObserver;
        EventDispatchTable events = observer == null ? null : observer.table();

        return Telemetry.collect(
                nativeStatus(),
                instr == null ? null : new Telemetry.InstrumentationCounts(
                        instr.armed(), instr.classesSeen(), instr.classesMissed(),
                        instr.methodsProbed(), instr.transformFailures(),
                        registry == null ? 0L : registry.requested(),
                        registry == null ? 0L : registry.unattributed(),
                        registry == null ? 0L : registry.disabled()),
                discovery == null ? null : new Telemetry.DiscoveryCounts(
                        discovery.modCount(), discovery.knownModules(),
                        discovery.knownPackages(), discovery.durationMs()),
                events == null ? null : new Telemetry.EventCounts(
                        events.dispatched(), events.knownTypes(),
                        events.timed(), events.abandoned()),
                samplingCounts(),
                hookCounts(),
                cacheCounts(),
                failureCounts(registry));
    }

    private Telemetry.FailureCounts failureCounts(ProbeRegistry registry) {
        TickCycle cycle = tickCycle;
        CallGraphLink link = callGraphLink;
        StackSampler sampler = cycle == null ? null : cycle.sampler();
        return new Telemetry.FailureCounts(
                registry == null ? 0L : registry.refused(),
                registry == null ? 0L : registry.failed(),
                RfxProbes.failedRecords(),
                cycle == null ? 0L : cycle.rejectedCalls(),
                statusDecoder.unreadable() + (link == null ? 0L : link.statusUnreadable()),
                sampler == null ? 0L : sampler.samplingFailures());
    }

    /** @return les compteurs des gardes rattachées, dans leur ordre de rattachement */
    /** Le seul cache tenu côté Java : la hiérarchie des classes (ADR-100). */
    private List<Telemetry.CacheCounts> cacheCounts() {
        if (callGraphLink == null) {
            return List.of();
        }
        return List.of(new Telemetry.CacheCounts("hierarchy", callGraphLink.cacheHits(),
                callGraphLink.cacheMisses(), callGraphLink.cacheCorrupt(),
                callGraphLink.cacheBytes()));
    }

    private List<Telemetry.HookCounts> hookCounts() {
        List<Telemetry.HookCounts> counts = new java.util.ArrayList<>();
        EventObserver observer = eventObserver;
        if (observer != null) {
            // Ses appels sont les événements comptés ; ils ne sont pas chronométrés comme
            // une accroche.
            HookGuard guard = observer.guard();
            counts.add(new Telemetry.HookCounts(guard.name(), observer.table().dispatched(), 0,
                    0, guard.failures(), guard.disabled()));
        }
        for (HookGuard guard : hooks) {
            counts.add(new Telemetry.HookCounts(guard.name(), guard.calls(), guard.timedCalls(),
                    guard.averageDurationNs(), guard.failures(), guard.disabled()));
        }
        return counts;
    }

    /**
     * Rattache les gardes des accroches, pour leurs métriques, et leur applique
     * {@code telemetry.enabled} : sans télémétrie, elles ne chronomètrent plus. Elles
     * comptent toujours leurs échecs — c'est ce qui protège le jeu (FM-02).
     *
     * @param guards les gardes du mod
     */
    public void attachHooks(List<HookGuard> guards) {
        boolean timed = telemetryEnabled();
        for (HookGuard guard : guards) {
            guard.timed(timed);
        }
        this.hooks = List.copyOf(guards);
    }

    /**
     * {@code telemetry.enabled} : la télémétrie qui tourne à chaque tick — chronométrage
     * des accroches, journal de tick — est-elle demandée ? Les relevés sur commande
     * ({@code /rfx status}, {@code /rfx report}) ne dépendent pas de cette option.
     *
     * @return {@code true} si la télémétrie de tick est active
     */
    public boolean telemetryEnabled() {
        return configuration.getBoolean("telemetry.enabled");
    }

    /** @return les compteurs de l'échantillonneur, ou {@code null} s'il n'a pas démarré */
    private Telemetry.SamplingCounts samplingCounts() {
        StackSampler sampler = tickCycle == null ? null : tickCycle.sampler();
        if (sampler == null) {
            return null;
        }
        UnknownFrameIndex unknown = sampler.discovery();
        return new Telemetry.SamplingCounts(
                sampler.samplesTaken(), sampler.samplesQueued(),
                sampler.samplesUnattributed(), sampler.samplesDropped(),
                unknown.distinct(), unknown.recorded(), unknown.distinctDropped());
    }

    /**
     * Ce que la dernière session de chronométrage a réellement duré (C-35).
     *
     * <p>Un appel natif, puis un décodage : à n'appeler ni dans un tick ni dans une
     * boucle (INV-14).
     *
     * @return la dernière session, ou {@code null} si le statut est indisponible
     */
    public dev.rustforgex.command.TopReport.Session lastProfilingSession() {
        Map<String, Object> profiler = profilerCounters();
        if (profiler == null) {
            return null;
        }
        return new dev.rustforgex.command.TopReport.Session(
                longOf(profiler, "profile_requested_ticks"),
                longOf(profiler, "profile_granted_ticks"),
                Boolean.TRUE.equals(profiler.get("profile_cancelled")));
    }

    /** Lit un entier des tables décodées, ou zéro s'il est absent ou d'un autre type. */
    private static long longOf(Map<String, Object> table, String key) {
        Object value = table == null ? null : table.get(key);
        return value instanceof Long number ? number : 0L;
    }

    /**
     * Recensement des méthodes chaudes qu'aucune sonde ne couvre (C-05,
     * {@code /rfx discover}).
     *
     * <p>Aucun appel natif : le recensement est tenu côté Java par l'échantillonneur de
     * piles, qui prélevait déjà ces trames sans les consigner. C'est ce qui le rend
     * gratuit en sondes — et donc utilisable là où en ajouter ne l'est plus (ADR-027).
     *
     * <p>Trie et alloue : à n'appeler ni dans un tick ni dans une boucle (INV-14).
     *
     * @param limit nombre maximal de méthodes
     * @return le recensement, ou {@code null} si l'échantillonneur n'a jamais démarré
     */
    public DiscoveryReport.Census unknownFrames(int limit) {
        UnknownFrameIndex index = discoveryIndex();
        if (index == null) {
            return null;
        }
        Instrumentation instr = instrumentation;
        ProbeRegistry registry = instr == null ? null : instr.registry();

        List<DiscoveryReport.Row> rows = new java.util.ArrayList<>();
        for (UnknownFrameIndex.Sighting sighting : index.top(limit)) {
            // Le mod propriétaire se résout par le nom de classe : ces méthodes n'ont
            // pas de sonde, donc pas d'identifiant par où passer.
            String owner = registry == null
                    ? ModOwnerResolver.UNKNOWN
                    : registry.ownerOfClass(sighting.className().replace('.', '/'));
            if (registry != null
                    && registry.disables(owner, sighting.className(), sighting.methodName())) {
                // Une unité écartée par overrides.disable n'est pas montrée non plus.
                continue;
            }
            rows.add(new DiscoveryReport.Row(owner, sighting.label(), sighting.samples()));
        }
        return new DiscoveryReport.Census(
                tickCycle.sampler().samplesTaken(), index.recorded(),
                index.distinct(), index.distinctDropped(), List.copyOf(rows));
    }

    /**
     * {@link #unknownFrames} hors du fil du serveur, sur le fil des rapports (R-601).
     *
     * <p>Le classement parcourt jusqu'à {@link UnknownFrameIndex#CAPACITY} entrées : table
     * pleine, le premier appel coûtait 2 à 10 ms avant que le JIT ne s'en mêle, et un
     * {@code /rfx discover} est trop rare pour que ce code soit jamais compilé. Le
     * recensement se lit sans verrou ; la commande renvoie son message sur le fil du
     * serveur.
     *
     * @param limit nombre maximal de lignes
     * @return le recensement, éventuellement {@code null} s'il n'a pas démarré
     */
    public CompletableFuture<DiscoveryReport.Census> unknownFramesAsync(int limit) {
        return CompletableFuture.supplyAsync(() -> unknownFrames(limit), REPORT_WRITER);
    }

    /**
     * Vide le recensement des trames inconnues.
     *
     * @return {@code false} si l'échantillonneur n'a jamais démarré
     */
    public boolean resetDiscovery() {
        UnknownFrameIndex index = discoveryIndex();
        if (index == null) {
            return false;
        }
        index.reset();
        return true;
    }

    /** @return le recensement de l'échantillonneur, ou {@code null} s'il n'a pas démarré */
    private UnknownFrameIndex discoveryIndex() {
        if (tickCycle == null || tickCycle.sampler() == null) {
            return null;
        }
        return tickCycle.sampler().discovery();
    }

    /**
     * Classement des unités les plus coûteuses (C-35, {@code /rfx top}).
     *
     * <p>Un appel natif, puis un décodage. Comme le statut, à n'appeler ni dans un tick
     * ni dans une boucle (INV-14).
     *
     * @param limit nombre maximal d'entrées
     * @return le classement décodé, ou {@code null} s'il est indisponible
     */
    public Map<String, Object> topWorkloads(int limit) {
        if (!active()) {
            return null;
        }
        return decodeTable(bridge.profilerTop(report.handle(), Math.max(limit, 0)),
                "Classement");
    }

    /**
     * Fiche d'une unité de travail (C-35, {@code /rfx why}, {@code /rfx workload},
     * ADR-063).
     *
     * <p>Un appel natif, puis un décodage ; à n'appeler ni dans un tick ni dans une
     * boucle (INV-14). Le natif n'attend pas l'analyse : si elle construit un graphe à
     * ce moment, la fiche le dit au lieu de bloquer.
     *
     * @param workId les 64 bits du {@code WorkId}
     * @return la fiche décodée, ou {@code null} si elle est indisponible
     */
    public Map<String, Object> explainWorkload(long workId) {
        if (!active()) {
            return null;
        }
        return decodeTable(bridge.workloadExplain(report.handle(), workId), "Fiche");
    }

    /**
     * Décode un blob CBOR rendu par le natif en table, ou {@code null}.
     *
     * <p>Distinguer les causes d'un résultat absent : sans cela, « indisponible »
     * recouvre le natif muet et le blob illisible, qui n'ont ni la même cause ni le même
     * correctif. Une invocation de {@code /rfx top} sur deux échouait sans qu'on sache
     * par où, et deux hypothèses successives se sont révélées fausses.
     *
     * @param blob blob rendu par le natif, éventuellement {@code null}
     * @param what nom de ce qui est demandé, pour le journal
     */
    private static Map<String, Object> decodeTable(byte[] blob, String what) {
        if (blob == null || blob.length == 0) {
            LOGGER.debug("{} indisponible : le natif n'a rien rendu ({}).",
                    what, blob == null ? "null" : "0 octet");
            return null;
        }
        try {
            Object decoded = CborReader.decode(blob);
            if (decoded instanceof Map<?, ?> table) {
                return cast(table);
            }
            LOGGER.debug("{} indisponible : {} octets décodés en {}, pas en table.",
                    what, blob.length,
                    decoded == null ? "null" : decoded.getClass().getSimpleName());
            return null;
        } catch (CborReader.InvalidCbor | RuntimeException e) {
            // Un résultat illisible n'est pas une panne du jeu : la commande dira qu'il
            // est indisponible, et le tick continue.
            LOGGER.debug("{} indisponible : {} octets illisibles ({}).",
                    what, blob.length, e.toString());
            return null;
        }
    }

    /**
     * Ouvre une session de diagnostic à la demande de l'opérateur (C-35).
     *
     * <p>Le plafond automatique vaut {@code COUNTER} tant que le profileur est à
     * {@code LIGHT}, et il n'en sort qu'après une ligne de base — soixante-quatre
     * minutes à la cadence par défaut (ADR-024). Aucune sonde n'est donc chronométrée
     * pendant la première heure, et {@code /rfx top} ne peut rendre que de
     * l'échantillonnage.
     *
     * <p>Cette porte ne désarme rien : le gouverneur reste maître à la baisse et annule
     * la session dès que le budget est dépassé.
     *
     * @param seconds durée demandée, en secondes
     * @return {@code true} si la session est ouverte
     */
    public boolean requestProfilingDepth(int seconds) {
        if (!active() || seconds <= 0) {
            return false;
        }
        // Vingt ticks par seconde : le nominal du serveur. Une session demandée en
        // secondes se compte en ticks, et un serveur qui rame la verra durer plus
        // longtemps en temps réel — ce qui est le bon comportement, puisque c'est en
        // ticks que le profilage travaille.
        int ticks = seconds * 20;
        return bridge.profilerRequestDepth(report.handle(), DEEP_PROBE_LEVEL, ticks) == 0;
    }

    /**
     * Écrit un rapport de métriques exploitable (C-34, C-35).
     *
     * <p>Le fichier est nommé par l'horodatage, jamais écrasé : deux rapports pris à
     * deux moments sont deux observations, et l'un ne remplace pas l'autre.
     *
     * <p>Les chemins y sont anonymisés (R-571) : un rapport est fait pour être envoyé.
     *
     * <p>Seul le relevé des métriques a lieu sur le fil appelant : il lit l'état du
     * runtime. Le rendu et l'écriture du fichier se font hors du fil du serveur (R-601) :
     * écrits sur le fil, ils l'occupaient jusqu'à 7,6 ms, au-delà du budget de 5 ms
     * (mesure T-421 du 2026-10-10).
     *
     * @return le chemin du rapport, une fois écrit ; une {@link IOException} enveloppée
     *     si le fichier ne peut l'être
     */
    public CompletableFuture<Path> writeReportAsync() {
        MetricSet snapshot = metrics();
        logDroppedRecordsByThread();
        Anonymizer anonymizer = Anonymizer.ofSystem(root);
        Path file = root.resolve("reports")
                // À la milliseconde : à la seconde, deux rapports demandés dans la même
                // seconde s'écrasaient (20 demandes en 20 ticks, mesure T-421 du
                // 2026-10-10), contre la promesse « jamais écrasé ». Deux commandes sont
                // séparées d'un tick au moins, 50 ms.
                .resolve("rfx-report-" + Instant.now().toEpochMilli() + ".json");
        // Les types se relèvent ici, les chaînes sur le fil d'écriture : parcourir tous
        // les auditeurs d'un modpack ne tient pas dans le budget d'une commande.
        EventObserver observer = eventObserver;
        List<Class<?>> eventTypes = observer == null ? List.of()
                : observer.table().snapshot().stream()
                        .<Class<?>>map(stats -> stats.eventClass())
                        .toList();
        ModSource mods = this.modSource;
        Path eventsFile = file.resolveSibling(
                file.getFileName().toString().replace("rfx-report-", "rfx-events-"));
        return CompletableFuture.supplyAsync(() -> {
            try {
                Files.createDirectories(file.getParent());
                Files.writeString(file, MetricsJson.render(snapshot, anonymizer),
                        StandardCharsets.UTF_8);
                if (observer != null && mods != null) {
                    writeEventListeners(eventsFile, observer, eventTypes, mods);
                }
                return file;
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }, REPORT_WRITER);
    }

    /**
     * C-06, étape 2 : écrit à côté du rapport la chaîne des gestionnaires de chaque type
     * d'événement vu passer. Un échec ne prive pas du rapport.
     */
    private static void writeEventListeners(Path file, EventObserver observer,
            List<Class<?>> eventTypes, ModSource mods) {
        ModOwnerResolver owners = new ModOwnerResolver(mods);
        EventListenerInventory.Snapshot listeners =
                observer.listeners(eventTypes, owners::ownerOf);
        if (!listeners.readable()) {
            LOGGER.warn("Gestionnaires d'événements illisibles ({}) ; le rapport est "
                    + "écrit sans eux, le jeu n'est pas affecté.", listeners.failure());
        }
        try {
            Files.writeString(file, EventListenerInventory.toJson(listeners),
                    StandardCharsets.UTF_8);
        } catch (IOException e) {
            LOGGER.warn("Écriture de {} impossible ; le jeu n'est pas affecté.",
                    file.getFileName(), e);
        }
    }

    /**
     * Dit au journal quels fils ont écarté des enregistrements de sonde : le compteur
     * du natif donne le total sans dire où ils se perdent (R-709).
     */
    private void logDroppedRecordsByThread() {
        if (probeSink == null) {
            return;
        }
        String detail = probeSink.threads().stream()
                .filter(thread -> thread.dropped() > 0)
                .map(thread -> thread.name() + " : " + thread.dropped())
                .collect(java.util.stream.Collectors.joining(", "));
        if (!detail.isEmpty()) {
            LOGGER.info("Enregistrements de sonde écartés par fil depuis son attachement : {}"
                    + " (mesure partielle, le jeu n'est pas affecté).", detail);
        }
    }

    /**
     * Préchauffe le rapport sans l'écrire : relevé et mise en forme des métriques, et
     * démarrage du fil d'écriture. Le premier {@code /rfx report} payait sinon le
     * chargement de ces classes sur le fil du serveur — 6,7 ms au premier appel contre
     * 0,3 ms ensuite (mesure T-421 du 2026-10-10). Aucun fichier n'est écrit.
     */
    public void warmUpReports() {
        MetricsJson.render(metrics(), Anonymizer.ofSystem(root));
        REPORT_WRITER.execute(() -> { });
    }

    /**
     * Fil unique, démon, qui écrit les rapports, les dumps d'incident et le journal de
     * tick : ce qui est demandé deux fois de suite s'écrit dans l'ordre, et ce fil
     * n'empêche jamais la JVM de s'arrêter.
     */
    static final Executor REPORT_WRITER = Executors.newSingleThreadExecutor(task -> {
        Thread thread = new Thread(task, "rustforgex-report");
        thread.setDaemon(true);
        return thread;
    });

    /**
     * Vérifie le confinement des panics : {@code /rfx panic-test} (C-38, ADR-015).
     *
     * <p>Mode {@code debug} uniquement ; ailleurs, rien n'est appelé. Une panic confinée
     * est consignée comme incident (T-411).
     *
     * @return le résultat, jamais {@code null}
     */
    public dev.rustforgex.command.ContainmentCheck.Outcome panicTest() {
        dev.rustforgex.command.ContainmentCheck.Outcome outcome =
                dev.rustforgex.command.ContainmentCheck.run(active() ? bridge : null,
                        report.handle(), configuration.mode(), this::nativeStatus,
                        this::recordIncident);
        // Une panic de plus peut être celle qui arrête le runtime.
        haltWatch.afterPanic();
        return outcome;
    }

    /**
     * Halt d'urgence (PARTIE 5.27, SM-06) : le natif s'est déclaré {@code HALTED}, le côté
     * Java cesse de mesurer, d'analyser et d'écrire. Appelé hors du fil du jeu ; le
     * runtime reste en place pour les commandes de diagnostic et se ferme à l'arrêt.
     */
    private void halt() {
        LOGGER.warn("Runtime natif en HALTED après des paniques répétées : sondes, "
                + "échantillonnage, analyse et base arrêtés. Le jeu continue en Java pur.");
        RfxProbes.uninstall();
        instrumentation.disarm();
        if (tickCycle != null) {
            tickCycle.halt();
        }
        if (loadReporter != null) {
            loadReporter.stop();
        }
        if (callGraphLink != null) {
            callGraphLink.stop();
        }
        if (dbLink != null) {
            dbLink.stop();
        }
        if (eventObserver != null) {
            eventObserver.stop();
        }
    }

    /** Le statut, tel que relu après une panic et à intervalle fixe. */
    private Map<String, Object> watchedStatus() {
        Map<String, Object> status = nativeStatus();
        subsystemWatch.observe(status);
        return status;
    }

    /**
     * R-523, ADR-110 : arrête côté Java le seul sous-système désactivé ; le jeu continue
     * en Java normal. Appelé hors du fil du jeu. Les rapports n'ont rien à arrêter : le
     * natif les refuse déjà.
     */
    private void stopSubsystem(String name) {
        switch (name) {
            case "profiling" -> {
                RfxProbes.uninstall();
                if (instrumentation != null) {
                    instrumentation.disarm();
                }
                if (tickCycle != null) {
                    tickCycle.suspendMeasurement();
                }
            }
            case "analysis" -> {
                if (callGraphLink != null) {
                    callGraphLink.stop();
                }
            }
            case "database" -> {
                if (dbLink != null) {
                    dbLink.stop();
                }
            }
            case "load_report" -> {
                if (loadReporter != null) {
                    loadReporter.stop();
                }
            }
            default -> { }
        }
    }

    /**
     * Destinataire des codes d'erreur d'un point d'entrée natif : seule une panic
     * (E-3001) est un incident, les autres refus sont comptés par leur appelant.
     */
    private IntConsumer panicsFrom(String entry) {
        return code -> {
            if (ErrorCode.fromNativeCode(code) == ErrorCode.PANIC_CAUGHT) {
                recordIncident(Incident.nativePanic(entry));
            }
        };
    }

    /**
     * Consigne un incident dans {@code crash/} (C-35, T-411).
     *
     * <p>Ne lève jamais et ne bloque pas : le relevé des métriques a lieu ici, l'écriture
     * sur le fil des rapports. Le même échec n'est consigné qu'une fois par partie.
     *
     * @param incident l'incident
     */
    public void recordIncident(Incident incident) {
        if (incident.kind() == Incident.Kind.NATIVE_PANIC) {
            haltWatch.afterPanic();
        }
        incidents.record(incident).whenComplete((file, error) -> {
            if (error != null) {
                LOGGER.warn("RUSTFORGE-X : incident {} non consigné ({}). Le jeu n'est pas "
                        + "affecté.", incident.key(), error.toString());
            } else if (file != null) {
                LOGGER.warn("RUSTFORGE-X : incident {} consigné dans crash/{}. Le jeu n'est "
                        + "pas affecté ; joignez ce fichier à un rapport de défaut.",
                        incident.key(), file.getFileName());
            }
        });
    }

    /**
     * État de l'instrumentation (C-04).
     *
     * @return l'état, jamais {@code null} — voir {@link Instrumentation.State}
     */
    public Instrumentation instrumentation() {
        return instrumentation;
    }

    /**
     * Puits de sondes, ou {@code null} si le runtime natif n'est pas actif.
     *
     * @return le puits d'enregistrements de profilage (IF-03)
     */
    public ProbeSink probeSink() {
        return probeSink;
    }

    /** @return les avertissements de configuration, à journaliser au démarrage */
    public List<String> warnings() {
        return configuration.warnings();
    }

    /**
     * Compose le rapport de {@code /rfx status}.
     *
     * <p>Un seul appel natif est émis, borné et sans allocation notable : la commande
     * ne peut pas bloquer le thread serveur au-delà du budget de 5 ms (R-601).
     *
     * @return les lignes à afficher
     */
    public List<Component> status() {
        return StatusReport.compose(report, configuration, nativeStatus(), observeOnly,
                instrumentation == null ? null : instrumentation.view());
    }

    /**
     * Compteurs du profiler (C-05), ou {@code null} s'ils sont indisponibles.
     *
     * <p>Un appel natif, comme {@link #status()}. Destiné au harnais de benchmark
     * (C-36), qui doit pouvoir consigner ce que le profiler dit de son propre coût :
     * c'est la seule façon de confronter la mesure interne — la pause de la
     * PARTIE 12.4 — à la mesure externe que la campagne produit.
     *
     * @return les compteurs, ou {@code null}
     */
    public Map<String, Object> profilerCounters() {
        Map<String, Object> status = nativeStatus();
        if (status == null) {
            return null;
        }
        Object profiler = status.get("profiler");
        return profiler instanceof Map<?, ?> ? cast(profiler) : null;
    }

    /**
     * Charge externe relevée pour l'ordonnanceur, telle que le natif la publie (R-421).
     *
     * <p>Un appel natif : à n'appeler ni dans un tick ni dans une sonde.
     *
     * @return la table {@code scheduler} du statut natif, ou {@code null}
     */
    public Map<String, Object> schedulerCounters() {
        Map<String, Object> status = nativeStatus();
        if (status == null) {
            return null;
        }
        Object scheduler = status.get("scheduler");
        return scheduler instanceof Map<?, ?> ? cast(scheduler) : null;
    }

    /** Lit et décode le statut natif, ou renvoie {@code null} si indisponible. */
    /**
     * Résume la base des unités de travail dans le journal, avant l'écriture finale que
     * fait l'arrêt du natif (C-09, ADR-049).
     */
    private void logDbSummary() {
        Map<String, Object> status = nativeStatus();
        Object db = status == null ? null : status.get("db");
        if (!(db instanceof Map<?, ?> table) || !Boolean.TRUE.equals(table.get("open"))) {
            return;
        }
        long load = table.get("load") instanceof Long n ? n : 0L;
        String outcome = switch ((int) load) {
            case 1 -> "aucun fichier au lancement";
            case 2 -> "fichier d'un autre environnement, ignoré";
            case 3 -> "fichier illisible mis de côté en .bak";
            case 4 -> table.get("loaded_entries") + " unités relues au lancement";
            case 5 -> "lecture ou mise de côté refusée par le système";
            default -> "relecture inachevée";
        };
        String ending = Boolean.TRUE.equals(table.get("disabled"))
                ? "écriture désactivée pour cette session, le fichier reste tel quel ; "
                        + "le jeu tourne normalement"
                : "écriture finale à l'arrêt";
        LOGGER.info("Base des unités de travail : {} unités ({}), {} écritures, {} échec(s) ; "
                + "{}.", table.get("entries"), outcome, table.get("writes"),
                table.get("write_failures"), ending);
    }

    /**
     * Résume l'ordonnanceur des travaux internes dans le journal (C-17, ADR-061) : s'il
     * n'a pas démarré, la base a tourné sur un fil dédié.
     */
    private void logSchedulerSummary() {
        Map<String, Object> status = nativeStatus();
        Object scheduler = status == null ? null : status.get("scheduler");
        if (!(scheduler instanceof Map<?, ?> table)) {
            return;
        }
        if (!Boolean.TRUE.equals(table.get("running"))) {
            LOGGER.info("Ordonnanceur non démarré : la base des unités de travail a tourné "
                    + "sur un fil dédié. Le jeu tourne normalement.");
            return;
        }
        LOGGER.info("Ordonnanceur : {} worker(s), dont {} actif(s) ; {} tâche(s) exécutée(s), "
                + "{} refusée(s), {} panique(s){}.", table.get("workers"),
                table.get("workers_active"), table.get("executed"), table.get("rejected"),
                table.get("panics"),
                Boolean.TRUE.equals(table.get("serial")) ? ", en série (sur-souscription)" : "");
    }

    /** Résume le graphe d'appel dans le journal (C-07, ADR-051). */
    private void logCallGraphSummary() {
        Map<String, Object> status = nativeStatus();
        Object analysis = status == null ? null : status.get("analysis");
        if (!(analysis instanceof Map<?, ?> table) || !callGraphLink.hierarchyReady()) {
            return;
        }
        LOGGER.info("Graphe d'appel : {} graphe(s), {} appel(s) résolu(s), {} non résolu(s), "
                + "{} tronqué(s) ; {} classes lues, {} tenues pour inconnues.",
                table.get("graphs"), table.get("resolved_calls"), table.get("unresolved_calls"),
                table.get("truncated"), table.get("classes_provided"),
                table.get("classes_absent"));
        LOGGER.info("Profileur d'unités de travail : {} descripteur(s), dont {} UNKNOWN "
                + "(un fait manque ou est inconnu, ADR-054, ADR-060) et {} aux écritures "
                + "exactes (C-11, ADR-055) ; {} recalcul(s) ; {} dépendance(s) entre "
                + "unités, dont {} par sûreté (C-10, ADR-056).",
                table.get("descriptors"), table.get("descriptors_unknown"),
                table.get("dataflow_exact"), table.get("recomputes"),
                table.get("dep_edges"), table.get("dep_conservative_edges"));
    }

    private Map<String, Object> nativeStatus() {
        if (!active()) {
            return null;
        }
        // Un statut illisible ne doit jamais interrompre une commande de diagnostic :
        // c'est précisément dans ce cas qu'on en a besoin.
        return statusDecoder.decode(() -> bridge.status(report.handle()));
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> cast(Object value) {
        return (Map<String, Object>) value;
    }

    /**
     * Clôt une session de jeu sans arrêter le runtime : sur un client, le monde suivant a
     * un autre fil serveur, et ce qui est attaché au précédent est oublié. La base des
     * unités est écrite sans attendre sa période.
     */
    public synchronized void endSession() {
        if (tickCycle != null) {
            tickCycle.endSession();
        }
        if (eventObserver != null) {
            eventObserver.endSession();
        }
        if (dbLink != null) {
            dbLink.requestSync();
        }
    }

    /**
     * Arrête proprement le runtime natif.
     *
     * <p>Appelé à l'arrêt du serveur. Un échec est ignoré : le processus se termine de
     * toute façon, et une exception à cet instant masquerait la cause réelle d'un
     * éventuel arrêt anormal.
     */
    public synchronized void shutdown() {
        // Désarmer d'abord : le transformateur ne doit plus demander d'identifiant à
        // un runtime qu'on est en train de fermer.
        // Le puits en premier : une sonde qui écrirait dans un tampon appartenant à un
        // runtime en cours de fermeture toucherait de la mémoire native libérée. Le
        // bytecode injecté, lui, reste en place pour la durée de la partie.
        RfxProbes.uninstall();
        if (tickCycle != null) {
            tickCycle.stopSampling();
        }
        // Avant la fermeture du natif : le fil de relevé ne doit plus l'appeler.
        if (loadReporter != null) {
            loadReporter.stop();
        }
        // Même raison. Le dernier lot, lui, part avec l'arrêt du natif, qui attend son
        // écriture hors de son verrou.
        if (dbLink != null) {
            dbLink.stop();
            logDbSummary();
        }
        logSchedulerSummary();
        if (callGraphLink != null) {
            callGraphLink.stop();
            logCallGraphSummary();
        }
        if (eventObserver != null) {
            eventObserver.stop();
        }
        instrumentation.disarm();
        if (active()) {
            try {
                bridge.shutdown(report.handle());
            } catch (RuntimeException | LinkageError e) {
                // Rien à faire de plus : le processus s'arrête.
            }
        }
        instance = null;
    }
}
