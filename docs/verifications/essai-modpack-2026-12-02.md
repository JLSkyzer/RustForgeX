# Premier essai de RUSTFORGE-X dans un vrai modpack (2026-12-02)

- **Instance** : « Skyzer Adventure V2 », Minecraft 1.20.1, Forge 47.4.20, 347 mods, **client**
  (serveur intégré), Java 17.0.21.1, 16 cœurs logiques, 31 Gio.
- **Version testée** : RUSTFORGE-X au commit `d453ee1` (essais 3 et 4) ; le JAR du 5 novembre
  pour les deux premiers.
- **Outils** : `tools/essai-client/` (README du dossier). Les essais se jouent sans
  intervention, sur une copie du monde de test ; l'instance est restaurée à la fin.
- **Décision à éclairer** : ADR-073, question 1 — quelles unités chaudes sont pures, ce
  qu'elles coûtent, donc faut-il des noyaux natifs écrits à la main (A) ou avancer l'IR (B).

**Réponse courte : cet essai ne permet pas de choisir entre A et B**, parce qu'il montre que
la chaîne qui devrait fournir ces unités ne tourne pas dans ce modpack (constats 1 et 4).

## Ce qui a tourné

| essai | durée du jeu | ce qu'il a joué | résultat |
|---|---|---|---|
| 1 : court, sans chantier | 7 min | 14 commandes `/rfx`, 240 mobs dans la grotte du monde de test | code 0, 3 271 ticks, 0 panique |
| 2 : film | 6 min | chantier de 343 commandes, film de 69 s | 0 erreur de commande, 691 images |
| 3 : long, avec le correctif ADR-075 | 22 min | chantier, 15 min de chauffe, `/rfx profile 60`, 8 sauts de chunk | code 0, 21 848 ticks, 0 panique |
| 4 : démarrage à chaud | 7 min | même monde, base d'unités de l'essai 3 | code 0, 3 762 ticks |

Le **chantier** : une plateforme à 200 de hauteur, 10 réseaux Create (moteur créatif, 75 arbres),
10 anneaux de 42 trémies, 74 fours, 26 paires d'observateurs, un enclos de 340 mobs. Les
343 commandes ont toutes été acceptées. Sur l'essai 3, le dernier tick relevé par `/rfx top`
durait 12,6 à 17,6 ms selon l'instant (un tick ne doit pas dépasser 50 ms).

Un crash de l'instance a précédé : les mixins JEI de Chloride et de CustomNPCs ne
correspondaient plus au JEI mis à jour le 30 novembre. Le retrait du seul mixin concerné
(`tools/essai-client/patch_mixin.py`) a suffi ; le jeu démarre ensuite.

## Constats, chacun avec sa preuve

### 1. L'analyse d'appels refuse de tourner dans ce modpack

Journal de l'essai 3, 21:54:05, soit 5 min 19 s après le début de la lecture des classes :

> 42 classe(s) du jeu ou des mods peuvent définir des classes à l'exécution (dont
> `com/llamalad7/mixinextras/utils/ClassGenUtils`, `…/LocalRefClassGenerator`,
> `net/lenni0451/reflect/wrapper/ASMWrapper`, …) : la hiérarchie relevée ne serait pas
> complète, aucun graphe d'appel ne sera construit (ADR-059).

Conséquence mesurée : `rfx.callgraph.hierarchy_classes = 0`, `rfx.decision.evaluated = 0`,
`rfx.experiment.traced = 0`. Toute la chaîne C-07 → C-15 (graphe, flux de données, risque,
décision) **ne produit rien** dans ce modpack, et l'étalonnage A/A n'a aucun tick à relever.
MixinExtras est présent dans la plupart des modpacks Forge récents : **non vérifié** sur
d'autres packs, mais probable.

### 2. Le profileur reste au niveau `LIGHT` : presque rien n'est chronométré

`/rfx status` : `Profiler : LIGHT`, tout l'essai. Les unités ne sont chronométrées que pendant
une session `/rfx profile` (60 s ici). C'est le comportement voulu (ADR-024 : une ligne de base
de soixante-quatre minutes avant de sortir de `LIGHT`), mais il signifie que le coût réel
des unités est connu sur une minute seulement.

### 3. Le coût échantillonné surestime fortement le coût mesuré par sonde

| unité | échantillonnage | sonde | rapport |
|---|---|---|---|
| `tacz … LocalPlayerDataHolder#tickStateLock` | 833,3 µs par tick (essai 1) | 8,0 µs (essai 3, pendant `/rfx profile`) | environ 100 |
| `mtr … Simulator#tick` | 684,4 µs (essai 1) | 41,0 µs (essai 3, id., 20 appels par tick) | environ 17 |
| `xaerominimap … ObjectCategoryRuleResolver#followsRules` | 523,9 µs (essai 3, à 1 106 s) | 10,5 µs (essai 3, base d'unités en fin d'essai : 8 136 durées mesurées) | environ 50 |

Les deux premières lignes comparent deux essais de charge différente (sans et avec chantier) ;
seule la troisième est dans un même essai. L'ordre de grandeur est le même partout, mais
chaque ligne est **un** tirage. La cause n'est pas établie (l'échantillonnage lit la pile d'un fil à des instants
discrets ; un biais de point de sûreté est une hypothèse, non testée ici). Ce qui l'est :
**classer des unités sur le seul échantillonnage mène à de mauvaises conclusions** ; la sonde
corrige, mais seulement quand elle tourne (constat 2). Voir la correction de l'ADR-075.

Point ouvert : à 1 261 s, `followsRules` s'affiche « 191,9 µs, échantillon » avec l'étiquette
`COLD`. Une fois la sonde retombée à zéro appel par tick, le classement relit une fenêtre
d'échantillonnage ancienne que la sonde avait démentie, alors que l'étiquette, elle, est
restée froide. Le classement et l'étiquette peuvent donc encore diverger ; non corrigé, non
creusé.

### 4. Aucune unité de Minecraft, de Forge ou de Create n'est suivie

