# CHANGELOG

Toutes les évolutions notables de RUSTFORGE-X.
Format inspiré de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/).
Versionnement : cahier des charges, PARTIE 25.1.

## [Non publié]

### Jalon M4 — Exécution sûre (en cours)

Le socle d'exécution sûre est écrit côté Rust **sans rien activer** (ADR-073). Le jeu n'est
transformé en rien.

#### Modifié

- C-04 : les classes de Forge (`forge-universal`) sont désormais sondées ; elles ne l'étaient
  sur aucune installation de production.
- C-40 : `artifactVerify` contrôle la version du manifeste (et le tag) et la présence dans
  `NOTICE` de chaque bibliothèque embarquée ; `NOTICE` en omettait quatre
  (`crossbeam-deque`, `crossbeam-epoch`, `crossbeam-utils`, `windows_x86_64_msvc`).
- `[overrides] disable` coupe aussi l'observation : aucune sonde sur ce qu'il vise,
  métrique `rfx.instr.methods_disabled` (ADR-096).

#### Ajouté

- C-07 : une lecture de la hiérarchie interrompue garde un point de reprise
  (`rustforgex/cache/hierarchy.bin.part`) ; le lancement suivant ne relit pas les modules
  déjà parcourus, tant qu'aucun fichier chargé n'a changé. Aucune analyse avant la
  hiérarchie complète (ADR-111). Pas essayé en jeu.
- C-32 : `rfx.cache.hits`, `.misses`, `.corrupt` et `.bytes` pour le cache de la hiérarchie
  (`{cache=hierarchy}`) ; un fichier abîmé est signalé au journal puis effacé (R-542).
- C-07 : la hiérarchie des classes est gardée dans `rustforgex/cache/hierarchy.bin` et
  reprise tant que le SHA-256 de chaque fichier chargé est inchangé (ADR-100). Les fichiers
  d'une union de securejarhandler sont lus dans un champ privé ; au moindre module non
  reconnu, tout est relu comme avant.
- GameTests du dépôt (`src/gametest`), dans un monde plat effacé avant chaque passage
  (`run-gametest/`) : applicateurs de C-22, captures de C-19 et relevé de C-06.
- C-19 côté Java : captures en lecture seule d'une boîte de blocs et d'un ensemble
  d'entités, sans chargement de chunk (ADR-099) : appelées par personne.
- C-06 étape 2 : `/rfx report` écrit la chaîne des gestionnaires de chaque événement vu
  (ordre, priorité, mod), en lecture seule (ADR-098).
- C-22 côté Java : applicateurs de bloc, de tick programmé et de chunk à sauvegarder,
  atomiques par buffer (ADR-097) : appelés par personne.
- C-38 hors ligne : `rfx-cli inspect`, `explain` et `bench-report`, en lecture seule
  (ADR-094, [guide](docs/guides/rfx-cli.md)).
- C-33 : quarantaine créée par un retour arrière de correction, gardée dans
  `compatibility.db` (ADR-095) : appelée par personne.
- C-21 tampons de commandes, C-23 détection de conflits, C-22 commit, C-19 snapshots
  (ADR-079), C-24 validation et C-26 retour arrière (ADR-074), C-25 exécution fantôme
  (ADR-080), vérification dynamique du déterminisme (ADR-086) et des accès (ADR-090),
  cache de résultats (ADR-087) : appelés par personne.
- Deux noyaux de bruit écrits à la main, comparés bit à bit au jeu, jamais actifs
  (ADR-081, ADR-082).
- Micro-mesure JMH du coût des sondes (T-131, ADR-092) : le niveau chronométré dépasse son
  seuil sur le poste mesuré.
- Métriques du verrou du runtime, des dépassements d'accroche et du temps de la clôture de
  tick par étape.
- Dumps d'incident pour les panics du vidage et de l'enregistrement des sondes, et pour le
  passage du runtime en `HALTED` (ADR-091).