`workload.db` de l'essai 3, 2 259 unités : propriétaires `minecraft`, `forge`, `create`,
`createaddition`, `botania` : **aucune unité** ; aucun nom de classe sous `net/minecraft/` ou
`com/simibubi/create`. Aucune unité dont le nom contient `Kinetic`, `Hopper`, `Furnace`,
`ServerLevel`, `LivingEntity`, `Villager` ou `Brain`. Les propriétaires les plus appelés sont
des mods de **rendu et d'interface client** : Embeddium, XaeroPlus, MTR, Flerovium, Minecraft
Transport Simulator.

Le chantier fait pourtant travailler le serveur sur des centaines de blocs-entités et 340
mobs. **Le travail serveur du chantier est donc invisible à RUSTFORGE-X.** La cause n'est pas
établie. Pistes, à vérifier : les 11 695 classes chargées avant l'armement (dont 1 618 avant la
construction du mod, chiffres du journal de l'essai 1) ; la règle qui écarte les classes portant un mixin (3 420 écartées) ;
la sélection des méthodes sondées (2 427 sur 6 217 classes vues). L'ADR-026 notait déjà que
la part du tick expliquée par le classement restait de 0,3 à 0,4 % ; cet essai montre qu'un
banc plein de code serveur n'y change rien.

### 5. Le classement mêle des fils, et dépasse 100 % du tick

`brute_force_rendering_culling … asyncSearchRebuildSection` : 42 127 µs par tick, soit « 334,8 %
du tick », 5 appels par tick. C'est une méthode de **fil auxiliaire** : les durées de plusieurs
fils s'additionnent. Le classement ne dit pas sur quel fil le temps est passé.

### 6. Le hook de fin de tick dépasse son délai par à-coups

`rfx.tick.hook_budget_exceeded` : 29 sur 20 579 ticks jusqu'à la fin de la chauffe et du
profilage (pire : 1,27 ms), puis **77 de plus en 1 167 ticks** pendant les huit sauts de
génération de monde (pire final : 9,16 ms). Essai à chaud, sans sauts : 2 sur 3 601 ticks,
pire 0,79 ms. La corrélation avec la génération de monde est observée ; la cause (concurrence
avec la génération, ramasse-miettes, coût du hook lui-même) ne l'est pas.

### 7. La persistance d'une partie à l'autre fonctionne sur de vraies données

Essai 4 : « Base des unités de travail : 2259 unités (2259 unités relues au lancement) »,
`rfx.db.load_rejected_entries = 0`. Le gain de **temps d'analyse** du démarrage à chaud
(T-384) reste non mesurable : l'analyse ne tourne pas (constat 1).

### 8. Coût de RUSTFORGE-X

`/rfx status` : 0,02 % d'un cœur, 0,04 % du temps de tick. 0 panique, 0 enregistrement perdu
(561 600 lus) sur l'essai 3. Mesures sur **un** modpack, un poste, sans machine au repos
garantie : à ne pas lire comme une certification d'overhead.

## Ce qui n'a pas été vérifié

- Aucun autre modpack ; aucun serveur dédié (les mods clients de l'instance l'empêcheraient).
- Pas de comparaison avec/sans RUSTFORGE-X sur le MSPT : l'essai ne mesure pas le gain.
- JVM à 8 Go et sans préchargement du tas, contre 12 Go dans le lanceur de l'utilisateur.
- Un seul tirage par essai : aucune variance estimée.

## Conséquences pour M4 (décisions de Killian)

1. **Le choix A / B est prématuré.** Il suppose des unités serveur chaudes, observables et
   analysables ; ni l'une ni l'autre condition n'est remplie dans ce modpack.
2. **Lever d'abord le constat 1** : l'ADR-059 refuse toute analyse dès qu'une classe peut en
   générer d'autres. Une voie sans renoncer à UNKNOWN = CONSERVATIVE : analyser quand même, et
   traiter tout appel virtuel ou d'interface comme pouvant atteindre une cible inconnue
   (monde ouvert). C'est un changement de l'ADR-059, donc une décision, et il demande un
   ADR et une mesure.
3. **Établir ensuite la cause du constat 4** : compter, par préfixe de paquet, les classes
   vues et sondées, sur le même banc.
4. Garder le banc : l'essai long coûte 25 minutes de jeu et se rejoue sans intervention.

## Mise à jour du 2026-12-03 : la cause du constat 4 est établie

Deux essais de 8 minutes, démarrage à froid, même monde et même chantier.

| essai | classes suivies | dont `net/minecraft` | dont Create | méthodes sondées |
|---|---|---|---|---|
| `early_arm=true` (armement anticipé) | 1 618 | **0** | 7 | 4 719 |
| après correctif, armement par défaut | 3 593 | **205** | 230 | 7 889 |

Le chargement avant l'armement n'est donc **pas** la cause : même armé à la construction du
mod, aucune classe de Minecraft n'était suivie. La règle des mixins non plus (76 classes
écartées sur 47 015). La cause : `TargetScanner` ne lisait les bibliothèques du jeu que sous
`<gameDir>/libraries`, qui n'existe pas dans une instance CurseForge ; le jeu et ses
bibliothèques vivent dans un répertoire partagé que la JVM reçoit par `-DlibraryDirectory`.
Corrigé par `ac8efd6` (`TargetScanner.librariesRoots`, test `SharedLibrariesTest`, un mutant
tué). Un serveur installé par Forge, où `libraries` est sous le répertoire de jeu, n'était
pas touché.

Conséquence sur le constat 4 : les unités de Minecraft (`BlockCollisions#computeNext`,
`ServerConnectionListener`, `CubicSampler`, `ServerFunctionManager$ExecutionContext`) et de
Create (`RaycastHelper#rayTraceUntil`) apparaissent au classement. Le banc ne fait toujours
pas ressortir de code serveur chaud : les premières places restent à des mods de rendu et
d'interface client, ce qui reste à expliquer (le chantier est à l'arrêt côté Create : ses
moteurs créatifs ne tournent peut-être pas, non vérifié).

### Mise à jour du 2026-12-03 (suite) : analyse en monde ouvert et armement anticipé

Un essai de 8 minutes, démarrage à froid, `early_arm=true`, avec l'analyse en monde ouvert
(ADR-077) : voir l'ADR-077 pour l'analyse (15 graphes, 15 descripteurs tous UNKNOWN, 46 % des
appels non résolus).

Armement anticipé, même banc, avec le correctif du scanner :

| | armement par défaut | armement anticipé |
|---|---|---|
| classes vues / méthodes sondées | 14 642 / 7 892 | 56 455 / 27 031 |
| classes avec une unité suivie | 3 593 | 10 258 |
| dont Create | 230 | 484 |
| classes `net/minecraft` avec une unité | 205 | 73 |
| profileur | LIGHT, 0,07 % d'un cœur | THROTTLED, 20 105 unités suivies (plafond 20 000), 5 601 évictions |
| dépassements du hook de fin / pire hook | 1 sur 5 196 ticks / 0,60 ms | 10 sur 4 949 ticks / 6,39 ms (hook `begin`) |

Des classes serveur de Create apparaissent avec l'armement anticipé
(`GeneratingKineticBlockEntity`, `BlockBreakingKineticBlockEntity`) : une partie de ce qui
manquait se chargeait donc bien avant l'armement par défaut. Le profileur sature en revanche
son plafond d'unités et passe à `THROTTLED`. Le nombre de classes `net/minecraft` avec une
unité baisse (205 à 73) sans que je sache l'expliquer : un tirage par colonne, charge de jeu
et saturation du plafond différentes.

### Nouveau constat : le hook de fin de tick dépasse son délai bien plus souvent

| essai | ticks | dépassements du hook de fin | pire hook | méthodes sondées |
|---|---|---|---|---|
| essai long du 2 décembre | 20 579 | 29 | 1,27 ms | 2 429 |
| `early_arm=true` | 5 020 | 271 | 1,68 ms | 4 719 |
| après correctif | 5 208 | 942 (18 %) | 7,77 ms | 7 889 |

Les durées de jeu diffèrent (7 à 22 minutes, avec des phases de chargement de monde
différentes) : la comparaison est indicative. Les dépassements croissent avec le nombre de
méthodes sondées. Le budget est de 500 µs (`tick.max_hook_ns`).

Établi par lecture et par une mesure ponctuelle en banc chaud : la mesure du hook
commence **avant** l'acquisition du verrou du runtime (`timed_tick_op`, `rfx-ffi`), donc elle
compte l'attente d'un autre fil ; et `Profiler::end_tick` parcourt toutes les unités à
chaque tick (environ 10 ns par unité muette, 120 µs pour 8 000 unités actives pour moitié).
Non établi : ce qui domine en jeu, entre l'attente du verrou et le parcours à cache froid.
`rfx.profiler.overhead_pct` reste à 0,06 %, ce qui montre que cette mesure ne voit pas le
coût en cause.

**Cause établie par une expérience** (2026-12-03) : en ne comptant que le travail du hook,
sans l'attente du verrou, 882 dépassements sur 5 152 ticks et un pire cas de 1,77 ms. Le
travail de `Profiler::end_tick` dépassait donc 500 µs dans 17 % des ticks ; l'attente du
verrou ne faisait que la queue extrême. `end_tick` parcourait toutes les unités suivies,
deux fois par tick. **Corrigé par l'ADR-076** (`222b257`) : 1 dépassement sur 5 196 ticks,
pire cas 0,60 ms, même couverture (7 892 méthodes sondées).

## Essai du 2026-12-03 02:00 : jar courant (ADR-076, ADR-078), chantier Create

Observation locale : `lancer_essai.py essai --jar-courant --chauffe 240 --profil 120`, jeu
fermé avec le code 0, 8 670 ticks, 0 panique, aucun crash, 343 commandes de chantier
envoyées et aucune refusée (`termine.json`, `journal.log`).

- **ADR-078 vérifié en jeu** : dans `/rfx top 20` (458 s), les étiquettes suivent le
  classement sans inversion : CRITICAL du rang 1 à 5 (31,9 % à 9,9 %), HOT de 6 à 14, WARM
  à partir de 1,5 %. Avant ADR-078, une unité refroidie gardait son étiquette.