#### Modifié

- Analyse d'appels en monde ouvert au lieu d'un refus quand des classes peuvent naître à
  l'exécution (ADR-077).
- Profileur : chaleur reclassée par fenêtre (ADR-075, ADR-078), clôture de tick limitée aux
  unités actives (ADR-076), gouverneur corrigé (ADR-083 à ADR-085).

#### Corrigé

- C-27 : `runtime.panic_threshold` est appliqué. Au seuil, seul le sous-système qui panique
  est désactivé (mesure, analyse, base des unités, relevé de charge, rapports) ; le reste et
  le jeu continuent. `/rfx status` et le journal le disent. L'arrêt `HALTED` à 10 panics en
  60 s reste le filet (ADR-110, R-523).
- C-17 : le fil qui attend un graphe n'exécute plus que les tâches `CRITICAL` de ce graphe ;
  celles des autres groupes restent aux workers, à leur rang [FM-24, INV-08] (ADR-109).
- Instrumentation : un répertoire de bibliothèques partagé ne fait plus croire à la présence
  de types d'autres versions ; les méthodes trop grandes, le code client de Forge sur serveur
  et les cibles de coremods ne sont plus sondés ; une défaillance du profilage ne remonte plus
  par `enter()` (ADR-106).
- Runtime natif : un arrêt `HALTED` provoqué par les points d'entrée à tableau est consigné et
  arrête le côté Java ; tous les symboles JNI sont sous garde (ADR-107).
- Socle d'exécution (jamais appelé en jeu) : péremption par rang d'écriture et écritures
  Java [R-441, INV-09] ; oracle comparant les données des commandes [R-490] ; régions
  écrites non sous-déclarées [R-480] ; échec partiel fatal publié et banni [FM-30, FM-31] ;
  canary et mesures liés à des preuves et à l'empreinte [SM-03, R-401] ; cache de résultats
  révoqué au retour arrière [C-32] ; buffers fantômes non commitables [INV-03] ;
  bannissements levés seulement par un nouveau code [R-512]. ADR-103 à ADR-105.
- Analyseur : valeurs relues d'un conteneur, références de méthode liées, constantes
  dynamiques, méthodes synchronisées et initialiseurs statiques ne sont plus sous-estimés
  (C-07, C-11, ADR-108).
- Lecture des classes : les chaînes recopiées sont bornées, une classe hostile ne peut plus
  épuiser la mémoire (C-07, FM-15).
- C-15 : un genre hors du fil mesuré plus lent que Java ne reçoit plus le crédit du fil
  autoritatif soulagé, et ne peut donc plus s'activer (ADR-102).
- C-40 : `artifactVerify` refuse un JAR sans le natif de la plateforme (sauf `-PsansNatif`)
  ou sans ses entrées obligatoires ; un binaire périmé n'est plus repris ; la CI et
  `buildNative` utilisent `--locked`.
- C-27 : un runtime en `HALTED` arrête désormais sondes, échantillonnage, analyse et base
  côté Java, au lieu de continuer à mesurer.
- C-31 : les tampons de sonde remis à Java ne sont plus libérés à l'arrêt : un fil sondé
  pouvait encore y écrire.
- C-37, C-38 : `/rfx top`, `why` et `mods` ne mêlent plus de texte français aux rapports
  anglais ; `CONFIGURATION.md` dit ce que le mode et `runtime.panic_threshold` font vraiment.
- C-04 : les dix premiers échecs de transformation sont journalisés avec leur classe.
- C-05 : un prélèvement de pile en échec n'est plus compté comme un échantillon non
  couvert ; cinq de suite arrêtent l'échantillonneur, avec un avertissement.
- C-34 : un statut natif illisible, une sonde non enregistrée, un enregistrement de mesure
  perdu et un appel de tick refusé ne passent plus inaperçus : métriques publiées, premier
  échec journalisé.
- C-09 : une relecture refusée désactive l'écriture au lieu d'écraser le fichier ; le dernier
  lot est écrit même file pleine ; l'éviction garde les unités de la partie en cours.
- C-17 : l'arrêt revient avec la fenêtre critique ouverte ; en série, le reste attend
  l'appelant (ADR-101) ; la destruction d'une tâche est confinée.
- C-04 : les mixins livrés dans un JAR imbriqué (JarInJar) protègent désormais leurs cibles ;
  elles étaient sondées avant que Mixin les patche.
- C-06 : une exception dans les deux auditeurs du bus n'atteint plus la distribution de Forge ;
  comptée, elle désactive l'observation au cinquième échec (`rfx.hook.*{hook=eventObserver}`).
- C-01 : sur un client, quitter un monde arrêtait le runtime et rien ne le relançait : tous les
  mondes suivants de la même partie se jouaient sans RUSTFORGE-X, sans un mot. Le runtime reste
  désormais en place jusqu'à la fermeture du jeu.
- C-11 : une méthode dont la pile dépasse `max_stack` est tenue pour incohérente ; la mémoire de
  l'analyse reste bornée.
- Outil d'essai : une restauration ratée reste au journal, aucun essai sur une instance non
  restaurée ou déjà ouverte, verrou porté par un jeton de processus, `patch_mixin.py` cumule les
  retraits et ne remet pas un mod mis à jour.
- Attribution des classes aux mods : un inventaire encore vide n'est plus retenu pour toute
  la partie.

### Jalon M3 — Décision (clos le 2026-11-05, avec réserves, ADR-072)

- C-14 risque, C-33 compatibilité et `[overrides]`, C-15 décision (calculée, jamais
  appliquée), C-43 explication par codes de raison, chaîne de mesure d'un gain (ADR-066 à
  ADR-071).

### Jalon M2 — Analyse et ordonnancement (clos le 2026-10-30, avec réserves, ADR-065)

- C-07 graphe d'appels, C-08 descripteurs, C-09 et C-48 base persistante, C-10 à C-13
  analyses, C-16 graphe de tâches, C-17 et C-18 ordonnanceur, `/rfx why` et
  `/rfx workload` (ADR-043 à ADR-064).

### Jalon M1 — Observation (clos le 2026-10-16, avec réserves)

Clos par décision (ADR-042) sans avoir atteint toute sa Definition of Done : T-140 sous
`medium` sur modpack réel, T-131, T-154, T-370, la non-régression de gameplay et l'essai
client CurseForge sont reportés, avec le jalon avant lequel les reprendre.

Le mod observe : il ouvre une fenêtre de tick, reçoit des mesures, les agrège par
unité de travail et adapte la profondeur de son observation à ce qu'elle coûte.
**Aucune décision d'optimisation n'est prise** — ce n'est pas l'objet de ce jalon.

#### Ajouté

- **DM-01 `WorkId`** — identifiant stable d'une unité de travail, calculé une seule
  fois, côté natif, selon `WORKID_V1`.
- **DM-04 `WorkloadDynamics`** — moyennes mobiles, histogrammes logarithmiques de
  taille fixe, classe de chaleur et classe de variance.
- **SM-04 / IF-02** — fenêtre de tick, ses phases et ses compteurs d'anomalies.
- **C-31 Memory Manager (partiel)** — budget mémoire natif par pool et tampons de
  profilage alignés sur la ligne de cache.
- **IF-03** — tampons de profilage possédés par le natif, un par thread, vidés une
  fois par tick.
- **C-04 Bytecode Instrumentation (partiel)** — injection `enter`/`exit` sous
  `try/finally`, éligibilité conservatrice, niveau de sonde lu à l'exécution
  (ADR-016).