- **Accroches** : 16 dépassements du budget (begin 1, phase 3, end 12) sur 8 670 ticks, pire
  accroche 5,02 ms. Contre 1 dépassement relevé à l'ADR-076 : la fréquence n'est plus celle
  de l'ADR-076, la cause n'est pas encore établie (la mesure chronométrée de 120 s et un
  monde chargé par le chantier sont deux différences avec l'essai précédent).
- **Sondes perdues** : 92 903 enregistrements perdus sur 3 608 255 lus (2,6 %), contre 0 sur
  110 662 au premier relevé (201 s). Les pertes apparaissent avec `/rfx profile` (sondes
  chronométrées) ; à comparer avec la capacité du tampon de sondes avant d'en tirer une règle.
- **Le chantier Create n'est pas vérifié** : aucune unité serveur de Create n'apparaît dans les
  deux `/rfx top 20` (458 s, 604 s) ; la seule unité Create est `TrainRelocator#clientTick`
  (rang 16). Le haut du classement est du rendu et de l'interface (Xaero, Jade, Sodium). Rien
  ne prouve que les moteurs tournent : le pilote a terminé l'envoi des commandes en moins de
  deux secondes après la téléportation, sans relire un seul bloc. Pour conclure il faut une
  preuve en jeu (relire un bloc cinétique, ou compter les ticks de classes Create serveur),
  pas l'absence d'erreur de commande.
- Conséquence : cet essai n'apporte rien de nouveau au choix A / B.

### Le chantier Create tourne (essai de 02:13, relecture du pilote `13dba68`)

Observation locale : le pilote relit le monde 68 s après l'ancre (`journal.log`). Les moteurs
créatifs et les arbres de transmission des rangées z -36 et z -33 tournent à la vitesse 16,0
aux trois points relus (moteur, milieu, bout de l'arbre à 37 blocs) : 6 blocs cinétiques en
rotation sur 6 lus. Les autres points relus (z -6, 21, 24) étaient de l'air : ce sont des
décalages mal choisis du pilote, pas des rangées absentes (les rangées Create vont de -36 à
-9 par pas de 3) ; seules les rangées z -36 et z -33 sont donc vérifiées. L'état
« non prouvé » de la section précédente est levé pour ces deux rangées.

### Dépassements d'accroche et sondes perdues : ce que les deux essais permettent de dire

Observation locale (essais de 01:56 et 02:13, relevés `/rfx status` avant et après `/rfx profile`) :

| Essai | Dépassements avant le profilage | À la fin | Profilage | Sondes perdues (compteur Rust) |
|---|---|---|---|---|
| 01:56 (8 670 ticks) | 2 (pire 2,19 ms, accroche `end`) | 16 (pire 5,02 ms) | 120 s | 92 903 sur 3,6 M lues |
| 02:13 (3 355 ticks) | 3 | 7 (pire 2,14 ms, tous `end`) | 30 s | 3 703 sur 1,04 M lues (0,36 %) |
| 02:41 (7 306 ticks, essai « essai » avec génération de monde) | 2 | 26 (begin 4, end 22, pire 18,8 ms, accroche `end`) | 60 s + sauts | 12 216 sur ~1,6 M lues (~0,8 %) |

Le pire cas de l'essai de 02:41 (18,8 ms) est neuf fois celui de 01:56 : il a eu lieu avec
la génération de monde (sauts) en plus du profilage ; la cause n'est pas établie.

Les dépassements doublent ou plus **après** la fenêtre `/rfx profile`, et les pertes de sondes
y sont proportionnelles à sa durée. **Hypothèse, non prouvée** : les sondes chronométrées
produisent beaucoup plus d'enregistrements par tick, que l'accroche de fin consolide. Un
dépassement reste rare (de 0,05 % à 0,2 % des ticks) et le profilage « s'arrête de lui-même si
son coût dépasse le budget » (message de `/rfx profile`). Les pertes sont comptées, jamais
cachées (R-709). Pour trancher : relever les compteurs avant et après une même fenêtre de
profilage, avec et sans, et mesurer le temps de `consolidate` par tick pendant la fenêtre.

### Décisions de Killian du 2026-12-03 (ADR-081)

- `instrumentation.early_arm` **reste désactivé**.
- Voie **A** (noyaux écrits à la main) pour la suite de M4.
- Hypothèse sur l'écart « 205 classes `net/minecraft` par défaut contre 73 en armement
  anticipé » (non vérifiée) : le plafond de 20 000 unités, atteint en armement anticipé
  (5 601 évictions), évince les unités les plus froides, dont une part des classes du jeu ;
  la moindre couverture vanilla serait donc un effet de l'éviction et non du moment de
  l'armement. À vérifier en relevant, par préfixe, les unités évincées.

### Souris libre pendant l'essai (2026-12-03 03:21)

Observation locale : essai `demarrage` (346 s) avec le pilote corrigé ; 117 relevés du rectangle de
confinement du curseur (`Cursor.Clip`, un toutes les 3 s), **aucun confiné** (écran virtuel entier
à chaque relevé). Le jeu ne capture donc plus la souris pendant les essais automatisés.

### Essai worldgen sans `zfastnoise` (2026-12-03 03:42, ADR-082 étape 1)

Observation locale, même scénario `essai` (chauffe 90 s, profil 60 s, 24 sauts), mod `zfastnoise`
mis de côté (`--retirer`), 7 626 ticks contre 7 306 pour l'essai de 02:41.

| | avec `zfastnoise` (02:41) | sans (03:27) |
|---|---|---|
| dépassements d'accroche (begin / phase / end) | 26 (4 / 0 / 22) | 12 (2 / 1 / 9) |
| pire accroche | 18,8 ms | 2,9 ms |
| enregistrements de sonde lus / perdus | 2 403 811 / 12 216 | 839 023 / 3 703 |
| méthodes de génération (`PerlinNoise#m_75417_`, `DensityFunctions$Ap2`, `NoiseBasedAquifer`) dans les classements | présentes | **aucune** |

Réserves : un seul essai de chaque côté, sur une machine partagée avec d'autres sessions ;
sans `zfastnoise` le profilage chronométré a été **coupé court** (116 ticks accordés sur 1 200
demandés, deux fois), alors qu'il ne l'a pas été avec : les classements ne sont donc pas
comparables un à un. Ce qui est constaté : l'absence de méthodes de génération dans les
classements sans le mod, et un pire cas d'accroche divisé par six. Ce qui ne l'est pas : que
`zfastnoise` soit la cause de ces écarts (hypothèse). À répéter avant d'en tirer une règle.

### Essai après l'ADR-083 (2026-12-03 18:05)

Observation locale, scénario `essai`, mêmes paramètres, 7 227 ticks :

- `/rfx profile 60` a duré ses soixante secondes **sans être coupé** ; `/rfx status` donne
  ensuite `Profiler : LIGHT`, 2 081 657 enregistrements lus, 3 703 perdus. Le cas corrigé par
  l'ADR-083 (session coupée) **n'a donc pas été exercé en jeu**.
- Après les sauts, le compteur n'a plus que 94 000 enregistrements de plus et
  `rfx.profiler.level_changes` passe de 1 à 2 : un second changement de niveau a eu lieu,
  pendant la génération de monde (pire accroche 33,3 ms). Le niveau d'arrivée n'était publié
  nulle part dans le rapport : `rfx.profiler.level` ajouté, et un `/rfx status` final au
  scénario.
- Le client s'est **bloqué à la fermeture** et a été tué par le lanceur (dix essais
  précédents : sortie normale). Notre arrêt s'était terminé seize secondes avant la dernière
  ligne du fil de rendu (`ChunkBuilder: Stopping worker threads`). Cause inconnue, aucune pile
  relevée ; le lanceur relève désormais les piles (`jstack`) avant de tuer.
- Les 3 703 enregistrements perdus reviennent à l'identique dans quatre essais : le journal
  dira désormais quel fil les écarte.

### Essai de 18:23 : les pertes de sondes sont localisées

Observation locale, scénario `essai`, 7 749 ticks, sortie normale du jeu.

- Pertes écartées côté Java depuis l'attachement, par fil : `Server thread` 3 704,
  `dimthread_server_mercury_orbit` 2 064, `Render thread` 1 179. La somme, 6 947, égale
  `rfx.probes.records_lost` : **toutes les pertes viennent d'un tampon plein côté Java** après
  épuisement des vidages autorisés par tick (R-700), aucune du natif.
- Elles ont toutes lieu entre 181 s (0 perdu) et 397 s, et le compteur ne bouge plus ensuite.
- Les 3 704 du fil serveur reviennent à un près dans cinq essais : **hypothèse** d'une rafale
  unique et déterministe (construction du chantier, peuplement de l'enclos ou ouverture de la
  fenêtre de profilage). Le scénario relève désormais `/rfx status` entre ces étapes.
- `rfx.profiler.level` = 1 (`LIGHT`) aux deux rapports, un seul changement de niveau ; la
  fenêtre de profilage de 60 s n'a pas été coupée.

**Correction de la lecture des essais de 03:27 et 04:35.** À l'essai de 18:23 (avec
`zfastnoise`, profileur resté à `LIGHT`), la génération de monde réapparaît dans `/rfx top 20` :
`NoiseBasedAquifer`, `FastBiomeGen#populateBiomes` et `FastWorldgen#populateNoise`
(`zfastnoise`), `PerlinNoise`, `DensityFunctions$Ap2`, `NoiseChunk$NoiseInterpolator`. Aux deux
essais de nuit, le compteur de sondes s'était figé, pour deux raisons distinctes d'après leurs
rapports et leur `chat.log` : à 03:27 la session de profilage coupée avait fait descendre le
profileur à `OFF` (ADR-083) ; à 04:35 il était à `THROTTLED`, niveau qui n'échantillonnait pas
alors (ADR-084). Dans les deux cas l'échantillonnage s'est arrêté (`rfx.sampling.samples_taken`
identique aux deux rapports de chaque essai : 2 522 puis 1 341). **L'hypothèse « `zfastnoise`
explique les écarts » n'a plus de support** ; le tableau « avec / sans » compare des profileurs
qui n'observaient pas la même chose.

### Essai de 18:48 : la rafale est datée, et l'ADR-084 observé

Observation locale, scénario `essai` avec relevés intermédiaires, 7 712 ticks, sortie normale.

| Relevé | Instant | Profileur | Enregistrements lus / perdus |
|---|---|---|---|
| en jeu | 210 s | `LIGHT` | 129 125 / 0 |
| après montage du chantier et peuplement de l'enclos (340 animaux et villageois) | 228 s | `THROTTLED` | 168 805 / 3 704 |
| après la chauffe | 323 s | `THROTTLED` | 168 850 / 3 704 |
| après `/rfx profile 60` (non coupé) | 436 s | `THROTTLED` | 1 008 427 / 3 704 |
| après les 24 sauts | 592 s | `THROTTLED` | 1 008 436 / 3 704 |

- **Les 3 704 pertes sont une rafale unique** du fil serveur pendant le montage ; l'hypothèse
  d'une cause liée au profilage est écartée.
- La même rafale fait passer le profileur de `LIGHT` à `THROTTLED`, **sans retour** de toute la
  partie : la remontée attend une ligne de base (ADR-020, ADR-024), que cet essai de dix minutes
  n'atteint pas. Hors fenêtre `/rfx profile`, les sondes restent éteintes.
- ADR-084 : à `THROTTLED`, `rfx.sampling.samples_taken` passe de 2 488 à 2 566 entre les deux
  rapports et 9 piles sont attribuées (les 9 enregistrements de plus). La cadence est basse
  (réglée sur son coût, ADR-037) : environ une pile toutes les deux secondes sur cette période.

### Essai de 19:05 : le gouverneur à dépassement soutenu (ADR-085)

Observation locale, même scénario, 7 784 ticks, sortie normale.

- La rafale du montage a toujours lieu (3 704 enregistrements écartés entre 192 s et 209 s),
  et le profileur **reste à `LIGHT`** jusqu'à la fin : `rfx.profiler.level` = 1 aux deux
  rapports, un seul changement de niveau (le démarrage). `/rfx profile 60` a duré en entier.