- **C-05 Profiler** — agrégation par `WorkId`, chaleur, adaptation
  `OFF → LIGHT → NORMAL → DEEP → THROTTLED`, auto-mesure du coût du profilage et
  réduction automatique de profondeur au dépassement (`E-1201`), éviction LRU des
  unités froides (R-321), attribution par échantillonnage en l'absence de sonde
  (R-322).
- **`/rfx status`** — niveau du profiler, unités suivies, coût mesuré du profilage et
  anomalies, affichés seulement lorsqu'ils existent.

### Jalon M0 — Bootstrap

Premier jalon : le mod se charge, charge sa bibliothèque native, mesure la machine et
sait rendre compte de son état. **Il ne transforme rien** — c'est exactement ce qui
est attendu de ce jalon.

#### Ajouté

- **C-27 Rust Runtime Core** — état global du runtime, instance unique par processus,
  handles opaques validés par génération, comptage des panics et arrêt d'urgence
  au-delà de 10 panics en 60 secondes.
- **C-45 Hardware Probe** — cœurs physiques et logiques, cache L3, nœuds NUMA,
  capacités SIMD et mémoire totale, mesurés par appels système directs sous Windows et
  par `/proc` et `/sys` sous Linux. Coût d'un aller-retour FFI et débit de transfert
  Java vers natif mesurés depuis Java.
- **C-03 Native Loader** — extraction du binaire dans un chemin versionné par son
  condensé SHA-256, vérifié avant tout chargement, avec repli sur le répertoire
  temporaire si la racine de jeu refuse l'écriture.
- **C-02 Bootstrap** — séquence `INIT → PROBE → LOAD_NATIVE → HANDSHAKE → CONFIGURE →
  READY | DEGRADED | DISABLED`, dont aucune exception ne remonte jusqu'à Forge.
- **C-37 Configuration** — `rustforgex.toml` commenté, créé au premier lancement,
  valeurs validées contre un schéma borné, clés inconnues conservées et signalées,
  surcharges par propriétés système.
- **C-01 Forge Integration** — démarrage et arrêt du runtime, enregistrement des
  commandes, refus d'activation hors de la plage de versions de Forge supportée,
  gardes qui désactivent une accroche après cinq échecs.
- **C-38 `/rfx status`** — état du runtime, mode, classe matérielle mesurée et
  maturité des composants.
- **C-40 Release System (partiel)** — construction du binaire natif intégrée à Gradle,
  empreintes SHA-256, manifeste des plateformes incluses, archives reproductibles,
  vérification d'artefact et intégration continue.
- **IF-01** — ABI C versionnée, chaque point d'entrée protégé contre les panics.

#### Conventions

- Le code — classes, méthodes, variables, modules Rust — est écrit en **anglais** ;
  la Javadoc, les commentaires et la documentation restent en **français**.
- Les textes affichés au joueur passent tous par `Component.translatable` et sont
  traduits dans `fr_fr.json` et `en_us.json`. Aucun texte joueur n'est codé en dur ;
  un test vérifie que les deux fichiers déclarent exactement les mêmes clés.
- `CLAUDE.md` consigne ces conventions et celles héritées du modpack Skyzer.

#### Documentation

- `ARCHITECTURE.md`, `CONFIGURATION.md`, `SECURITY.md`, `BUILDING.md`,
  `docs/AGENT.md`, et la copie versionnée du cahier des charges dans `docs/spec/`.
- ADR-013 (layout du dépôt), ADR-014 (numérotation des ADR), ADR-015 (points d'entrée
  ABI du jalon).

#### Notes

- Aucun hook de tick n'est installé : le jeu tourne exactement comme sans le mod.
- Aucun chiffre de performance n'est publié : le harnais de benchmark (C-36) arrive au
  jalon M1, et aucune valeur ne sera annoncée avant d'avoir été mesurée.
- Les sections de configuration `profiler`, `scheduler`, `decision` et suivantes
  n'existent pas encore : elles apparaîtront avec les composants qu'elles pilotent.