- Enregistrements de sonde lus : 2 487 875 au dernier rapport (1 008 436 à l'essai de 18:48) ;
  échantillons : 5 387 (2 566).
- **Contrepartie observée** : les sondes restant armées, les dépassements d'accroche montent à
  29 sur 7 784 ticks (dont 23 `end`, surtout pendant les sauts), pire cas relevé par
  `/rfx status` 13,95 ms (`begin`). C'est l'ordre des essais où le profileur restait à `LIGHT`
  (02:41 : 26, pire 18,8 ms), contre 12 ou moins quand les sondes s'étaient éteintes. Le
  dépassement d'accroche pendant la génération de monde reste ouvert.

### Essai de 19:21 : l'attente du verrou comptée à part

Observation locale, même scénario, 7 617 ticks, sortie normale, profileur à `LIGHT` jusqu'au bout.

| | 19:05 | 19:21 |
|---|---|---|
| dépassements d'accroche (begin / phase / end) | 29 (4 / 2 / 23) | 5 (0 / 0 / 5) |
| dont dus à la seule attente du verrou | (non compté) | **0** |
| pire accroche | 13,95 ms (`begin`) | 1,05 ms (`end`) |

- Dans cet essai, les cinq dépassements viennent du **travail** de l'accroche de fin, pas de
  l'attente du verrou.
- L'écart d'un facteur six entre deux essais identiques à vingt minutes d'intervalle montre
  qu'**un essai ne suffit pas** à comparer deux versions sur les accroches (machine partagée
  avec les lancements d'autres sessions). Les pires cas en `begin` de 19:05 restent
  inexpliqués : à reprendre sur plusieurs essais avec le compteur.

### Essai de 19:40 : machine plus chargée, hiérarchie jamais finie

Observation locale, scénario `essai`, mêmes paramètres, JAR portant
`rfx.compat.conflicting_transformers`, 6 983 ticks, sortie normale, aucune panique.

| | 18:23 | 19:04 | 19:20 | 19:40 |
|---|---|---|---|---|
| entrée en jeu | 158 s | 169 s | 166 s | 247 s |
| lecture de la hiérarchie (168 190 classes) | 248 s | 482 s | 396 s | non finie (81 920 classes quand le jeu s'arrête) |
| dépassements d'accroche (total) | 10 | 29 | 5 | 75 (4 / 1 / 70 ; 3 par la seule attente) |
| pire accroche | | | | 18,9 ms |

- L'entrée en jeu plus lente de moitié indique une machine plus chargée à ce lancement ; la
  charge extérieure n'a pas été relevée (**hypothèse**). Les dépassements d'accroche ne se
  comparent donc pas d'un essai à l'autre, et 72 des 75 ne s'expliquent pas par l'attente du
  verrou.
- `rfx.compat.conflicting_transformers` = 0 avec `rfx.decision.evaluated` = 0 : aucune unité
  décrite faute de hiérarchie, **la métrique n'est pas vérifiée en jeu**.
- La lecture de la hiérarchie dépend fortement de la machine : 248 à 482 s sur les essais
  précédents. Un essai court peut finir sans aucun graphe (19:04 : premier graphe après le
  dernier rapport).
- Pertes de sondes : `Server thread` 3 705, `dimthread_server_overworld` 2 502.

### Essai de 20:59 : chauffe de 8 minutes, hiérarchie finie

Observation locale, scénario `essai --chauffe 480 --profil 60 --sauts 24`, lancé à 21:07,
15 655 ticks, sortie normale, aucune erreur RUSTFORGE-X au journal.

- **Dépassements d'accroche : 10** (begin 6, phase 2, end 2), dont **8 dus à la seule attente
  du verrou** ; pire accroche 6,4 ms. À 19:40, machine plus chargée : 75.
- **Travail de la clôture** : 289 unités relues par tick en moyenne (4 524 846 / 15 655) ; 383
  en moyenne sur les deux clôtures en dépassement (766 / 2), aucune revue complète. Deux cas
  ne disent rien d'une corrélation.
- **Hiérarchie** : 168 190 classes en 256 s, dont 12 818 ms de travail à l'horloge et
  10 906 ms de processeur sur le fil. La durée totale est celle que donne le budget de 5 %
  (vingt fois le travail) ; à ce lancement l'horloge ne s'écartait du processeur que de 18 %.
  Ce que vaut cet écart sur une machine chargée reste à voir.
- **C-33 vu en jeu** : `rfx.compat.conflicting_transformers` = 3, pour 52 unités décrites
  (`ALLOW` 46, `FORCE_SERIAL` 6).
- **Étalonnage A/A** : 437 ticks relevés seulement, aucune comparaison conclue
  (`rfx.experiment.aa_runs` = 0) ; une fenêtre de profilage de 60 s ne suffit pas.
- Pertes de sondes : 3 704, `Server thread` seul.

### Essai de 21:26 : fenêtre de profilage de 10 minutes, premier étalonnage A/A en jeu

Observation locale, scénario `essai --chauffe 120 --profil 600 --sauts 6`, lancé à 21:29,
17 102 ticks, sortie normale, aucune erreur RUSTFORGE-X au journal.

- `/rfx profile 600` **a duré ses dix minutes sans être coupé** ; profileur à `LIGHT` à la fin.
- **Étalonnage A/A : 28 comparaisons conclues, 1 faux gain** (3,6 %), pour un seuil attendu de
  l'ordre de 5 %. 28 comparaisons sur 4 unités, un seul essai, pilote automatique : c'est
  compatible avec le seuil, sans le démontrer.
- Relevés : 30 818 ticks intégrés, **3 561 perdus** (`rfx.experiment.trace_dropped`, environ
  10 %) parce qu'un relevé de 512 ticks était plein avant d'être vidé. Le vidage suit le pas
  d'analyse. Cause lue dans le code : au repos ce fil ne repasse que toutes les 30 s, alors
  qu'un relevé se remplit en 25,6 s. Capacité portée à 1 024 ticks après cet essai ; à
  revérifier en jeu. Une perte retire des paires, elle n'en fabrique pas.
- Dépassements d'accroche : 16 (begin 5, phase 5, end 6), dont 10 par la seule attente ; pire
  6,4 ms. Clôtures en dépassement : 298 unités relues en moyenne (1 786 / 6) contre 287 en
  général (4 909 955 / 17 102) : **les dépassements de fin n'arrivent pas sur des ticks plus
  chargés en unités** ; 2 des 6 coïncident avec une revue de toutes les unités.
- Pertes de sondes : 71 576 sur 11,9 millions (0,6 %) : `Render thread` 62 949,
  `dimthread_server_anu_lair` 4 923, `Server thread` 3 704.
- Hiérarchie : 237 s, 11 834 ms de travail à l'horloge, 9 968 ms de processeur.
- `rfx.decision.changes` = 0, `rfx.compat.conflicting_transformers` = 2, 69 unités décrites.

### Essai de 21:51 : correctif du relevé vu en jeu, premier essai à chaud rejeté

Observation locale, mêmes paramètres qu'à 21:26, JAR corrigé, base de l'essai de 21:26 installée
(`--base-chaude`), 17 204 ticks, sortie normale, aucune erreur RUSTFORGE-X au journal.

- **`rfx.experiment.trace_dropped` = 0** (3 561 à 21:26) pour 34 694 ticks relevés : le correctif
  tient en jeu.
- **A/A : 32 comparaisons, 1 faux gain** (3,1 %). Avec l'essai de 21:26 : 2 sur 60.
- Dépassements d'accroche : 6, dont 4 par la seule attente.
- Pertes de sondes : 57 203 sur 15,4 millions (`Render thread` 53 501, `Server thread` 3 702).
- **Démarrage à chaud : base rejetée** (« fichier d'un autre environnement, ignoré »),
  `rfx.analysis.restored` = 0. L'empreinte d'environnement porte le hachage de chaque jar de mod,
  celui de RUSTFORGE-X compris, reconstruit entre les deux essais : rejet attendu (R-360). Ne dit
  rien de T-384, à refaire avec un JAR identique.

### Essai de 22:10 : démarrage à chaud mesuré (T-384)

Observation locale, mêmes paramètres et **même JAR** qu'à 21:51, base produite par cet essai
(`--base-chaude`), 17 206 ticks, sortie normale, aucune erreur RUSTFORGE-X au journal.

| | 21:51 (base rejetée : à froid) | 22:10 (à chaud) |
|---|---|---|
| unités relues au lancement | 0 | 7 579 |
| descripteurs repris (`rfx.analysis.restored`) / rejetés | 0 / 0 | 69 / 0 |
| descripteurs à la fin | 68 | 87 |
| analyses menées (`rfx.analysis.completed`) | 68 | 18 |
| temps d'analyse (`rfx.analysis.cpu_ms`) | 295 ms | 69 ms |
| flot de données (`rfx.dataflow.analysis_ns`) | 123 ms | 25 ms |
| classes lues pour les graphes | 781 | 337 |
| hiérarchie | 226 s | 183 s |

- **T-384 vu en jeu** : les descripteurs relus ne sont pas réanalysés, et le temps d'analyse
  tombe de 295 à 69 ms pour davantage de descripteurs. Une seule paire d'essais, d'unités
  chaudes non identiques : l'ordre de grandeur est observé, pas un gain établi.
- La hiérarchie n'est pas en cache : elle est relue à chaque lancement. L'écart de 226 à 183 s
  suit son travail (11 341 puis 9 176 ms), non expliqué.
- Dépassements d'accroche : 7, dont 6 par la seule attente. `rfx.experiment.trace_dropped` = 0.
- Étalonnage A/A : 32 comparaisons, 1 faux gain, comme à 21:51.
- Pertes de sondes : 203 348, dont `Render thread` 41 950 et 157 696 sur `Thread-46`. Ce fil
  porte aussi, au journal, les messages d'entrée et de sortie de monde de la carte Xaero ; il
  existe dans les essais précédents du soir, mais n'y figurait pas parmi les pertes. La cause
  de l'écart n'est pas établie.

### Essai de 22:50 : qui tenait le verrou

Observation locale, mêmes paramètres, JAR portant `rfx.tick.wait_overrun{holder=…}` (base
rejetée : à froid), 17 010 ticks, sortie normale, aucune erreur RUSTFORGE-X au journal. Un
build avec tests d'un autre projet tournait au lancement.

- Dépassements d'accroche : 8 (2 début, 1 phase, 5 fin), dont 3 par la seule attente.
- **Les 3 attentes : verrou tenu par le relais avec l'analyse** (`holder=analysis`) ; aucune
  à verrou libre. Un seul essai.
- Hiérarchie : 16 821 ms de travail à l'horloge, 11 718 ms de processeur.
- Pertes de sondes : 99 063 (`Render thread` 93 628, `Server thread` 3 703,
  `dimthread_server_overworld` 1 732). A/A : 31 comparaisons, 1 faux gain.

Suite : sous ce verrou, le fil d'analyse choisissait les racines en triant **toutes** les
unités. Mesure synthétique sur 7 600 unités (`--release`, 400 appels, machine chargée par un
autre projet, test temporaire non conservé) : p50 775 µs et p99 1 768 µs, au-dessus du budget
d'accroche de 500 µs. Avec une sélection partielle : p50 114 µs, p99 213 µs. L'effet en jeu
reste à observer ; le relais avec l'analyse tient aussi le verrou pour publier les décisions
et l'étalonnage, non mesurés.

### Essai de 23:19 : après la sélection partielle

Observation locale, mêmes paramètres, base rejetée (à froid), 17 133 ticks, sortie normale,
aucune erreur RUSTFORGE-X au journal.

- Dépassements d'accroche : 7, dont 6 par l'attente. Détenteur à l'arrivée : analyse 3,
  sondes 1, base 1, **libre 1**, publication 0.
- Pire accroche : 1,95 ms (3,7 à 9,1 ms aux quatre essais précédents du soir qui la
  relevaient ; un seul essai, rien à en conclure).
- A/A : 35 comparaisons, 1 faux gain. Pertes de sondes : 59 337.

Le relais avec l'analyse reste le détenteur le plus fréquent. Le fil d'analyse tourne en
priorité minimale (`Thread.MIN_PRIORITY`) : préempté pendant qu'il tient le verrou, il
ferait attendre le tick. **Hypothèse non établie** ; relevé ajouté pour la juger,
`rfx.lock.long_holds{holder=…}` et `rfx.lock.worst_hold_ns{holder=…}`.

### Essai de 23:45 : durées de prise du verrou

Observation locale, mêmes paramètres, base rejetée (à froid), 17 167 ticks, sortie normale,
aucune erreur RUSTFORGE-X au journal.

- Dépassements d'accroche : 6 (5 en fin de tick), dont 1 par l'attente (détenteur :
  analyse). Pire accroche : 1,28 ms. A/A : 31 comparaisons, 0 faux gain.

| famille | prises > 500 µs | pire prise |
|---|---|---|
| analyse (relais et choix des racines) | 42 | 2,92 ms |
| publication | 12 | 1,19 ms |
| statut, `/rfx` | 8 | 6,80 ms |
| tick | 5 | 1,28 ms |
| base | 4 | 5,99 ms |
| enregistrement | 3 | 1,97 ms |
| sondes | 0 | 0,35 ms |

Une durée de prise ne dit pas si le détenteur calculait ou était préempté. Le choix des
racines est désormais compté à part (`holder=roots`) : les autres appels du relais sont
courts par construction, une prise longue chez eux désignerait la préemption.

### Essai de 00:05 (2026-12-04) : le choix des racines, compté à part

Observation locale, mêmes paramètres, base rejetée (à froid), 17 163 ticks, sortie normale,
aucune erreur RUSTFORGE-X au journal.

- Dépassements d'accroche : 4, dont 1 par l'attente (détenteur : choix des racines). Pire
  accroche : 1,27 ms.
- **Prises > 500 µs : 42 par le choix des racines (pire 2,39 ms), 0 par le reste du relais
  avec l'analyse (pire 6,6 µs).** Les 42 prises longues de 23:45 venaient donc du parcours
  des unités, non d'une préemption qui aurait touché aussi les appels courts. Autres :
  publication 11 (1,16 ms), statut et `/rfx` 8 (9,37 ms), enregistrement 6, tick 3, base 2.
- A/A : 34 comparaisons, **5 faux gains**. Sur les sept essais des 2026-12-03 et 04 qui
  l'ont relevé : 223 comparaisons, 10 faux gains (4,5 %, attendu de l'ordre de 5 % ou
  moins) ; cet essai est à lui seul au-dessus, à surveiller.

Suite : le choix des racines est mené par tranches de 1 024 unités, en rendant le verrou
entre elles. Effet à observer.

### Essai de 00:30 (2026-12-04) : racines par tranches

Observation locale, mêmes paramètres, base rejetée (à froid), 17 051 ticks, sortie normale,
aucune erreur RUSTFORGE-X au journal.

- Prises > 500 µs par le choix des racines : **7**, contre 42 à chacun des deux essais
  précédents ; pire 2,20 ms (2,39 avant).
- Essai perturbé, à ne pas comparer sur le reste : la famille « autres appels », quasi vides,
  monte à 5,08 ms (7 à 8 µs aux deux essais précédents), ce qui désigne des préemptions de
  la machine, partagée avec d'autres projets. Les pires prises restantes ne se distinguent
  donc pas ici d'une préemption.
- Dépassements d'accroche : 14, dont 13 en fin de tick et 1 par l'attente (choix des
  racines). Les 13 prises longues du tick sont ces clôtures elles-mêmes (pire 1,02 ms) ;
  elles relisaient en moyenne 317 unités, pour 285 sur tous les ticks : pas de lien net
  avec ce volume.
- Publication de l'analyse : 15 prises longues (pire 5,25 ms). A/A : 33 comparaisons,
  3 faux gains.

### Essai de 01:10 (2026-12-04) : calcul ou préemption

Observation locale, mêmes paramètres, 17 051 ticks, sortie normale, aucune erreur
RUSTFORGE-X au journal. Un seul essai.

- Dépassements d'accroche : 9 (7 en fin de tick, 2 sur les phases), dont 2 dus à l'attente
  (choix des racines). Pire accroche : 1,68 ms.
- **Des 7 dépassements du travail seul, 5 avec le fil de jeu au processeur au moins la moitié
  du temps, 2 passés pour plus de moitié hors du processeur.** La plupart sont donc du temps
  d'exécution, non une préemption ; les interruptions et les défauts de cache y sont compris.
- Clôtures en dépassement : 310 unités relues en moyenne, pour 286 sur tous les ticks ; une
  seule revue complète. Le volume d'unités n'explique pas ces durées ; la cause du surcoût
  de calcul reste inconnue.
- Prises > 500 µs : publication 16 (pire 1,32 ms), statut et `/rfx` 9 (12,1 ms, à la
  demande), choix des racines 7 (1,09 ms), tick 7, base 5 (6,57 ms), enregistrement 4,
  sondes 3, relais d'analyse 0.
- Enregistrements de sonde perdus : 44 704 (fil serveur 3 703, fil de rendu 41 001).
- A/A : 31 comparaisons, 2 faux gains. Sur neuf essais des 2026-12-03 et 04 : 287
  comparaisons, 15 faux gains (5,2 %).

### Essai de 03:44 (2026-12-04) : temps de la clôture par étape

Observation locale (`d5d975f`, `--chauffe 120 --profil 600 --sauts 6`), rapport pris avant les
sauts : 16 137 ticks, un changement de niveau du profiler, aucune ligne de base. Un seul essai,
et **trois** clôtures en dépassement : les moyennes « en dépassement » ne portent que sur elles.

| Clôture de tick | tous les ticks (moyenne) | 3 dépassements (moyenne) |
|---|---|---|
| total | ≈ 66 µs | ≈ 636 µs |
| consolidation | ≈ 54 µs (82 %) | ≈ 84 µs (13 %) |
| ajustement des niveaux (`adapt_probe_levels`) | ≈ 5 µs (7 %) | ≈ 266 µs (42 %) |
| reste (attente, fin de fenêtre) | ≈ 7 µs | ≈ 285 µs (45 %) |

- La consolidation domine une clôture ordinaire, mais **n'explique pas les dépassements** :
  ils relisaient ≈ 257 unités en moyenne, pour ≈ 282 sur tous les ticks.
- **2 des 3 dépassements revoient toutes les unités** (nouveau plafond de sonde, ADR-076).
  L'ajustement y porte l'essentiel de son temps. Le plafond ne change qu'au premier tick,
  aux changements de niveau, aux pauses de ligne de base et aux sessions de diagnostic :
  événement rare. Rien n'est changé : étaler la revue retarderait l'extinction des sondes
  au début d'une pause de mesure.
- Dépassements d'accroche du rapport : 4 (0 à l'ouverture, 1 sur les phases, 3 en fin),
  dont 1 par l'attente ; pire accroche 668 µs.

